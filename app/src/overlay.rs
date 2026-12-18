//! What the agent draws on the screen, and the native touches the floating windows need.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use slint::{ComponentHandle, Model, ModelRc, VecModel, Weak};
use updraft_core::agent::Ui;

use crate::panel::{Ink, Overlay};

/// Make a Slint window float over everything on every desktop, without a shadow; `click_through`
/// lets the mouse reach whatever is under it.

/// The system's own window behind a Slint window.
#[cfg(target_os = "macos")]
fn native(window: &slint::Window) -> Option<*mut objc2::runtime::AnyObject> {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = window.window_handle();
    let handle = handle.window_handle().ok()?;
    let RawWindowHandle::AppKit(view) = handle.as_raw() else {
        return None;
    };
    let view = view.ns_view.as_ptr() as *mut AnyObject;
    let native: *mut AnyObject = unsafe { msg_send![view, window] };
    (!native.is_null()).then_some(native)
}

#[cfg(target_os = "macos")]
pub fn float(window: &slint::Window, click_through: bool) {
    use objc2::msg_send;
    let Some(native) = native(window) else {
        return;
    };
    unsafe {
        let _: () = msg_send![native, setLevel: 25isize]; // with the menu bar's own items
        let _: () = msg_send![native, setCollectionBehavior: 1usize | 16 | 64]; // every desktop, stays put, not in the window cycle
        let _: () = msg_send![native, setHasShadow: false];
        if click_through {
            let _: () = msg_send![native, setIgnoresMouseEvents: true];
        }
    }
}


/// Put a floating window on the screen or take it off, without making this program the active
/// one: the keyboard stays with whatever the person is working in. (Slint's own `show` would take
/// it.) With `key`, the window does take the keyboard: for the box a request is typed into.
#[cfg(target_os = "macos")]
pub fn order(window: &slint::Window, front: bool, key: bool) {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    let Some(native) = native(window) else {
        return;
    };
    WANTED.lock().unwrap().insert(native as usize, front);
    unsafe {
        if !front {
            let _: () = msg_send![native, orderOut: std::ptr::null::<AnyObject>()];
        } else if key {
            bring_forward();
            let _: () = msg_send![native, makeKeyAndOrderFront: std::ptr::null::<AnyObject>()];
        } else {
            let _: () = msg_send![native, orderFrontRegardless];
        }
    }
}

