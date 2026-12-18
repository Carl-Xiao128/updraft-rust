//! Updraft's macOS layer: the real desktop, as the agent uses it.
//!
//! Permissions, each granted in System Settings > Privacy & Security to the app that started this
//! program (the terminal, until Updraft is an app of its own): Accessibility (send input, read
//! controls) and Screen Recording (pictures of other programs' windows).

#![cfg(target_os = "macos")]

mod elements;
mod ffi;
mod input;
pub mod keys;
mod screen;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use core_foundation::base::TCFType;
use core_foundation::boolean::CFBoolean;
use core_foundation::bundle::CFBundle;
use core_foundation::dictionary::CFDictionary;
use core_foundation::string::CFString;
use core_foundation::url::CFURL;
use updraft_core::desktop::{resolve_open, Desktop, Done, Element, Fingerprint, Foreground};
use updraft_core::frame::Frame;

use elements::Facts;
use ffi::Cf;

/// Open System Settings on the page for one of the permissions `checks` lists, by its name there.
/// The address is fixed here, never taken from anywhere else.
pub fn open_privacy(name: &str) {
    // Not again within a few seconds: one thing that fails ten times must not open ten windows.
    static OPENED: std::sync::Mutex<Option<(String, std::time::Instant)>> = std::sync::Mutex::new(None);
    let mut opened = OPENED.lock().unwrap();
    if opened.as_ref().is_some_and(|(last, at)| last == name && at.elapsed().as_secs() < 8) {
        return;
    }
    *opened = Some((name.to_string(), std::time::Instant::now()));
    drop(opened);
    let page = match name {
        "Accessibility" => "Privacy_Accessibility",
        "Screen Recording" => "Privacy_ScreenCapture",
        "Input Monitoring" => "Privacy_ListenEvent",
        "Microphone" => "Privacy_Microphone",
        _ => return,
    };
    let _ = Command::new("open").arg(format!("x-apple.systempreferences:com.apple.preference.security?{page}")).spawn();
}

/// The main screen, in points.
pub fn screen_size() -> (i64, i64) {
    screen::screen_size()
}

/// May this process send input and read other programs' controls (Accessibility)?
pub fn trusted() -> bool {
    unsafe { ffi::AXIsProcessTrusted() != 0 }
}

/// (ok, what, how to fix) for each permission macOS wants. `ask`: have macOS show its own prompt
/// for the missing ones, which also adds this program to the lists in System Settings.
pub fn checks(ask: bool) -> Vec<(bool, &'static str, String)> {
    if ask {
        unsafe {
            if !trusted() {
                let prompt = CFDictionary::from_CFType_pairs(&[(CFString::new("AXTrustedCheckOptionPrompt").as_CFType(), CFBoolean::true_value().as_CFType())]);
                ffi::AXIsProcessTrustedWithOptions(prompt.as_concrete_TypeRef());
            }
            if !keys::allowed() {
                keys::request();
            }
            if !ffi::CGPreflightScreenCaptureAccess() {
                ffi::CGRequestScreenCaptureAccess();
            }
        }
    }
    // macOS gives these permissions to the app that started the program: the bundle itself, or the terminal.
    let bundled = std::env::current_exe().is_ok_and(|exe| exe.to_string_lossy().contains(".app/Contents/MacOS/"));
    let who = if bundled { "Updraft Rust" } else { "the app that runs Updraft (your terminal)" };
    let fix = |page: &str| format!("System Settings > Privacy & Security > {page}: turn on {who}, then start Updraft again.");
    vec![
        (trusted(), "Accessibility: send clicks and keys, read buttons and fields", fix("Accessibility")),
        (
            unsafe { ffi::CGPreflightScreenCaptureAccess() },
            "Screen Recording: see other programs' windows",
            format!("{} Without it screenshots show only the desktop picture.", fix("Screen & System Audio Recording")),
        ),
        (keys::allowed(), "Input Monitoring: the talk key and Esc twice", fix("Input Monitoring")),
    ]
}

/// For the app's start: the names of the permissions still missing. Has macOS show its own prompts
/// (which also puts this program in the lists) and opens the page of the first missing one.
pub fn request_permissions() -> Vec<String> {
    let missing: Vec<String> =
        checks(true).iter().filter(|(ok, _, _)| !ok).map(|(_, what, _)| what.split(':').next().unwrap_or(what).trim().to_string()).collect();
    if let Some(first) = missing.first() {
        open_privacy(first);
    }
    missing
}

