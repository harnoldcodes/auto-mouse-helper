//! A JSON5 reader that behaves like Foundation's JSONSerialization with `.json5Allowed`, which
//! the Swift app used: the same things accepted, the first of two equal keys kept, numbers
//! read as doubles (bools stay separate), and the same error messages and positions
//! ("Invalid value around line 1, column 23.", columns counted in bytes from 0).

/// A parsed value. Numbers are doubles, as NSNumber's doubleValue gives them.
#[derive(Clone, PartialEq, Debug)]
pub enum Value {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Value>),
    Object(Object),
}

/// An object's members in file order. Keys are unique: of two equal keys the first is kept.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Object(Vec<(String, Value)>);

impl Object {
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v))
    }
    fn insert_first(&mut self, key: String, value: Value) {
        if self.get(&key).is_none() {
            self.0.push((key, value));
        }
    }
}

impl Value {
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }
    /// A number (not a bool).
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Number(n) => Some(*n),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_array(&self) -> Option<&[Value]> {
        match self {
            Value::Array(a) => Some(a),
            _ => None,
        }
    }
    pub fn as_object(&self) -> Option<&Object> {
        match self {
            Value::Object(o) => Some(o),
            _ => None,
        }
    }
}

/// Parses a JSON5 document whose top level is an object or an array. The error is the
/// message Foundation gives, e.g. "Garbage at end around line 2, column 0.".
pub fn parse(data: &[u8]) -> Result<Value, String> {
    if data.is_empty() {
        return Err("Unable to parse empty data.".into());
    }
    let mut p = Parser {
        b: data,
        i: 0,
        depth: 0,
    };
    if data.starts_with(b"\xef\xbb\xbf") {
        p.i = 3;
    }
    p.skip_space()?;
    if p.eof() {
        return Err(p.at("JSON text did not have any content", p.i));
    }
    if p.b[p.i] != b'{' && p.b[p.i] != b'[' {
        return Err(p.at(
            "JSON text did not start with array or object and option to allow fragments not set.",
            p.i,
        ));
    }
    let v = p.value()?;
    p.skip_space()?;
    if !p.eof() {
        return Err(p.at("Garbage at end", p.i));
    }
    Ok(v)
}

/// Containers nested deeper than this (the top one counting as 1) are refused.
const MAX_DEPTH: usize = 513;

struct Parser<'a> {
    b: &'a [u8],
    i: usize,
    depth: usize,
}

const UEOF: &str = "Unexpected end of file";
const UEOF_PARSE: &str = "Unexpected end of file during JSON parse.";

