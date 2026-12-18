//! Updraft's Windows layer: the real desktop, as the agent uses it.
//!
//! Written on a Mac and type-checked for Windows there; see the README for what has and has not
//! been run on a Windows PC.

#![cfg(windows)]

mod elements;
mod input;
mod screen;

use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use updraft_core::desktop::{resolve_open, Desktop, Done, Element, Fingerprint, Foreground};
use updraft_core::frame::Frame;
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{SetForegroundWindow, SW_SHOWNORMAL};

use elements::{Automation, Control};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Programs that may be started by their plain name when the Start menu does not list them.
const PLAIN_APPS: [&str; 9] = ["notepad", "calc", "mspaint", "explorer", "snippingtool", "msedge", "chrome", "firefox", "code"];

/// The main screen, in pixels.
pub fn screen_size() -> (i64, i64) {
    screen::screen_size()
}

/// (name, id) of every program in the Start menu.
pub fn installed_apps() -> Vec<(String, String)> {
    let listed = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", "Get-StartApps | Select-Object Name,AppID | ConvertTo-Json -Compress"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    let Ok(listed) = listed else {
        return Vec::new();
    };
    let data: serde_json::Value = serde_json::from_slice(&listed.stdout).unwrap_or_default();
    let items = match data {
        serde_json::Value::Array(items) => items,
        one @ serde_json::Value::Object(_) => vec![one],
        _ => Vec::new(),
    };
    let text = |item: &serde_json::Value, name: &str| item.get(name).and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(str::to_string);
    items.iter().filter_map(|item| Some((text(item, "Name")?, text(item, "AppID")?))).collect()
}

/// Where a program of this plain name is, by the search path.
fn which(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|dir| dir.join(format!("{name}.exe"))).find(|file| file.is_file())
}

pub struct WinDesktop {
    automation: Option<Automation>,
    /// The system's handle for each element of the last look, by element number.
    controls: HashMap<u64, Control>,
    /// The plain text in the window in front, as of the last look.
    pub texts: Vec<String>,
    apps: Option<Vec<(String, String)>>,
}

impl Default for WinDesktop {
    fn default() -> Self {
        WinDesktop::new()
    }
}

impl WinDesktop {
    pub fn new() -> WinDesktop {
        // per-monitor DPI awareness, so every coordinate is a physical pixel
        let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        WinDesktop { automation: Automation::new(), controls: HashMap::new(), texts: Vec::new(), apps: None }
    }
}

impl Desktop for WinDesktop {
    fn frame(&mut self, tier: &str) -> Result<Frame, String> {
        screen::capture(tier)
    }

    fn elements(&mut self) -> Vec<Element> {
        self.controls.clear();
        self.texts.clear();
        let Some(automation) = &self.automation else {
            return Vec::new();
        };
        let window = screen::front_window();
        if window.is_invalid() {
            return Vec::new();
        }
        let seen = automation.snapshot(window, 120, Duration::from_millis(1200));
        self.controls = seen.elements.iter().map(|e| e.id).zip(seen.controls).collect();
        self.texts = seen.texts;
        seen.elements
    }

    fn foreground(&mut self) -> Foreground {
        screen::foreground()
    }

    fn pointer(&mut self) -> (i64, i64) {
        input::cursor()
    }

    fn at_point(&mut self, x: i64, y: i64) -> (String, String, bool) {
        match self.automation.as_ref().and_then(|a| a.at_point(x, y)) {
            Some(c) => (elements::name(&c), elements::kind(&c).to_string(), elements::password(&c)),
            None => (String::new(), String::new(), false),
        }
    }

    fn focus_is_password(&mut self) -> bool {
        self.automation.as_ref().and_then(|a| a.focused()).is_some_and(|c| elements::password(&c))
    }

    fn focus_name(&mut self) -> String {
        match self.automation.as_ref().and_then(|a| a.focused()) {
            Some(c) if !elements::password(&c) => format!("{} {}", elements::name(&c), elements::class(&c)).trim().chars().take(120).collect(),
            _ => String::new(),
        }
    }

    fn focus_info(&mut self) -> Option<(String, String)> {
        let c = self.automation.as_ref()?.focused()?;
        let kind = elements::kind(&c);
        Some((kind.strip_suffix("Control").unwrap_or(kind).to_string(), elements::name(&c).chars().take(80).collect()))
    }

    fn still_there(&mut self, e: &Element) -> bool {
        self.controls.get(&e.id).is_some_and(|control| elements::still_there(e, control))
    }

    fn modifiers_held(&mut self) -> bool {
        input::modifiers_held()
    }

    fn fingerprint(&mut self) -> Option<Fingerprint> {
        let window = screen::front_window();
        Some(((!window.is_invalid()).then_some(window.0 as i64), screen::sample(172, 72)?))
    }

    fn bring_front(&mut self, window: i64) {
        let _ = unsafe { SetForegroundWindow(HWND(window as _)) };
    }

    fn click(&mut self, x: i64, y: i64, button: &str, double: bool) -> Done {
        input::click(x, y, button, double)
    }

    fn move_to(&mut self, x: i64, y: i64) -> Done {
        input::move_to(x, y, 40);
        Ok(())
    }

    fn drag(&mut self, x1: i64, y1: i64, x2: i64, y2: i64) -> Done {
        input::drag(x1, y1, x2, y2)
    }

    fn scroll(&mut self, direction: &str, amount: i64) -> Done {
        input::scroll(direction, amount)
    }

    fn press(&mut self, keys: &[String]) -> Done {
        input::press(keys)
    }

    fn type_text(&mut self, text: &str, should_stop: &mut dyn FnMut() -> bool) -> Result<usize, String> {
        input::type_text(text, should_stop)
    }

    fn set_value(&mut self, e: &Element, text: &str) -> bool {
        !e.password && self.controls.get(&e.id).is_some_and(|control| elements::set_value(control, text))
    }

    fn select_all(&self) -> Vec<Vec<String>> {
        // Ctrl+A is not honoured by every text box
        vec![vec!["ctrl".into(), "home".into()], vec!["ctrl".into(), "shift".into(), "end".into()]]
    }

    fn resolve_open(&mut self, target: &str, exact: bool) -> Option<(String, Vec<String>)> {
        let t = target.trim().trim_matches('"');
        let drive_path = t.len() >= 3 && t.as_bytes()[0].is_ascii_alphabetic() && t.as_bytes()[1] == b':' && matches!(t.as_bytes()[2], b'\\' | b'/');
        if drive_path && Path::new(t).is_dir() {
            return Some((t.to_string(), vec!["path".into(), t.to_string()])); // local drives only
        }
        let apps = self.apps.get_or_insert_with(installed_apps);
        let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
        if let Some(found) = resolve_open(target, exact, apps, &home) {
            return Some(found);
        }
        let low = t.to_lowercase();
        let file = PLAIN_APPS.contains(&low.as_str()).then(|| which(&low)).flatten()?;
        Some((low, vec!["path".into(), file.to_string_lossy().into_owned()]))
    }

    fn open(&mut self, command: &[String]) -> Done {
        let [kind, value] = command else {
            return Err("nothing to open".into());
        };
        if kind == "app" {
            return Command::new("explorer.exe").arg(format!("shell:AppsFolder\\{value}")).spawn().map(|_| ()).map_err(|e| format!("it could not be opened: {e}"));
        }
        // a web address, a folder or an allow-listed program only
        let result = unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(value.as_str()), None, None, SW_SHOWNORMAL) };
        if result.0 as isize > 32 {
            Ok(())
        } else {
            Err("it could not be opened".into())
        }
    }
}
