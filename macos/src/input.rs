//! Synthetic mouse and keyboard input through Quartz events. Nothing here decides anything.

use std::time::Duration;

use crate::ffi::*;

/// "UPDF": marks input Updraft itself posted, so a keyboard watch can tell it from the person's.
pub const TAG: i64 = 0x5550_4446;

fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

fn post(event: CGEventRef) {
    if event.is_null() {
        return;
    }
    unsafe {
        CGEventSetIntegerValueField(event, FIELD_USER_DATA, TAG);
        CGEventPost(HID_TAP, event);
        core_foundation::base::CFRelease(event as _);
    }
}

fn mouse(kind: u32, x: f64, y: f64, button: u32, clicks: i64) {
    unsafe {
        let e = CGEventCreateMouseEvent(std::ptr::null(), kind, CGPoint { x, y }, button);
        if e.is_null() {
            return;
        }
        if clicks > 0 {
            CGEventSetIntegerValueField(e, FIELD_CLICK_STATE, clicks);
        }
        CGEventSetFlags(e, 0); // a modifier the person is resting on must not turn this into cmd+click
        post(e);
    }
}

pub fn cursor() -> (i64, i64) {
    unsafe {
        let e = CGEventCreate(std::ptr::null());
        if e.is_null() {
            return (0, 0);
        }
        let p = CGEventGetLocation(e);
        core_foundation::base::CFRelease(e as _);
        (p.x as i64, p.y as i64)
    }
}

pub fn move_to(x: i64, y: i64, glide_ms: u64, dragging: bool) {
    let kind = if dragging { LEFT_DRAGGED } else { MOUSE_MOVED };
    let (x0, y0) = cursor();
    let steps = (glide_ms / 12).max(1);
    for s in 1..=steps {
        let t = s as f64 / steps as f64;
        let t = t * t * (3.0 - 2.0 * t);
        mouse(kind, x0 as f64 + (x - x0) as f64 * t, y0 as f64 + (y - y0) as f64 * t, 0, 0);
        if steps > 1 {
            pause(12);
        }
    }
    mouse(kind, x as f64, y as f64, 0, 0);
}

pub fn click(x: i64, y: i64, button: &str, double: bool) {
    move_to(x, y, 40, false);
    let (down, up, which) = match button {
        "right" => (RIGHT_DOWN, RIGHT_UP, 1),
        "middle" => (OTHER_DOWN, OTHER_UP, 2),
        _ => (LEFT_DOWN, LEFT_UP, 0),
    };
    for n in 1..=(if double { 2 } else { 1 }) {
        mouse(down, x as f64, y as f64, which, n);
        pause(20);
        mouse(up, x as f64, y as f64, which, n);
        pause(30);
    }
}

pub fn drag(x1: i64, y1: i64, x2: i64, y2: i64) {
    move_to(x1, y1, 40, false);
    mouse(LEFT_DOWN, x1 as f64, y1 as f64, 0, 1);
    pause(80);
    move_to(x2, y2, 350, true);
    pause(80);
    mouse(LEFT_UP, x2 as f64, y2 as f64, 0, 1);
}

pub fn scroll(direction: &str, notches: i64) {
    let lines = 3; // one wheel notch, as on Windows
    let (dy, dx) = match direction {
        "up" => (lines, 0),
        "down" => (-lines, 0),
        "left" => (0, lines),
        "right" => (0, -lines),
        _ => (0, 0),
    };
    for _ in 0..notches {
        unsafe {
            let e = CGEventCreateScrollWheelEvent2(std::ptr::null(), SCROLL_UNIT_LINE, 2, dy, dx, 0);
            if !e.is_null() {
                CGEventSetFlags(e, 0);
                post(e);
            }
        }
        pause(10);
    }
}

// Virtual key codes (Carbon's kVK_*). Letters, digits and punctuation are the US layout's positions,
// which is also what the Chinese input methods sit on.
const NAMED: [(&str, u16); 38] = [
    ("enter", 36), ("esc", 53), ("tab", 48), ("space", 49), ("backspace", 51), ("delete", 117), ("insert", 114),
    ("home", 115), ("end", 119), ("pageup", 116), ("pagedown", 121), ("up", 126), ("down", 125), ("left", 123),
    ("right", 124), ("capslock", 57), ("printscreen", 105), ("apps", 110),
    ("f1", 122), ("f2", 120), ("f3", 99), ("f4", 118), ("f5", 96), ("f6", 97), ("f7", 98), ("f8", 100), ("f9", 101),
    ("f10", 109), ("f11", 103), ("f12", 111), ("f13", 105), ("f14", 107), ("f15", 113), ("f16", 106), ("f17", 64),
    ("f18", 79), ("f19", 80), ("f20", 90),
];
const PLAIN: [(char, u16); 47] = [
    ('a', 0), ('s', 1), ('d', 2), ('f', 3), ('h', 4), ('g', 5), ('z', 6), ('x', 7), ('c', 8), ('v', 9), ('b', 11), ('q', 12),
    ('w', 13), ('e', 14), ('r', 15), ('y', 16), ('t', 17), ('1', 18), ('2', 19), ('3', 20), ('4', 21), ('6', 22), ('5', 23),
    ('=', 24), ('9', 25), ('7', 26), ('-', 27), ('8', 28), ('0', 29), (']', 30), ('o', 31), ('u', 32), ('[', 33), ('i', 34),
    ('p', 35), ('l', 37), ('j', 38), ('\'', 39), ('k', 40), (';', 41), ('\\', 42), (',', 43), ('/', 44), ('n', 45), ('m', 46),
    ('.', 47), ('`', 50),
];
const SHIFTED: [(char, char); 21] = [
    ('!', '1'), ('@', '2'), ('#', '3'), ('$', '4'), ('%', '5'), ('^', '6'), ('&', '7'), ('*', '8'), ('(', '9'), (')', '0'), ('_', '-'),
    ('+', '='), ('{', '['), ('}', ']'), ('|', '\\'), (':', ';'), ('"', '\''), ('<', ','), ('>', '.'), ('?', '/'), ('~', '`'),
];

