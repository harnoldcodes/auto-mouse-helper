//! Small helpers shared by the modules: the home folder, local time and C number formatting.

use std::ffi::{CStr, OsString};
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::Once;
use std::time::{SystemTime, UNIX_EPOCH};

/// The home folder: $HOME, else the user database's entry.
pub(crate) fn home_dir() -> PathBuf {
    if let Some(h) = std::env::var_os("HOME").filter(|h| !h.is_empty()) {
        return PathBuf::from(h);
    }
    passwd_home().unwrap_or_else(|| PathBuf::from("/"))
}

/// The home folder from the user database, ignoring $HOME.
pub(crate) fn passwd_home() -> Option<PathBuf> {
    let mut buf = vec![0 as libc::c_char; 4096];
    let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
    let mut result: *mut libc::passwd = std::ptr::null_mut();
    let rc = unsafe { libc::getpwuid_r(libc::getuid(), &mut pw, buf.as_mut_ptr(), buf.len(), &mut result) };
    if rc != 0 || result.is_null() || pw.pw_dir.is_null() {
        return None;
    }
    let dir = unsafe { CStr::from_ptr(pw.pw_dir) }.to_bytes().to_vec();
    Some(PathBuf::from(OsString::from_vec(dir)))
}

/// `~/rest` with the home folder put in, like NSString's expandingTildeInPath.
pub(crate) fn expand_tilde(path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => home_dir().join(rest),
        None => PathBuf::from(path),
    }
}

/// A moment in local time, to the millisecond.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LocalTime {
    pub year: i32,
    pub month: i32,
    pub day: i32,
    pub hour: i32,
    pub minute: i32,
    pub second: i32,
    pub millis: u32,
}

extern "C" {
    fn tzset();
}

pub(crate) fn local_time(t: SystemTime) -> LocalTime {
    static TZ: Once = Once::new();
    TZ.call_once(|| unsafe { tzset() });
    let since = t.duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = since.as_secs() as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&secs, &mut tm) };
    LocalTime {
        year: tm.tm_year + 1900,
        month: tm.tm_mon + 1,
        day: tm.tm_mday,
        hour: tm.tm_hour,
        minute: tm.tm_min,
        second: tm.tm_sec,
        millis: since.subsec_millis(),
    }
}

/// A double formatted by printf, as Swift's String(format:) does (it calls the C library).
pub(crate) fn c_format(format: &CStr, value: f64) -> String {
    let mut buf = [0u8; 512];
    let n = unsafe { libc::snprintf(buf.as_mut_ptr() as *mut libc::c_char, buf.len(), format.as_ptr(), value) };
    let n = (n.max(0) as usize).min(buf.len() - 1);
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

/// `%g`
pub(crate) fn g(value: f64) -> String {
    c_format(c"%g", value)
}

/// A Double as Swift's `description` writes it: the shortest digits that read back the same,
/// with ".0" on whole numbers, and an exponent below 0.0001 and above 2^53.
pub(crate) fn swift_double(x: f64) -> String {
    if x.is_nan() {
        return if x.is_sign_negative() { "-nan" } else { "nan" }.into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf" } else { "-inf" }.into();
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0.0" } else { "0.0" }.into();
    }
    let a = x.abs();
    if !(1e-4..=9007199254740992.0).contains(&a) {
        let s = format!("{x:e}");
        let (mantissa, exp) = s.split_once('e').unwrap_or((&s, "0"));
        let exp: i32 = exp.parse().unwrap_or(0);
        return format!("{mantissa}e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs());
    }
    let s = format!("{x}");
    if s.contains('.') {
        s
    } else {
        s + ".0"
    }
}

/// A string as Swift's `debugDescription` writes it: quoted, with \\ \' \" \0 \n \r \t and
/// other ASCII control characters escaped.
pub(crate) fn swift_debug_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '"' => out.push_str("\\\""),
            ' '..='~' => out.push(c),
            '\0' => out.push_str("\\0"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x80 => out.push_str(&format!("\\u{{{:02X}}}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Swift's `[String].description`: ["a", "b"].
pub(crate) fn swift_string_array(items: &[String]) -> String {
    format!(
        "[{}]",
        items
            .iter()
            .map(|s| swift_debug_string(s))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// Foundation's CharacterSet.whitespaces: tab and the space separators (Zs).
pub(crate) fn is_swift_whitespace(c: char) -> bool {
    matches!(
        c,
        '\t' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
    )
}

pub(crate) fn trim_swift_whitespace(s: &str) -> &str {
    s.trim_matches(is_swift_whitespace)
}
