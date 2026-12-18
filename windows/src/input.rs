//! Synthetic mouse and keyboard input through SendInput. Nothing here decides anything.
//! Every coordinate is a physical pixel (the process is per-monitor DPI aware).

use std::time::Duration;

use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, VkKeyScanW, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL, MOUSEINPUT, MOUSE_EVENT_FLAGS, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetCursorPos};

/// "UPDF": marks input Updraft itself posted, so a keyboard watch can tell it from the person's.
pub const TAG: usize = 0x5550_4446;
const WHEEL_DELTA: i32 = 120;

fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

fn send(inputs: &[INPUT]) -> Result<(), String> {
    let sent = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent as usize == inputs.len() {
        Ok(())
    } else {
        Err("Windows refused the input (is an administrator window in front?)".into())
    }
}

fn key(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: TAG } } }
}

fn mouse(flags: MOUSE_EVENT_FLAGS, data: i32) -> INPUT {
    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: TAG } } }
}

pub fn cursor() -> (i64, i64) {
    let mut p = POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    (p.x as i64, p.y as i64)
}

pub fn move_to(x: i64, y: i64, glide_ms: u64) {
    let (x0, y0) = cursor();
    let steps = (glide_ms / 12).max(1);
    for s in 1..=steps {
        let t = s as f64 / steps as f64;
        let t = t * t * (3.0 - 2.0 * t);
        let _ = unsafe { SetCursorPos((x0 as f64 + (x - x0) as f64 * t) as i32, (y0 as f64 + (y - y0) as f64 * t) as i32) };
        if steps > 1 {
            pause(12);
        }
    }
    let _ = unsafe { SetCursorPos(x as i32, y as i32) };
}

pub fn click(x: i64, y: i64, button: &str, double: bool) -> Result<(), String> {
    move_to(x, y, 40);
    let (down, up) = match button {
        "right" => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        "middle" => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
        _ => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
    };
    for _ in 0..(if double { 2 } else { 1 }) {
        send(&[mouse(down, 0)])?;
        pause(20);
        send(&[mouse(up, 0)])?;
        pause(30);
    }
    Ok(())
}

pub fn drag(x1: i64, y1: i64, x2: i64, y2: i64) -> Result<(), String> {
    move_to(x1, y1, 40);
    send(&[mouse(MOUSEEVENTF_LEFTDOWN, 0)])?;
    pause(80);
    move_to(x2, y2, 350);
    pause(80);
    send(&[mouse(MOUSEEVENTF_LEFTUP, 0)])
}

pub fn scroll(direction: &str, notches: i64) -> Result<(), String> {
    let (flag, delta) = match direction {
        "up" => (MOUSEEVENTF_WHEEL, WHEEL_DELTA),
        "down" => (MOUSEEVENTF_WHEEL, -WHEEL_DELTA),
        "right" => (MOUSEEVENTF_HWHEEL, WHEEL_DELTA),
        _ => (MOUSEEVENTF_HWHEEL, -WHEEL_DELTA),
    };
    for _ in 0..notches {
        send(&[mouse(flag, delta)])?;
        pause(10);
    }
    Ok(())
}

const EXTENDED: [&str; 13] = ["delete", "insert", "home", "end", "pageup", "pagedown", "up", "down", "left", "right", "win", "apps", "printscreen"];

fn named(name: &str) -> Option<u16> {
    Some(match name {
        "ctrl" => 0x11,
        "shift" => 0x10,
        "alt" => 0x12,
        "win" => 0x5B,
        "enter" => 0x0D,
        "esc" => 0x1B,
        "tab" => 0x09,
        "space" => 0x20,
        "backspace" => 0x08,
        "delete" => 0x2E,
        "insert" => 0x2D,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" => 0x21,
        "pagedown" => 0x22,
        "up" => 0x26,
        "down" => 0x28,
        "left" => 0x25,
        "right" => 0x27,
        "printscreen" => 0x2C,
        "capslock" => 0x14,
        "apps" => 0x5D,
        f if f.starts_with('f') => match f[1..].parse::<u16>() {
            Ok(n @ 1..=24) => 0x6F + n,
            _ => return None,
        },
        _ => return None,
    })
}

/// (virtual key, extended, needs shift) for a key name or one character.
fn vk_for(name: &str) -> Result<(u16, bool, bool), String> {
    if let Some(vk) = named(name) {
        return Ok((vk, EXTENDED.contains(&name), false));
    }
    let mut units = name.encode_utf16();
    if let (Some(unit), None) = (units.next(), units.next()) {
        let found = unsafe { VkKeyScanW(unit) };
        if found != -1 {
            return Ok(((found & 0xFF) as u16, false, found >> 8 & 1 == 1));
        }
    }
    Err(format!("no key for {} on this keyboard layout", updraft_core::py_repr(name)))
}

/// Press a combination: modifiers down, key down and up, modifiers up.
pub fn press(keys: &[String]) -> Result<(), String> {
    let mut sequence = Vec::new();
    let mut shift_extra = false;
    for k in keys {
        let (vk, extended, shift) = vk_for(k)?;
        sequence.push((vk, if extended { KEYEVENTF_EXTENDEDKEY } else { KEYBD_EVENT_FLAGS(0) }));
        shift_extra |= shift;
    }
    if shift_extra && !keys.iter().any(|k| k == "shift") {
        sequence.insert(0, (0x10, KEYBD_EVENT_FLAGS(0)));
    }
    let mut held = Vec::new();
    let mut outcome = Ok(());
    for (vk, flags) in &sequence {
        outcome = send(&[key(*vk, 0, *flags)]);
        if outcome.is_err() {
            break;
        }
        held.push((*vk, *flags));
        pause(15);
    }
    for (vk, flags) in held.iter().rev() {
        let _ = send(&[key(*vk, 0, *flags | KEYEVENTF_KEYUP)]); // keep letting go of the rest
        pause(10);
    }
    outcome
}

/// Type text as Unicode, one character per call. Returns how many characters were typed.
pub fn type_text(text: &str, should_stop: &mut dyn FnMut() -> bool) -> Result<usize, String> {
    let mut typed = 0;
    for c in text.replace("\r\n", "\n").chars() {
        if should_stop() {
            break;
        }
        if c == '\n' || c == '\t' {
            let vk = if c == '\n' { 0x0D } else { 0x09 };
            send(&[key(vk, 0, KEYBD_EVENT_FLAGS(0)), key(vk, 0, KEYEVENTF_KEYUP)])?;
        } else {
            let mut units = [0u16; 2];
            for unit in c.encode_utf16(&mut units) {
                send(&[key(0, *unit, KEYEVENTF_UNICODE), key(0, *unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)])?;
            }
        }
        typed += 1;
        pause(12);
    }
    Ok(typed)
}

/// Is the person physically holding Shift, Ctrl, Alt or Win?
pub fn modifiers_held() -> bool {
    [0x10, 0x11, 0x12, 0x5B, 0x5C].iter().any(|vk| unsafe { GetAsyncKeyState(*vk) } as u16 & 0x8000 != 0)
}
