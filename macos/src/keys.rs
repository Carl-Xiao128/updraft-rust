//! A listen-only watch on the keyboard, on its own thread. It never swallows a key, and input
//! Updraft posted itself is ignored. Without the Input Monitoring permission macOS gives no tap.

#![allow(non_snake_case, non_upper_case_globals)]

use std::collections::HashSet;
use std::ffi::c_void;

use core_foundation::base::CFTypeRef;
use core_foundation::string::CFStringRef;

use crate::input::TAG;

const SESSION_TAP: u32 = 1;
const HEAD_INSERT: u32 = 0;
const LISTEN_ONLY: u32 = 1;
const KEY_DOWN: u32 = 10;
const KEY_UP: u32 = 11;
const FLAGS_CHANGED: u32 = 12;
const DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
const DISABLED_BY_USER_INPUT: u32 = 0xFFFF_FFFF;
const FIELD_KEYCODE: u32 = 9;
const FIELD_USER_DATA: u32 = 42;

pub const ESCAPE: u16 = 53;

type Callback = extern "C" fn(proxy: *mut c_void, kind: u32, event: *mut c_void, refcon: *mut c_void) -> *mut c_void;

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn CGEventTapCreate(tap: u32, place: u32, options: u32, mask: u64, callback: Callback, refcon: *mut c_void) -> CFTypeRef;
    fn CGEventTapEnable(tap: CFTypeRef, enable: bool);
    fn CGEventGetIntegerValueField(event: *mut c_void, field: u32) -> i64;
    fn CGEventGetFlags(event: *mut c_void) -> u64;
    fn CGPreflightListenEventAccess() -> bool;
    fn CGRequestListenEventAccess() -> bool;
    fn CFMachPortCreateRunLoopSource(allocator: *const c_void, port: CFTypeRef, order: isize) -> CFTypeRef;
    fn CFRunLoopGetCurrent() -> CFTypeRef;
    fn CFRunLoopAddSource(run_loop: CFTypeRef, source: CFTypeRef, mode: CFStringRef);
    fn CFRunLoopRun();
    static kCFRunLoopCommonModes: CFStringRef;
}

/// The code the watch reports for a key name from the settings ("right option", "f9", ...).
pub fn key_code(name: &str) -> Option<u16> {
    Some(match name.to_lowercase().as_str() {
        "right option" | "right alt" => 61,
        "left option" => 58,
        "right command" | "right cmd" => 54,
        "right shift" => 60,
        "right ctrl" => 62,
        "left ctrl" => 59,
        "caps lock" => 57,
        "fn" => 63,
        other => crate::input::code_for(other).ok().filter(|_| other.chars().count() > 1)?.0,
    })
}

/// The flag that says a modifier key is down, by the key's code.
fn modifier_flag(code: u16) -> Option<u64> {
    match code {
        54 | 55 => Some(crate::ffi::FLAG_COMMAND),
        56 | 60 => Some(crate::ffi::FLAG_SHIFT),
        58 | 61 => Some(crate::ffi::FLAG_OPTION),
        59 | 62 => Some(crate::ffi::FLAG_CONTROL),
        57 => Some(0x1_0000),
        63 => Some(0x80_0000),
        _ => None,
    }
}

struct Watch {
    on_key: Box<dyn Fn(u16, bool)>,
    down: HashSet<u16>,
    tap: CFTypeRef,
}

extern "C" fn callback(_proxy: *mut c_void, kind: u32, event: *mut c_void, refcon: *mut c_void) -> *mut c_void {
    let watch = unsafe { &mut *(refcon as *mut Watch) };
    unsafe {
        if kind == DISABLED_BY_TIMEOUT || kind == DISABLED_BY_USER_INPUT {
            CGEventTapEnable(watch.tap, true); // macOS switches a slow tap off: switch it on again
        } else if CGEventGetIntegerValueField(event, FIELD_USER_DATA) != TAG {
            let code = CGEventGetIntegerValueField(event, FIELD_KEYCODE) as u16;
            if kind == FLAGS_CHANGED {
                // A modifier key moved. The event says which key and which flags are now set, not which
                // way it went: it went down if its flag is set and we had not seen it down.
                if let Some(flag) = modifier_flag(code) {
                    let down = CGEventGetFlags(event) & flag != 0 && !watch.down.contains(&code);
                    if down {
                        watch.down.insert(code);
                    } else {
                        watch.down.remove(&code);
                    }
                    (watch.on_key)(code, down);
                }
            } else if kind == KEY_DOWN || kind == KEY_UP {
                (watch.on_key)(code, kind == KEY_DOWN);
            }
        }
    }
    event
}

/// Does macOS let this program hear keys pressed in other programs (Input Monitoring)?
pub fn allowed() -> bool {
    unsafe { CGPreflightListenEventAccess() }
}

/// Have macOS ask for Input Monitoring, which also puts this program in that list in System Settings.
pub fn request() {
    unsafe {
        CGRequestListenEventAccess();
    }
}

/// Report every key going down or up to `on_key(code, down)`, from a thread of its own, for as long
/// as the program runs. False when macOS does not allow it (Input Monitoring).
pub fn watch(on_key: impl Fn(u16, bool) + Send + 'static) -> bool {
    if !unsafe { CGPreflightListenEventAccess() } {
        return false; // without it macOS hands over a tap that hears nothing
    }
    let (ready, started) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("updraft-keys".into())
        .spawn(move || unsafe {
            let watch = Box::into_raw(Box::new(Watch { on_key: Box::new(on_key), down: HashSet::new(), tap: std::ptr::null() }));
            let mask = 1u64 << KEY_DOWN | 1u64 << KEY_UP | 1u64 << FLAGS_CHANGED;
            let tap = CGEventTapCreate(SESSION_TAP, HEAD_INSERT, LISTEN_ONLY, mask, callback, watch.cast());
            if tap.is_null() {
                drop(Box::from_raw(watch));
                let _ = ready.send(false);
                return;
            }
            (*watch).tap = tap;
            let source = CFMachPortCreateRunLoopSource(std::ptr::null(), tap, 0);
            CFRunLoopAddSource(CFRunLoopGetCurrent(), source, kCFRunLoopCommonModes);
            CGEventTapEnable(tap, true);
            let _ = ready.send(true);
            CFRunLoopRun();
        })
        .is_ok()
        && started.recv().unwrap_or(false)
}