/// Which floating windows should be on the screen, by their system window.
#[cfg(target_os = "macos")]
static WANTED: std::sync::Mutex<std::collections::BTreeMap<usize, bool>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Take off the screen any floating window that should not be there. The window library puts its
/// windows up by itself when its loop starts, and macOS can bring them back when the app is opened
/// a second time; how soon that happens is not known, so this is called again and again.
#[cfg(target_os = "macos")]
pub fn enforce() {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    // windows made before the loop ran have no system window until now: settle them first
    PENDING.with(|pending| pending.borrow_mut().retain(|settle| !settle()));
    for (&native, &front) in WANTED.lock().unwrap().iter() {
        let native = native as *mut AnyObject;
        unsafe {
            let visible: bool = msg_send![native, isVisible];
            if visible && !front {
                let _: () = msg_send![native, orderOut: std::ptr::null::<AnyObject>()];
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub fn enforce() {}

thread_local! {
    /// Windows waiting for their system window; each returns true once it has been dealt with.
    static PENDING: std::cell::RefCell<Vec<Box<dyn Fn() -> bool>>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(not(target_os = "macos"))]
pub fn order(window: &slint::Window, front: bool, _key: bool) {
    let _ = if front { window.show() } else { window.hide() };
}

/// Make a floating window once, at start, placed and sized, and leave it off the screen. Its
/// system window may not exist until the loop runs: `enforce` finishes the job then.
pub fn prepare<T: slint::ComponentHandle + 'static>(component: &T, at: (f32, f32), size: (f32, f32), click_through: bool) {
    let window = component.window();
    window.set_size(slint::LogicalSize::new(size.0, size.1));
    if cfg!(target_os = "macos") {
        let _ = window.show();
    }
    // The toolkit puts every window on screen when the loop starts, before it can be taken off
    // again: start far outside the screen so that moment is never seen.
    #[cfg(target_os = "macos")]
    window.set_position(slint::LogicalPosition::new(at.0, -30000.0));
    #[cfg(not(target_os = "macos"))]
    window.set_position(slint::LogicalPosition::new(at.0, at.1));
    #[cfg(target_os = "macos")]
    {
        let weak = component.as_weak();
        PENDING.with(|pending| {
            pending.borrow_mut().push(Box::new(move || {
                let Some(component) = weak.upgrade() else {
                    return true;
                };
                let Some(native) = native(component.window()) else {
                    return false;
                };
                float(component.window(), click_through);
                // unless something has asked for it to be shown meanwhile
                let wanted = *WANTED.lock().unwrap().entry(native as usize).or_insert(false);
                if !wanted {
                    unsafe {
                        let _: () = objc2::msg_send![native, orderOut: std::ptr::null::<objc2::runtime::AnyObject>()];
                    }
                }
                component.window().set_position(slint::LogicalPosition::new(at.0, at.1));
                true
            }));
        });
    }
    #[cfg(not(target_os = "macos"))]
    let _ = click_through;
}

pub fn screen() -> (f32, f32) {
    #[cfg(target_os = "macos")]
    {
        let (w, h) = updraft_macos::screen_size();
        (w as f32, h as f32)
    }
    #[cfg(not(target_os = "macos"))]
    {
        (1920.0, 1080.0)
    }
}

/// The agent's hands on the overlay. Every call is passed to the window's own thread.
#[derive(Clone)]
pub struct OverlayUi {
    overlay: Weak<Overlay>,
    /// Counts what was shown, so a timer only takes down what it put up.
    shown: Arc<AtomicU64>,
    /// The same for the capsule, which has its own clock.
    capsule: Arc<AtomicU64>,
    /// Live is on: its bar says what is going on, so the capsule stays away.
    pub quiet: Arc<std::sync::atomic::AtomicBool>,
}

impl OverlayUi {
    pub fn new(overlay: &Overlay) -> OverlayUi {
        overlay.set_inks(ModelRc::new(VecModel::<Ink>::default()));
        OverlayUi { overlay: overlay.as_weak(), shown: Arc::new(AtomicU64::new(0)), capsule: Arc::new(AtomicU64::new(0)), quiet: Arc::default() }
    }

    fn change(&self, change: impl FnOnce(&Overlay) + Send + 'static) {
        let _ = self.overlay.upgrade_in_event_loop(move |overlay| {
            change(&overlay);
            let empty = !overlay.get_dot_on() && overlay.get_said().is_empty() && overlay.get_inks().row_count() == 0 && overlay.get_glow().is_empty() && overlay.get_capsule().is_empty();
            order(overlay.window(), !empty, false);
        });
    }

    /// Take something down after a while, unless something newer has been shown since.
    fn later(&self, after: Duration, undo: impl FnOnce(&Overlay) + Send + 'static) {
        let mark = self.shown.fetch_add(1, Ordering::SeqCst) + 1;
        let ui = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(after);
            if ui.shown.load(Ordering::SeqCst) == mark {
                ui.change(undo);
            }
        });
    }

    /// Light the screen's edges for a state ("working", "hearing"), or put the light out ("").
    pub fn glow(&self, kind: &str) {
        let kind = slint::SharedString::from(kind);
        self.change(move |overlay| {
            if overlay.get_glow() != kind {
                overlay.set_glow(kind);
            }
        });
    }

    /// Nothing left on the screen: when a request ends.
    pub fn wipe(&self) {
        self.shown.fetch_add(1, Ordering::SeqCst);
        self.change(|overlay| {
            overlay.set_dot_on(false);
            overlay.set_said("".into());
            overlay.set_inks(ModelRc::new(VecModel::<Ink>::default()));
        });
    }

    /// The capsule at the bottom of the screen: what Updraft is doing, in a word and a line.
    pub fn capsule(&self, state: &str, text: &str) {
        let mark = self.capsule.fetch_add(1, Ordering::SeqCst) + 1;
        let state = if state == "idle" || self.quiet.load(Ordering::SeqCst) { "" } else { state };
        let (shown, about) = (slint::SharedString::from(state), slint::SharedString::from(text));
        self.change(move |overlay| {
            overlay.set_capsule(shown);
            overlay.set_capsule_text(about);
        });
        if state.is_empty() {
            return;
        }
        let stay = if matches!(state, "done" | "error" | "paused") { 7 } else { 180 };
        let ui = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(stay));
            if ui.capsule.load(Ordering::SeqCst) == mark {
                ui.change(|overlay| overlay.set_capsule("".into()));
            }
        });
    }
}

