//! Every key, in a list that can be searched. The search narrows the list a moment after
//! typing stops, best match first; Up and Down move through it, Return picks, and Escape
//! clears the search (or closes the list when the search is empty).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use helper_core::keys::{all_keys, key_info, search_keys, KeyGroup, KeyInfo};
use wxdragon::prelude::*;

use super::kit::*;

const DEBOUNCE: Duration = Duration::from_millis(180);

// wx key codes
const WXK_RETURN: i32 = 13;
const WXK_ESCAPE: i32 = 27;
const WXK_UP: i32 = 315;
const WXK_DOWN: i32 = 317;
const WXK_NUMPAD_ENTER: i32 = 370;

/// A row of the list: a group's title, or a key.
#[derive(Clone)]
enum Row {
    Header(String),
    Key(&'static KeyInfo),
}

struct State {
    frame: Frame,
    search: TextCtrl,
    list: ListCtrl,
    footer: StaticText,
    current: Option<i32>,
    others: HashMap<i32, String>,
    rows: Vec<Row>,
    shown_query: String,
    highlighted: Option<i32>,
    generation: u64,
    /// The list's selection is being set from the highlight (not a click).
    highlighting: bool,
    pick: Box<dyn Fn(i32)>,
}

thread_local! {
  /// The open list (one at a time).
  static OPEN: RefCell<Option<Rc<RefCell<State>>>> = const { RefCell::new(None) };
}

/// Opens the list. `others`: keys that are already another scroll key, with that key's title.
pub fn open(parent: Option<&Frame>, current: Option<i32>, others: HashMap<i32, String>, pick: impl Fn(i32) + 'static) {
    close();
    let mut b = Frame::builder()
        .with_title("Choose a Key")
        .with_size(Size::new(420, 500))
        .with_style(FrameStyle::Caption | FrameStyle::CloseBox | FrameStyle::ResizeBorder | FrameStyle::FloatOnParent);
    if let Some(p) = parent {
        b = b.with_parent(p);
    }
    let frame = b.build();
    let panel = Panel::builder(&frame).build();
    // A plain text field: wx's search field doesn't report typing.
    let search = TextCtrl::builder(&panel).build();
    let list = ListCtrl::builder(&panel)
        .with_style(ListCtrlStyle::Report | ListCtrlStyle::SingleSel | ListCtrlStyle::NoHeader)
        .build();
    list.insert_column(0, "", ListColumnFormat::Left, 18);
    list.insert_column(1, "Key", ListColumnFormat::Left, 180);
    list.insert_column(2, "Note", ListColumnFormat::Left, 110);
    list.insert_column(3, "Code", ListColumnFormat::Right, 80);
    let footer = StaticText::builder(&panel).with_label("").build();
    if let Some(f) = small_font(&footer) {
        footer.set_font(&f);
    }
    footer.set_foreground_color(secondary());
    let v = BoxSizer::builder(Orientation::Vertical).build();
    v.add(&search, 0, SizerFlag::Expand | SizerFlag::All, 10);
    v.add(&list, 1, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right, 10);
    v.add(&footer, 0, SizerFlag::Expand | SizerFlag::All, 8);
    panel.set_sizer(v, true);

    let state = Rc::new(RefCell::new(State {
        frame,
        search,
        list,
        footer,
        current,
        others,
        rows: Vec::new(),
        shown_query: String::new(),
        highlighted: current,
        generation: 0,
        highlighting: false,
        pick: Box::new(pick),
    }));
    apply(&state, "");
    OPEN.with(|o| *o.borrow_mut() = Some(state.clone()));

    // Typing: narrow the list once typing stops.
    let st = state.clone();
    search.on_text_changed(move |_| {
        let g = {
            let mut s = st.borrow_mut();
            s.generation += 1;
            s.generation
        };
        let st2 = st.clone();
        crate::mainq::after(DEBOUNCE, move || {
            let q = {
                let s = st2.borrow();
                if s.generation != g {
                    return;
                }
                s.search.get_value()
            };
            apply(&st2, &q);
        });
    });
    // Up, Down, Return and Escape, wherever the focus is.
    let st = state.clone();
    frame.on_char_hook(move |e| {
        let code = if let WindowEventData::Keyboard(k) = &e {
            k.get_key_code()
        } else {
            None
        };
        match code {
            Some(WXK_UP) => move_by(&st, -1),
            Some(WXK_DOWN) => move_by(&st, 1),
            Some(WXK_RETURN) | Some(WXK_NUMPAD_ENTER) => submit(&st),
            Some(WXK_ESCAPE) => {
                let empty = st.borrow().search.get_value().is_empty();
                if empty {
                    crate::mainq::defer(close);
                } else {
                    st.borrow().search.set_value("");
                    apply(&st, "");
                }
            }
            _ => e.skip(true),
        };
    });
    // A click picks a key (the arrow keys move the highlight without selecting through the
    // list, so a selection that isn't the highlight's own is a click); a click on a group's
    // title does nothing.
    let st = state.clone();
    list.on_item_selected(move |e| {
        let i = e.get_item_index();
        let Ok(s) = st.try_borrow() else { return };
        if s.highlighting {
            return;
        }
        let code = match s.rows.get(i.max(0) as usize) {
            Some(Row::Key(k)) if i >= 0 && k.usable() => Some(k.code),
            _ => None,
        };
        drop(s);
        if let Some(c) = code {
            st.borrow_mut().highlighted = Some(c);
            submit(&st);
        }
    });
    frame.on_close(|e| {
        e.skip(true);
        OPEN.with(|o| o.borrow_mut().take());
    });

    frame.centre();
    frame.show(true);
    search.set_focus();
}

/// The open list's window, if any (for the screenshots).
pub fn frame() -> Option<Frame> {
    OPEN.with(|o| o.borrow().as_ref().map(|s| s.borrow().frame))
}

/// Draws the open list into a PNG (for the screenshots).
pub fn snapshot(path: &std::path::Path) -> bool {
    let frame = OPEN.with(|o| o.borrow().as_ref().map(|s| s.borrow().frame));
    frame.is_some_and(|f| super::snapshot(&f, path))
}

/// Closes the open list, if any.
pub fn close() {
    if let Some(s) = OPEN.with(|o| o.borrow_mut().take()) {
        s.borrow().frame.destroy();
    }
}

fn browsing(q: &str) -> bool {
    q.trim().is_empty()
}

fn apply(st: &Rc<RefCell<State>>, q: &str) {
    let mut s = st.borrow_mut();
    s.shown_query = q.to_string();
    let results: Vec<&'static KeyInfo> = if browsing(q) {
        all_keys().iter().collect()
    } else {
        search_keys(q)
    };
    let mut rows = Vec::new();
    if browsing(q) {
        for g in KeyGroup::ALL {
            let keys: Vec<&&KeyInfo> = results.iter().filter(|k| k.group == g).collect();
            if keys.is_empty() {
                continue;
            }
            rows.push(Row::Header(g.title().to_string()));
            rows.extend(keys.into_iter().map(|k| Row::Key(k)));
        }
    } else {
        rows.extend(results.iter().map(|k| Row::Key(k)));
    }
    s.highlighted = if browsing(q) {
        s.current
    } else {
        results.iter().find(|k| k.usable()).map(|k| k.code)
    };
    s.rows = rows;
    let footer = if results.is_empty() {
        format!("No key matches “{}”", q.trim())
    } else if browsing(q) {
        format!(
            "All {} macOS key codes. Type to search; ↑ ↓ and Return choose one.",
            all_keys().len()
        )
    } else {
        format!(
            "{} matching. ↑ ↓ and Return choose one; Esc clears the search.",
            results.len()
        )
    };
    s.footer.set_label(&footer);
    fill(&mut s);
}