impl Parser<'_> {
    fn eof(&self) -> bool {
        self.i >= self.b.len()
    }

    fn peek(&self, at: usize) -> Option<u8> {
        self.b.get(at).copied()
    }

    /// "<message> around line L, column C." for a byte position.
    fn at(&self, message: &str, pos: usize) -> String {
        let (mut line, mut start, mut j) = (1, 0, 0);
        while j < pos.min(self.b.len()) {
            match self.b[j] {
                b'\n' => {
                    line += 1;
                    start = j + 1;
                }
                b'\r' => {
                    if self.peek(j + 1) == Some(b'\n') && j + 1 < pos {
                        j += 1;
                    }
                    line += 1;
                    start = j + 1;
                }
                _ => {}
            }
            j += 1;
        }
        format!("{message} around line {line}, column {}.", pos - start.min(pos))
    }

    /// The position to report for an error found at the end of the data: the last byte.
    fn last(&self) -> usize {
        self.i.min(self.b.len().saturating_sub(1))
    }

    /// Skips whitespace and comments.
    fn skip_space(&mut self) -> Result<(), String> {
        while let Some(c) = self.peek(self.i) {
            match c {
                b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c => self.i += 1,
                b'/' if self.peek(self.i + 1) == Some(b'/') => {
                    self.i += 2;
                    while let Some(c) = self.peek(self.i) {
                        if c == b'\n' || c == b'\r' {
                            break;
                        }
                        self.i += 1;
                    }
                }
                b'/' if self.peek(self.i + 1) == Some(b'*') => {
                    self.i += 2;
                    loop {
                        if self.i + 1 >= self.b.len() {
                            self.i = self.b.len();
                            return Err(self.at("Unterminated block comment", self.b.len()));
                        }
                        if self.b[self.i] == b'*' && self.b[self.i + 1] == b'/' {
                            self.i += 2;
                            break;
                        }
                        self.i += 1;
                    }
                }
                _ => break,
            }
        }
        Ok(())
    }

    /// Steps over a `{`, `[`, `:` or `,` and the space after it. Data that ends right after
    /// it and data that ends after some space are reported differently, as Foundation does.
    fn step_over_punctuation(&mut self) -> Result<(), String> {
        self.i += 1;
        if self.eof() {
            return Err(self.at(UEOF_PARSE, self.i - 1));
        }
        self.skip_space()?;
        if self.eof() {
            return Err(self.at(UEOF, self.i));
        }
        Ok(())
    }

    /// Skips space after a value or key; the data must go on.
    fn space_then_more(&mut self) -> Result<u8, String> {
        self.skip_space()?;
        self.peek(self.i).ok_or_else(|| self.at(UEOF, self.i))
    }

    fn value(&mut self) -> Result<Value, String> {
        let c = self.b[self.i];
        match c {
            b'{' => self.object(),
            b'[' => self.array(),
            b'"' | b'\'' => self.string().map(Value::String),
            b't' => self.literal("true", Value::Bool(true)),
            b'f' => self.literal("false", Value::Bool(false)),
            b'n' => self.literal("null", Value::Null),
            b'-' | b'+' | b'.' | b'0'..=b'9' | b'I' | b'N' => self.number().map(Value::Number),
            _ => Err(self.at("Invalid value", self.i)),
        }
    }

    fn enter(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.at("Too many nested arrays or dictionaries", self.i));
        }
        Ok(())
    }

    fn object(&mut self) -> Result<Value, String> {
        self.enter()?;
        let mut o = Object::default();
        self.step_over_punctuation()?;
        if self.b[self.i] == b'}' {
            self.i += 1;
            self.depth -= 1;
            return Ok(Value::Object(o));
        }
        loop {
            let key = self.key()?;
            if self.space_then_more()? != b':' {
                return Err(self.at("No value for key in object", self.i));
            }
            self.step_over_punctuation()?;
            let v = self.value()?;
            o.insert_first(key, v);
            match self.space_then_more()? {
                b'}' => {
                    self.i += 1;
                    break;
                }
                b',' => {
                    self.step_over_punctuation()?;
                    if self.b[self.i] == b'}' {
                        self.i += 1;
                        break;
                    }
                }
                _ => return Err(self.at("Badly formed object", self.i)),
            }
        }
        self.depth -= 1;
        Ok(Value::Object(o))
    }

    fn array(&mut self) -> Result<Value, String> {
        self.enter()?;
        let mut a = Vec::new();
        self.step_over_punctuation()?;
        if self.b[self.i] == b']' {
            self.i += 1;
            self.depth -= 1;
            return Ok(Value::Array(a));
        }
        loop {
            a.push(self.value()?);
            match self.space_then_more()? {
                b']' => {
                    self.i += 1;
                    break;
                }
                b',' => {
                    self.step_over_punctuation()?;
                    if self.b[self.i] == b']' {
                        self.i += 1;
                        break;
                    }
                }
                _ => return Err(self.at("Badly formed array", self.i)),
            }
        }
        self.depth -= 1;
        Ok(Value::Array(a))
    }

    fn literal(&mut self, word: &str, v: Value) -> Result<Value, String> {
        let start = self.i;
        if self.b.len() - start < word.len() {
            return Err(self.at(UEOF_PARSE, start));
        }
        if &self.b[start..start + word.len()] != word.as_bytes() {
            return Err(self.at(&format!("Something looked like a '{word}' but wasn't"), start));
        }
        self.i += word.len();
        Ok(v)
    }

    /// A key: quoted, or bare up to a colon, a space, a line break or a comment.
    fn key(&mut self) -> Result<String, String> {
        let start = self.i;
        let c = self.b[start];
        if c == b'"' || c == b'\'' {
            return self.string();
        }
        let first_ok = match c {
            b'a'..=b'z' | b'A'..=b'Z' | b'$' | b'_' | b'\\' => true,
            0x80.. => match decode_utf8(&self.b[start..]) {
                Some(ch) => ch.is_alphabetic(),
                None => return Err(self.at("Unparseable UTF8 character", start)),
            },
            _ => false,
        };
        if !first_ok {
            return Err(self.at("Disallowed first character in JSON5 object key", start));
        }
        let mut out = Vec::new();
        loop {
            let Some(c) = self.peek(self.i) else {
                return Err(self.at("Unterminated string", start));
            };
            match c {
                b':' | b' ' | b'\n' | b'\r' => break,
                b'/' if matches!(self.peek(self.i + 1), Some(b'/' | b'*')) => break,
                b'\\' => self.escape(start, &mut out)?,
                0..=0x1f => return Err(self.at("Unescaped control character", self.i)),
                _ => {
                    out.push(c);
                    self.i += 1;
                }
            }
        }
        finish_string(out).ok_or_else(|| self.at("Unable to convert data to string", start))
    }

    /// A quoted string. Its end is found first (escapes skipped over, control characters
    /// refused), then its escapes are read.
    fn string(&mut self) -> Result<String, String> {
        let start = self.i;
        let quote = self.b[start];
        let mut j = start + 1;
        let end = loop {
            let Some(c) = self.peek(j) else {
                return Err(self.at("Unterminated string", start));
            };
            match c {
                c if c == quote => break j,
                b'\\' => {
                    j += match self.peek(j + 1) {
                        Some(b'u') => 6,
                        Some(b'x') => 4,
                        Some(b'\r') if self.peek(j + 2) == Some(b'\n') => 3,
                        _ => 2,
                    }
                }
                0..=0x1f => return Err(self.at("Unescaped control character", j)),
                _ => j += 1,
            }
        };
        let mut out = Vec::with_capacity(end - start);
        self.i = start + 1;
        while self.i < end {
            let c = self.b[self.i];
            if c == b'\\' {
                self.escape(start, &mut out)?;
            } else {
                out.push(c);
                self.i += 1;
            }
        }
        self.i = end + 1;
        finish_string(out).ok_or_else(|| self.at("Unable to convert data to string", start))
    }

    /// Reads the escape at self.i (a backslash) into `out`. `start` is where the string began.
    fn escape(&mut self, start: usize, out: &mut Vec<u8>) -> Result<(), String> {
        let bs = self.i;
        let Some(c) = self.peek(bs + 1) else {
            return Err(self.at("Unterminated string", start));
        };
        self.i = bs + 2;
        let simple = match c {
            b'"' | b'\'' | b'\\' | b'/' => Some(c),
            b'b' => Some(0x08),
            b'f' => Some(0x0c),
            b'n' | b'\n' => Some(b'\n'),
            b'r' => Some(b'\r'),
            b't' => Some(b'\t'),
            b'\r' => {
                // A line continuation; Foundation keeps the line break, as "\n".
                if self.peek(self.i) == Some(b'\n') {
                    self.i += 1;
                }
                Some(b'\n')
            }
            _ => None,
        };
        if let Some(b) = simple {
            out.push(b);
            return Ok(());
        }
        match c {
            b'0' => Err(self.at("Unsupported escaped null", bs)),
            b'x' => {
                let v = self
                    .hex_digits(bs + 2, 2)
                    .ok_or_else(|| self.at("Unable to convert hex ('x') escape sequence character", bs))?;
                if v == 0 {
                    return Err(self.at("Unsupported escaped (hex) null", bs));
                }
                self.i = bs + 4;
                push_char(out, char::from_u32(v).unwrap_or('\u{fffd}'));
                Ok(())
            }
            b'u' => {
                let v = self.unicode_escape(bs)?;
                if v == 0 {
                    return Err(self.at("Unsupported escaped (unicode) null", start));
                }
                if (0xdc00..=0xdfff).contains(&v) {
                    return Err(self.at(
                        "Unable to convert hex escape sequence (no high character) to UTF8-encoded character.",
                        bs,
                    ));
                }
                if (0xd800..=0xdbff).contains(&v) {
                    if self.peek(self.i) != Some(b'\\') || self.peek(self.i + 1) != Some(b'u') {
                        return Err(self.at(
                            "Unexpected end of file during string parse (expected low-surrogate code point but did not find one).",
                            bs,
                        ));
                    }
                    let low = self.unicode_escape(self.i)?;
                    if !(0xdc00..=0xdfff).contains(&low) {
                        return Err(self.at("Invalid surrogate pair in unicode escape sequence", bs));
                    }
                    let ch = 0x10000 + ((v - 0xd800) << 10) + (low - 0xdc00);
                    push_char(out, char::from_u32(ch).unwrap_or('\u{fffd}'));
                    return Ok(());
                }
                push_char(out, char::from_u32(v).unwrap_or('\u{fffd}'));
                Ok(())
            }
            _ => Err(self.at("Invalid escape sequence", bs)),
        }
    }

    /// `\uXXXX` at `bs`; leaves self.i after it.
    fn unicode_escape(&mut self, bs: usize) -> Result<u32, String> {
        let mut v = 0;
        for k in 0..4 {
            let pos = bs + 2 + k;
            match self.peek(pos).and_then(|c| (c as char).to_digit(16)) {
                Some(d) => v = v * 16 + d,
                None => return Err(self.at("Invalid hex digit in unicode escape sequence", pos)),
            }
        }
        self.i = bs + 6;
        Ok(v)
    }

    fn hex_digits(&self, from: usize, n: usize) -> Option<u32> {
        let mut v = 0;
        for k in 0..n {
            v = v * 16 + (self.peek(from + k)? as char).to_digit(16)?;
        }
        Some(v)
    }

    fn number(&mut self) -> Result<f64, String> {
        let start = self.i;
        let mut negative = false;
        match self.b[self.i] {
            b'-' => {
                negative = true;
                self.i += 1;
                if !matches!(self.peek(self.i), Some(b'0'..=b'9' | b'.' | b'I' | b'N')) {
                    return Err(self.at("Number with minus sign but no digits", self.last()));
                }
            }
            b'+' => {
                self.i += 1;
                if !matches!(self.peek(self.i), Some(b'0'..=b'9' | b'.' | b'I' | b'N')) {
                    return Err(self.at("Malformed number", self.last()));
                }
            }
            _ => {}
        }
        let sign = if negative { -1.0 } else { 1.0 };
        match self.b[self.i] {
            b'I' => {
                let at = self.i;
                let word = b"Infinity";
                if self.b.len() - at < word.len() {
                    return Err(self.at("Partial infinity around character %lu (EoF).", at));
                }
                if &self.b[at..at + word.len()] != word {
                    return Err(self.at("Invalid infinity around character %lu (EoF).", at));
                }
                self.i += word.len();
                return Ok(sign * f64::INFINITY);
            }
            b'N' => {
                let at = self.i;
                if self.b.len() - at < 3 {
                    return Err(self.at("Partial NaN around character %lu (EoF).", at));
                }
                if &self.b[at..at + 3] != b"NaN" {
                    return Err(self.at("Invalid NaN around character %lu (EoF).", at));
                }
                self.i += 3;
                return Ok(f64::NAN);
            }
            b'0' if matches!(self.peek(self.i + 1), Some(b'x' | b'X')) => {
                self.i += 2;
                let digits = self.i;
                let mut v: u64 = 0;
                let mut overflow = false;
                while let Some(d) = self.peek(self.i).and_then(|c| (c as char).to_digit(16)) {
                    match v.checked_mul(16).and_then(|v| v.checked_add(d as u64)) {
                        Some(n) => v = n,
                        None => overflow = true,
                    }
                    self.i += 1;
                }
                if self.i == digits {
                    return Err(if self.eof() {
                        self.at("Hex number without next digit (EoF)", self.last())
                    } else {
                        self.at("Hex number without next digit", self.i)
                    });
                }
                if overflow {
                    return Err(self.at("Hex number with underflow or overflow", self.i));
                }
                return Ok(sign * v as f64);
            }
            _ => {}
        }
        let mut int_digits = 0;
        if self.b[self.i] == b'0' {
            self.i += 1;
            int_digits = 1;
            if matches!(self.peek(self.i), Some(b'0'..=b'9')) {
                return Err(self.at("Number with leading zero", self.i));
            }
        } else {
            while matches!(self.peek(self.i), Some(b'0'..=b'9')) {
                self.i += 1;
                int_digits += 1;
            }
        }
        if self.peek(self.i) == Some(b'.') {
            let point = self.i;
            self.i += 1;
            let mut frac_digits = 0;
            while matches!(self.peek(self.i), Some(b'0'..=b'9')) {
                self.i += 1;
                frac_digits += 1;
            }
            if int_digits == 0 && frac_digits == 0 {
                return Err(self.at("Decimal point with no digits", point));
            }
        }
        if matches!(self.peek(self.i), Some(b'e' | b'E')) {
            self.i += 1;
            if self.eof() {
                return Err(self.at("Number with exponent followed by EoF", self.last()));
            }
            let signed = matches!(self.peek(self.i), Some(b'+' | b'-'));
            if signed {
                self.i += 1;
            }
            if !matches!(self.peek(self.i), Some(b'0'..=b'9')) {
                return Err(if signed {
                    self.at("Number with '+' or '-' but no additional digits", self.last())
                } else {
                    self.at("Number with 'e' but no additional digits", self.i)
                });
            }
            while matches!(self.peek(self.i), Some(b'0'..=b'9')) {
                self.i += 1;
            }
        }
        let text = std::str::from_utf8(&self.b[start..self.i]).unwrap_or("");
        let text = text.strip_prefix('+').unwrap_or(text);
        match text.parse::<f64>() {
            Ok(v) if v.is_finite() => Ok(v),
            _ => Err(self.at("Number wound up as NaN", start)),
        }
    }
}