/// (name, path) of every app in the Applications folders, by name.
pub fn installed_apps() -> Vec<(String, String)> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let mut apps: Vec<(String, String)> = Vec::new();
    let mut add = |path: &Path| {
        if let (Some("app"), Some(name)) = (path.extension().and_then(|e| e.to_str()), path.file_stem().and_then(|s| s.to_str())) {
            if !apps.iter().any(|(known, _)| known == name) {
                apps.push((name.to_string(), path.to_string_lossy().into_owned()));
            }
            return true;
        }
        false
    };
    for folder in [PathBuf::from("/Applications"), PathBuf::from("/System/Applications"), home.join("Applications")] {
        let listed = |dir: &Path| -> Vec<PathBuf> {
            let mut found: Vec<PathBuf> = std::fs::read_dir(dir).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
            found.sort();
            found
        };
        let top = listed(&folder);
        for path in &top {
            add(path);
        }
        for path in top.iter().filter(|p| p.is_dir() && p.extension().is_none_or(|e| e != "app")) {
            for inner in listed(path) {
                add(&inner);
            }
        }
    }
    apps.sort();
    apps
}

/// The program as the safety gate knows it: its bundle identifier in lower case
/// ("com.apple.terminal"), which is the same in every system language; the file name for a
/// program that has none.
fn process_name(pid: i32) -> String {
    let mut buffer = vec![0u8; 4096];
    let length = unsafe { ffi::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    if length <= 0 {
        return String::new();
    }
    let path = PathBuf::from(String::from_utf8_lossy(&buffer[..length as usize]).into_owned());
    let bundle = path.ancestors().find(|p| p.extension().is_some_and(|e| e == "app"));
    let id = bundle.and_then(|dir| CFBundle::new(CFURL::from_path(dir, true)?)).and_then(|b| {
        let info = b.info_dictionary();
        Cf::kept(info.as_CFTypeRef())?.entry("CFBundleIdentifier")?.string()
    });
    id.or_else(|| path.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default().to_lowercase()
}

pub struct MacDesktop {
    /// The system's handle for each element of the last look, by element number.
    controls: HashMap<u64, Cf>,
    /// The plain text in the window in front, as of the last look.
    pub texts: Vec<String>,
    apps: Option<Vec<(String, String)>>,
    names: HashMap<i32, String>,
    woken: HashSet<i32>,
    /// Processes whose windows are left out of pictures for the model (Updraft's own, later).
    pub leave_out: Vec<i32>,
    settings_opened: Option<Instant>,
}

impl Default for MacDesktop {
    fn default() -> Self {
        MacDesktop::new()
    }
}

impl MacDesktop {
    pub fn new() -> MacDesktop {
        MacDesktop { controls: HashMap::new(), texts: Vec::new(), apps: None, names: HashMap::new(), woken: HashSet::new(), leave_out: Vec::new(), settings_opened: None }
    }

    /// The process that has the keyboard, or failing that owns the frontmost window.
    fn front_pid(&self) -> i32 {
        if trusted() {
            if let Some(pid) = elements::focused_pid() {
                return pid;
            }
        }
        screen::front_window().map_or(0, |(pid, _, _)| pid)
    }

    /// Without the Accessibility permission nothing can be sent: say so, and show where to turn it on.
    /// Not again within a few seconds: one request that fails ten times must not open ten windows.
    fn need_trust(&mut self) -> Done {
        if trusted() {
            return Ok(());
        }
        if self.settings_opened.is_none_or(|at| at.elapsed() > Duration::from_secs(8)) {
            self.settings_opened = Some(Instant::now());
            // the address is fixed here, never the model's
            let _ = Command::new("open").arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility").spawn();
        }
        Err("macOS has not allowed Updraft to control this Mac. System Settings is open on the page: turn on the terminal you run \
             Updraft from under Privacy & Security > Accessibility, then start it again."
            .into())
    }
}

impl Desktop for MacDesktop {
    fn frame(&mut self, tier: &str) -> Result<Frame, String> {
        screen::capture(tier, &self.leave_out)
    }

    fn elements(&mut self) -> Vec<Element> {
        self.controls.clear();
        self.texts.clear();
        let pid = self.front_pid();
        if !trusted() || pid == 0 {
            return Vec::new();
        }
        let seen = elements::snapshot(pid, &mut self.woken, 120, Duration::from_millis(1200));
        self.controls = seen.elements.iter().map(|e| e.id).zip(seen.controls).collect();
        self.texts = seen.texts;
        seen.elements
    }

    fn foreground(&mut self) -> Foreground {
        let pid = self.front_pid();
        let front = screen::front_window();
        let number = front.as_ref().filter(|(owner, _, _)| *owner == pid).map_or(0, |(_, number, _)| *number);
        let mut title = String::new();
        if pid != 0 && trusted() {
            title = elements::application(pid)
                .and_then(|app| ffi::attribute(&app, "AXFocusedWindow"))
                .and_then(|window| ffi::attribute(&window, "AXTitle"))
                .and_then(|t| t.string())
                .unwrap_or_default();
        }
        if title.is_empty() {
            title = front.filter(|(owner, _, _)| *owner == pid).map(|(_, _, name)| name).unwrap_or_default();
        }
        let process = self.names.entry(pid).or_insert_with(|| process_name(pid)).clone();
        Foreground { process, title, class: String::new(), window: (pid != 0).then_some((pid as i64) << 32 | number) }
    }

    fn pointer(&mut self) -> (i64, i64) {
        input::cursor()
    }

    fn at_point(&mut self, x: i64, y: i64) -> (String, String, bool) {
        if !trusted() {
            return (String::new(), String::new(), false);
        }
        elements::at_point(x, y)
    }

    fn focus_is_password(&mut self) -> bool {
        trusted() && elements::focused().is_some_and(|c| Facts::of(&c).secure())
    }

    fn focus_name(&mut self) -> String {
        let Some(control) = elements::focused().filter(|_| trusted()) else {
            return String::new();
        };
        let facts = Facts::of(&control);
        if facts.secure() {
            return String::new();
        }
        format!("{} {}", facts.name(), facts.role()).trim().chars().take(120).collect()
    }

    fn focus_info(&mut self) -> Option<(String, String)> {
        let control = elements::focused().filter(|_| trusted())?;
        let facts = Facts::of(&control);
        let kind = facts.kind();
        Some((kind.strip_suffix("Control").unwrap_or(kind).to_string(), facts.name().chars().take(80).collect()))
    }

    fn read(&mut self, e: Option<&Element>, limit: usize) -> Option<String> {
        let held = match e {
            Some(e) if e.password => None,
            Some(e) => elements::value(self.controls.get(&e.id)?),
            None => elements::value(&elements::focused().filter(|_| trusted())?),
        }?;
        Some(held.chars().take(limit).collect())
    }

    fn still_there(&mut self, e: &Element) -> bool {
        self.controls.get(&e.id).is_some_and(|control| elements::still_there(e, control))
    }

    fn modifiers_held(&mut self) -> bool {
        input::modifiers_held()
    }

    fn fingerprint(&mut self) -> Option<Fingerprint> {
        let window = screen::front_window().map(|(pid, number, _)| (pid as i64) << 32 | number);
        Some((window, screen::sample(172, 72, &self.leave_out)?))
    }

    fn bring_front(&mut self, window: i64) {
        if let Some(app) = elements::application((window >> 32) as i32) {
            ffi::set_attribute(&app, "AXFrontmost", CFBoolean::true_value().as_CFTypeRef());
        }
    }

    fn click(&mut self, x: i64, y: i64, button: &str, double: bool) -> Done {
        self.need_trust()?;
        input::click(x, y, button, double);
        Ok(())
    }

    fn move_to(&mut self, x: i64, y: i64) -> Done {
        self.need_trust()?;
        input::move_to(x, y, 40, false);
        Ok(())
    }

    fn drag(&mut self, x1: i64, y1: i64, x2: i64, y2: i64) -> Done {
        self.need_trust()?;
        input::drag(x1, y1, x2, y2);
        Ok(())
    }

    fn scroll(&mut self, direction: &str, amount: i64) -> Done {
        self.need_trust()?;
        input::scroll(direction, amount);
        Ok(())
    }

    fn press(&mut self, keys: &[String]) -> Done {
        self.need_trust()?;
        input::press(keys)
    }

    fn type_text(&mut self, text: &str, should_stop: &mut dyn FnMut() -> bool) -> Result<usize, String> {
        self.need_trust()?;
        Ok(input::type_text(text, should_stop))
    }

    fn set_value(&mut self, e: &Element, text: &str) -> bool {
        !e.password && self.controls.get(&e.id).is_some_and(|control| elements::set_value(control, text))
    }

    fn select_all(&self) -> Vec<Vec<String>> {
        vec![vec!["win".into(), "a".into()]]
    }

    fn resolve_open(&mut self, target: &str, exact: bool) -> Option<(String, Vec<String>)> {
        let apps = self.apps.get_or_insert_with(installed_apps);
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        resolve_open(target, exact, apps, &home)
    }

    fn open(&mut self, command: &[String]) -> Done {
        let [kind, value] = command else {
            return Err("nothing to open".into());
        };
        let mut open = Command::new("open");
        if kind == "app" {
            open.arg("-a");
        }
        open.arg(value).spawn().map(|_| ()).map_err(|e| format!("it could not be opened: {e}"))
    }
}