fn fill(s: &mut State) {
    let l = &s.list;
    l.freeze();
    l.delete_all_items();
    let browsing = browsing(&s.shown_query);
    for (i, row) in s.rows.iter().enumerate() {
        let i = i as i64;
        match row {
            Row::Header(t) => {
                l.insert_item(i, "", None);
                l.set_item_text_by_column(i, 1, &t.to_uppercase());
                l.set_item_text_colour(i, &secondary());
            }
            Row::Key(k) => {
                l.insert_item(i, if Some(k.code) == s.current { "✓" } else { "" }, None);
                let mut name = k.name.clone();
                if let Some(o) = s.others.get(&k.code) {
                    name += &format!("  (now the {})", o.to_lowercase());
                }
                l.set_item_text_by_column(i, 1, &name);
                // When browsing, the group's title says it.
                let note = match k.note() {
                    Some(n) if !(k.silent() && browsing) => n,
                    _ => "",
                };
                l.set_item_text_by_column(i, 2, note);
                l.set_item_text_by_column(i, 3, &format!("{:3} · 0x{:02X}", k.code, k.code));
                if !k.usable() {
                    l.set_item_text_colour(i, &secondary());
                } else if k.silent() && !note.is_empty() {
                    l.set_item_text_colour(i, &green());
                }
            }
        }
    }
    l.thaw();
    highlight(s);
}

fn highlight(s: &mut State) {
    let Some(h) = s.highlighted else { return };
    if let Some(i) = s.rows.iter().position(|r| matches!(r, Row::Key(k) if k.code == h)) {
        s.highlighting = true;
        let both = ListItemState::Selected | ListItemState::Focused;
        s.list.set_item_state(i as i64, both, both);
        s.list.ensure_visible(i as i64);
        s.highlighting = false;
    }
}

fn move_by(st: &Rc<RefCell<State>>, by: i32) {
    let q = st.borrow().search.get_value();
    if q != st.borrow().shown_query {
        apply(st, &q);
    }
    let mut s = st.borrow_mut();
    let usable: Vec<i32> = s
        .rows
        .iter()
        .filter_map(|r| {
            if let Row::Key(k) = r {
                k.usable().then_some(k.code)
            } else {
                None
            }
        })
        .collect();
    if usable.is_empty() {
        return;
    }
    s.highlighted = Some(match s.highlighted.and_then(|h| usable.iter().position(|&c| c == h)) {
        Some(i) => usable[(i as i32 + by).clamp(0, usable.len() as i32 - 1) as usize],
        None => {
            if by > 0 {
                usable[0]
            } else {
                usable[usable.len() - 1]
            }
        }
    });
    highlight(&mut s);
}

fn submit(st: &Rc<RefCell<State>>) {
    let q = st.borrow().search.get_value();
    if q != st.borrow().shown_query {
        apply(st, &q); // Return before the list caught up
    }
    let h = st.borrow().highlighted;
    if let Some(h) = h.filter(|&h| key_info(h).is_some_and(|k| k.usable())) {
        (st.borrow().pick)(h);
        crate::mainq::defer(close);
    }
}