/// The string read, without a byte order mark at its start (Foundation drops one).
fn finish_string(mut out: Vec<u8>) -> Option<String> {
    if out.starts_with(b"\xef\xbb\xbf") {
        out.drain(..3);
    }
    String::from_utf8(out).ok()
}

fn push_char(out: &mut Vec<u8>, c: char) {
    let mut buf = [0; 4];
    out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
}

/// The UTF-8 character at the start of `b`, if it is one.
fn decode_utf8(b: &[u8]) -> Option<char> {
    let len = match b.first()? {
        0x00..=0x7f => 1,
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return None,
    };
    std::str::from_utf8(b.get(..len)?).ok()?.chars().next()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err(s: &str) -> String {
        parse(s.as_bytes()).unwrap_err()
    }

    fn obj(s: &str) -> Object {
        match parse(s.as_bytes()) {
            Ok(Value::Object(o)) => o,
            other => panic!("{s}: {other:?}"),
        }
    }

    #[test]
    fn json5_features() {
        let o = obj("{ // c\n 'a': 0x35ef, b: [1, 2,], /* c */ \"c\": +.5e1, d: 5., e: -Infinity, f: 'it\\'s', }");
        assert_eq!(o.get("a"), Some(&Value::Number(13807.0)));
        assert_eq!(
            o.get("b"),
            Some(&Value::Array(vec![Value::Number(1.0), Value::Number(2.0)]))
        );
        assert_eq!(o.get("c"), Some(&Value::Number(5.0)));
        assert_eq!(o.get("d"), Some(&Value::Number(5.0)));
        assert_eq!(o.get("e"), Some(&Value::Number(f64::NEG_INFINITY)));
        assert_eq!(o.get("f"), Some(&Value::String("it's".into())));
    }

    #[test]
    fn first_of_equal_keys_kept() {
        assert_eq!(obj("{a: 1, a: 2}").get("a"), Some(&Value::Number(1.0)));
    }

    #[test]
    fn strings() {
        let o = obj(r#"{a: "\x4a\u00e9\uD83D\uDE00\/\b", b: "a\
b"}"#);
        assert_eq!(o.get("a").and_then(Value::as_str), Some("Jé😀/\u{8}"));
        assert_eq!(o.get("b").and_then(Value::as_str), Some("a\nb"));
        assert_eq!(obj("{a\\u0062: 1}").iter().next().unwrap().0, "ab");
        let bom = obj("{\"\u{feff}a\": [\"\\ufeff\\ufeffb\", \"c\u{feff}\"]}");
        let (k, v) = bom.iter().next().unwrap();
        assert_eq!(k, "a");
        assert_eq!(
            v,
            &Value::Array(vec![
                Value::String("\u{feff}b".into()),
                Value::String("c\u{feff}".into())
            ])
        );
    }

    // Each of these is what JSONSerialization (.json5Allowed) said on macOS 26.
    #[test]
    fn foundation_messages() {
        let cases: &[(&str, &str)] = &[
            ("{ \"scroll\": { \"gainX\": } }", "Invalid value around line 1, column 23."),
            ("{", "Unexpected end of file during JSON parse. around line 1, column 0."),
            ("\n", "JSON text did not have any content around line 2, column 0."),
            ("", "Unable to parse empty data."),
            (
                "  42",
                "JSON text did not start with array or object and option to allow fragments not set. around line 1, column 2.",
            ),
            ("{ \"a\": 1 } x", "Garbage at end around line 1, column 11."),
            ("{\"a\": tr", "Unexpected end of file during JSON parse. around line 1, column 6."),
            ("{ \"a\": tru }", "Something looked like a 'true' but wasn't around line 1, column 7."),
            ("{ \"a\": 1 \"b\": 2 }", "Badly formed object around line 1, column 9."),
            ("{ \"a\" { } }", "No value for key in object around line 1, column 6."),
            ("{ \"a\": \"x }", "Unterminated string around line 1, column 7."),
            ("{ /* x", "Unterminated block comment around line 1, column 6."),
            ("{\"a\": 00}", "Number with leading zero around line 1, column 7."),
            ("{\"a\": 1e400}", "Number wound up as NaN around line 1, column 6."),
            ("{\"a\": 0x}", "Hex number without next digit around line 1, column 8."),
            ("{\"a\": 0x", "Hex number without next digit (EoF) around line 1, column 7."),
            ("{\"a\": - 5}", "Number with minus sign but no digits around line 1, column 7."),
            ("{\"a\": -", "Number with minus sign but no digits around line 1, column 6."),
            ("{\"a\": +x}", "Malformed number around line 1, column 7."),
            ("{\"a\": 1e}", "Number with 'e' but no additional digits around line 1, column 8."),
            ("{\"a\": 1e", "Number with exponent followed by EoF around line 1, column 7."),
            ("{\"a\": 1e+}", "Number with '+' or '-' but no additional digits around line 1, column 9."),
            ("{\"a\": .}", "Decimal point with no digits around line 1, column 6."),
            ("{\"a\": 1.", "Unexpected end of file around line 1, column 8."),
            ("{\"a\": 0xFFFFFFFFFFFFFFFFFFFF}", "Hex number with underflow or overflow around line 1, column 28."),
            ("{\"a\": Inf}", "Partial infinity around character %lu (EoF). around line 1, column 6."),
            ("{\"a\": Infinitx, \"b\": 1}", "Invalid infinity around character %lu (EoF). around line 1, column 6."),
            ("{\"a\": Na", "Partial NaN around character %lu (EoF). around line 1, column 6."),
            ("{\"a\": NaX}", "Invalid NaN around character %lu (EoF). around line 1, column 6."),
            ("{ \"a\": 1", "Unexpected end of file around line 1, column 8."),
            ("{ \"a\":", "Unexpected end of file during JSON parse. around line 1, column 5."),
            ("{\"a\":   ", "Unexpected end of file around line 1, column 8."),
            ("{ \"a\"", "Unexpected end of file around line 1, column 5."),
            ("{\"a\": [1,", "Unexpected end of file during JSON parse. around line 1, column 8."),
            ("{\"a\": 1,", "Unexpected end of file during JSON parse. around line 1, column 7."),
            ("{\n\"a\": 1,\n", "Unexpected end of file around line 3, column 0."),
            ("{ ", "Unexpected end of file around line 1, column 2."),
            ("{\"a\": [1 2]}", "Badly formed array around line 1, column 9."),
            ("{\"a\": [,]}", "Invalid value around line 1, column 7."),
            ("{ ,}", "Disallowed first character in JSON5 object key around line 1, column 2."),
            ("{a}", "Unterminated string around line 1, column 1."),
            ("{a\tb: 1}", "Unescaped control character around line 1, column 2."),
            ("{\"a\": \"abc\n", "Unescaped control character around line 1, column 10."),
            ("{\"a\": \"\\q\"}", "Invalid escape sequence around line 1, column 7."),
            ("{\"a\": \"\\0\"}", "Unsupported escaped null around line 1, column 7."),
            ("{\"a\": \"\\x00\"}", "Unsupported escaped (hex) null around line 1, column 7."),
            ("{\"a\": \"\\x4z\"}", "Unable to convert hex ('x') escape sequence character around line 1, column 7."),
            ("{\"a\": \"\\u0000\"}", "Unsupported escaped (unicode) null around line 1, column 6."),
            ("{\"a\": \"\\u00zz\"}", "Invalid hex digit in unicode escape sequence around line 1, column 11."),
            ("{\"a\": \"\\u12\"}", "Unterminated string around line 1, column 6."),
            (
                "{\"a\": \"\\uD83D\"}",
                "Unexpected end of file during string parse (expected low-surrogate code point but did not find one). around line 1, column 7.",
            ),
            (
                "{\"a\": \"\\uDE00\"}",
                "Unable to convert hex escape sequence (no high character) to UTF8-encoded character. around line 1, column 7.",
            ),
            ("{\"a\": \"\\uD83D\\u0041\"}", "Invalid surrogate pair in unicode escape sequence around line 1, column 7."),
            ("{\r\"a\": ,}", "Invalid value around line 2, column 5."),
            ("{\r\n\r\"a\": ,}", "Invalid value around line 3, column 5."),
            ("\u{feff}{\"a\": x}", "Invalid value around line 1, column 9."),
            ("{\"ü\": x}", "Invalid value around line 1, column 7."),
            ("{\"a\":1} /", "Garbage at end around line 1, column 8."),
        ];
        for (input, want) in cases {
            assert_eq!(&err(input), want, "input {input:?}");
        }
        assert_eq!(
            parse(b"{\"a\": \"\xff\"}").unwrap_err(),
            "Unable to convert data to string around line 1, column 6."
        );
        assert_eq!(
            parse(b"{\xff: 1}").unwrap_err(),
            "Unparseable UTF8 character around line 1, column 1."
        );
    }

    #[test]
    fn depth_limit() {
        let ok = format!("{{\"a\":{}{}}}", "[".repeat(512), "]".repeat(512));
        assert!(parse(ok.as_bytes()).is_ok());
        let deep = format!("{{\"a\":{}{}}}", "[".repeat(600), "]".repeat(600));
        assert_eq!(
            err(&deep),
            "Too many nested arrays or dictionaries around line 1, column 517."
        );
    }
}