fn arrow_path(x1: f32, y1: f32, x2: f32, y2: f32) -> String {
    let (dx, dy) = (x2 - x1, y2 - y1);
    let length = (dx * dx + dy * dy).sqrt().max(1.0);
    let (ux, uy) = (dx / length, dy / length);
    let (bx, by) = (x2 - ux * 18.0, y2 - uy * 18.0);
    let (lx, ly) = (bx - uy * 9.0, by + ux * 9.0);
    let (rx, ry) = (bx + uy * 9.0, by - ux * 9.0);
    format!("M {x1} {y1} L {x2} {y2} M {lx} {ly} L {x2} {y2} L {rx} {ry}")
}

impl Ui for OverlayUi {
    fn status(&mut self, state: &str, text: &str) {
        self.capsule(state, &text.chars().take(120).collect::<String>());
    }

    fn target(&mut self, x: i64, y: i64, label: &str) {
        let label = slint::SharedString::from(label);
        self.change(move |overlay| {
            overlay.set_dot_x(x as f32);
            overlay.set_dot_y(y as f32);
            overlay.set_dot_label(label);
            overlay.set_dot_on(true);
        });
        self.later(Duration::from_secs(4), |overlay| overlay.set_dot_on(false));
    }

    fn say(&mut self, text: &str) {
        let text = slint::SharedString::from(text);
        self.change(move |overlay| overlay.set_said(text));
        self.later(Duration::from_secs(9), |overlay| overlay.set_said("".into()));
    }

    fn ink(&mut self, kind: &str, coords: &[i64], label: &str) {
        let c: Vec<f32> = coords.iter().map(|v| *v as f32).collect();
        let ink = match (kind, c.as_slice()) {
            ("point", [x, y]) => Ink { kind: "point".into(), x: *x, y: *y, w: 0.0, h: 0.0, label: label.into(), path: "".into() },
            ("box", [x1, y1, x2, y2]) => {
                Ink { kind: "box".into(), x: x1.min(*x2), y: y1.min(*y2), w: (x2 - x1).abs(), h: (y2 - y1).abs(), label: label.into(), path: "".into() }
            }
            ("arrow", [x1, y1, x2, y2]) => {
                Ink { kind: "arrow".into(), x: *x1, y: *y1, w: 0.0, h: 0.0, label: label.into(), path: arrow_path(*x1, *y1, *x2, *y2).into() }
            }
            _ => return,
        };
        self.change(move |overlay| {
            let inks = overlay.get_inks();
            if let Some(list) = inks.as_any().downcast_ref::<VecModel<Ink>>() {
                list.push(ink);
            }
        });
    }

    fn clear(&mut self) {
        self.change(|overlay| {
            overlay.set_said("".into());
            overlay.set_inks(ModelRc::new(VecModel::<Ink>::default()));
        });
    }
}

/// Make this program the one that gets the keyboard, so a request can be typed at once.
#[cfg(target_os = "macos")]
pub fn bring_forward() {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        if !app.is_null() {
            let _: () = msg_send![app, activateIgnoringOtherApps: true];
        }
    }
}