/// (key code of the left key, the flag an event carries while it is held) for a modifier's name.
fn modifier(name: &str) -> Option<(u16, u64)> {
    match name {
        "shift" => Some((56, FLAG_SHIFT)),
        "ctrl" => Some((59, FLAG_CONTROL)),
        "alt" => Some((58, FLAG_OPTION)),
        "win" => Some((55, FLAG_COMMAND)), // "win" is the grammar's name for the Command key
        _ => None,
    }
}

fn plain(c: char) -> Option<u16> {
    PLAIN.iter().find(|(key, _)| *key == c).map(|(_, code)| *code)
}

/// (key code, needs shift) for a key name or one character.
pub fn code_for(name: &str) -> Result<(u16, bool), String> {
    if let Some((_, code)) = NAMED.iter().find(|(key, _)| *key == name) {
        return Ok((*code, false));
    }
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if let Some(code) = plain(c) {
            return Ok((code, false));
        }
        if let Some(code) = c.to_lowercase().next().and_then(plain) {
            return Ok((code, c.is_uppercase()));
        }
        if let Some(code) = SHIFTED.iter().find(|(key, _)| *key == c).and_then(|(_, base)| plain(*base)) {
            return Ok((code, true));
        }
    }
    Err(format!("no key for {} on this keyboard", updraft_core::py_repr(name)))
}

fn key(code: u16, down: bool, flags: u64) {
    unsafe {
        let e = CGEventCreateKeyboardEvent(std::ptr::null(), code, down);
        if !e.is_null() {
            CGEventSetFlags(e, flags);
            post(e);
        }
    }
}

/// Press a combination: modifiers down, key down and up, modifiers up.
pub fn press(keys: &[String]) -> Result<(), String> {
    let mut mods: Vec<&str> = keys.iter().map(String::as_str).filter(|k| modifier(k).is_some()).collect();
    let mut codes = Vec::new();
    for k in keys.iter().filter(|k| modifier(k).is_none()) {
        let (code, shift) = code_for(k)?;
        codes.push(code);
        if shift && !mods.contains(&"shift") {
            mods.push("shift");
        }
    }
    let mut flags = 0;
    let held: Vec<(u16, u64)> = mods.iter().filter_map(|m| modifier(m)).collect();
    for (code, flag) in &held {
        flags |= flag;
        key(*code, true, flags);
        pause(15);
    }
    for code in codes {
        key(code, true, flags);
        pause(15);
        key(code, false, flags);
        pause(10);
    }
    for (code, flag) in held.iter().rev() {
        flags &= !flag;
        key(*code, false, flags);
        pause(10);
    }
    Ok(())
}

/// Type text as Unicode, one character per event pair. Returns how many characters were typed.
pub fn type_text(text: &str, should_stop: &mut dyn FnMut() -> bool) -> usize {
    let mut typed = 0;
    for c in text.replace("\r\n", "\n").chars() {
        if should_stop() {
            break;
        }
        if c == '\n' || c == '\t' {
            let code = if c == '\n' { 36 } else { 48 };
            key(code, true, 0);
            key(code, false, 0);
        } else {
            let mut units = [0u16; 2];
            let units = c.encode_utf16(&mut units);
            for down in [true, false] {
                unsafe {
                    let e = CGEventCreateKeyboardEvent(std::ptr::null(), 0, down);
                    if !e.is_null() {
                        CGEventKeyboardSetUnicodeString(e, units.len() as _, units.as_ptr());
                        CGEventSetFlags(e, 0);
                        post(e);
                    }
                }
            }
        }
        typed += 1;
        pause(12);
    }
    typed
}

/// Is the person physically holding Shift, Control, Option or Command?
pub fn modifiers_held() -> bool {
    unsafe { CGEventSourceFlagsState(HID_SYSTEM_STATE) & (FLAG_SHIFT | FLAG_CONTROL | FLAG_OPTION | FLAG_COMMAND) != 0 }
}
