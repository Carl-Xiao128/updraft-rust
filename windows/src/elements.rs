//! The accessibility view of the foreground window (Windows UI Automation).
//!
//! A model that can say `click #7` instead of guessing pixels is far more accurate on a wide
//! screen. Password values are never read.

use std::time::{Duration, Instant};

use updraft_core::desktop::Element;
use windows::core::{Interface, BSTR};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTreeWalker, IUIAutomationValuePattern, UIA_ValuePatternId};

/// A UI Automation object. Every thread that uses one has joined the multithreaded apartment
/// (`join`), where these objects may be used from any thread.
pub struct Control(pub IUIAutomationElement);
unsafe impl Send for Control {}

pub struct Automation {
    uia: IUIAutomation,
    walker: IUIAutomationTreeWalker,
}
unsafe impl Send for Automation {}

/// Set the calling thread up for UI Automation; harmless when it already is.
pub fn join() {
    thread_local! {
        static JOINED: () = unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); };
    }
    JOINED.with(|_| ());
}

fn kind_name(id: i32) -> &'static str {
    const NAMES: [&str; 41] = [
        "ButtonControl", "CalendarControl", "CheckBoxControl", "ComboBoxControl", "EditControl", "HyperlinkControl", "ImageControl", "ListItemControl",
        "ListControl", "MenuControl", "MenuBarControl", "MenuItemControl", "ProgressBarControl", "RadioButtonControl", "ScrollBarControl", "SliderControl",
        "SpinnerControl", "StatusBarControl", "TabControl", "TabItemControl", "TextControl", "ToolBarControl", "ToolTipControl", "TreeControl",
        "TreeItemControl", "CustomControl", "GroupControl", "ThumbControl", "DataGridControl", "DataItemControl", "DocumentControl", "SplitButtonControl",
        "WindowControl", "PaneControl", "HeaderControl", "HeaderItemControl", "TableControl", "TitleBarControl", "SeparatorControl", "SemanticZoomControl",
        "AppBarControl",
    ];
    usize::try_from(id - 50000).ok().and_then(|i| NAMES.get(i)).copied().unwrap_or("")
}

const INTERACTIVE: [&str; 15] = [
    "ButtonControl", "EditControl", "CheckBoxControl", "ComboBoxControl", "HyperlinkControl", "ListItemControl", "MenuItemControl", "TabItemControl",
    "TreeItemControl", "RadioButtonControl", "SplitButtonControl", "SliderControl", "DocumentControl", "SpinnerControl", "DataItemControl",
];

fn clip(text: &str, most: usize) -> String {
    text.chars().take(most).collect()
}

pub fn kind(c: &IUIAutomationElement) -> &'static str {
    unsafe { c.CurrentControlType() }.map_or("", |id| kind_name(id.0))
}

pub fn name(c: &IUIAutomationElement) -> String {
    unsafe { c.CurrentName() }.map(|n| String::from_utf16_lossy(&n).trim().to_string()).unwrap_or_default()
}

pub fn class(c: &IUIAutomationElement) -> String {
    unsafe { c.CurrentClassName() }.map(|n| String::from_utf16_lossy(&n)).unwrap_or_default()
}

pub fn password(c: &IUIAutomationElement) -> bool {
    // when the answer cannot be had, treat the field as a password field
    unsafe { c.CurrentIsPassword() }.map_or(true, |b| b.as_bool())
}

fn place(c: &IUIAutomationElement) -> Option<(i64, i64, i64, i64)> {
    let r = unsafe { c.CurrentBoundingRectangle() }.ok()?;
    Some((r.left as i64, r.top as i64, r.right as i64, r.bottom as i64))
}

pub struct Snapshot {
    pub elements: Vec<Element>,
    pub controls: Vec<Control>,
    pub texts: Vec<String>,
}

impl Automation {
    pub fn new() -> Option<Automation> {
        join();
        unsafe {
            let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
            let walker = uia.ControlViewWalker().ok()?;
            Some(Automation { uia, walker })
        }
    }

    /// Interactive elements of the window, visible ones only.
    pub fn snapshot(&self, window: HWND, limit: usize, budget: Duration) -> Snapshot {
        join();
        let mut out = Snapshot { elements: Vec::new(), controls: Vec::new(), texts: Vec::new() };
        if let Ok(root) = unsafe { self.uia.ElementFromHandle(window) } {
            self.walk(&root, 0, Instant::now() + budget, limit, &mut out);
        }
        out
    }

    /// Children before siblings, as deep as 14 levels. False once the time or the room has run out.
    fn walk(&self, parent: &IUIAutomationElement, depth: usize, deadline: Instant, limit: usize, out: &mut Snapshot) -> bool {
        let mut child = unsafe { self.walker.GetFirstChildElement(parent) }.ok();
        while let Some(c) = child {
            if Instant::now() > deadline || out.elements.len() >= limit {
                return false;
            }
            self.visit(&c, out);
            if depth + 1 < 14 && !self.walk(&c, depth + 1, deadline, limit, out) {
                return false;
            }
            child = unsafe { self.walker.GetNextSiblingElement(&c) }.ok();
        }
        true
    }

    fn visit(&self, c: &IUIAutomationElement, out: &mut Snapshot) {
        let kind = kind(c);
        let offscreen = unsafe { c.CurrentIsOffscreen() }.map_or(true, |b| b.as_bool());
        if kind == "TextControl" {
            // what the window says: results, labels, messages
            if out.texts.len() < 60 && !offscreen {
                let said = name(c);
                let icon_glyphs = said.chars().all(|ch| ('\u{E000}'..='\u{F8FF}').contains(&ch));
                if !said.is_empty() && !icon_glyphs {
                    out.texts.push(clip(&said, 200));
                }
            }
            return;
        }
        if !INTERACTIVE.contains(&kind) || offscreen || !unsafe { c.CurrentIsEnabled() }.is_ok_and(|b| b.as_bool()) {
            return;
        }
        let Some(place) = place(c) else {
            return;
        };
        if place.2 - place.0 < 4 || place.3 - place.1 < 4 {
            return;
        }
        let secret = kind == "EditControl" && password(c);
        let name = name(c);
        if name.is_empty() && !["EditControl", "DocumentControl", "ComboBoxControl"].contains(&kind) {
            return;
        }
        out.elements.push(Element {
            id: out.elements.len() as u64 + 1,
            kind_name: kind.to_string(),
            name: clip(&name, 80),
            left: place.0,
            top: place.1,
            right: place.2,
            bottom: place.3,
            password: secret,
        });
        out.controls.push(Control(c.clone()));
    }

    pub fn at_point(&self, x: i64, y: i64) -> Option<IUIAutomationElement> {
        join();
        unsafe { self.uia.ElementFromPoint(POINT { x: x as i32, y: y as i32 }) }.ok()
    }

    /// The control that has the keyboard.
    pub fn focused(&self) -> Option<IUIAutomationElement> {
        join();
        unsafe { self.uia.GetFocusedElement() }.ok()
    }
}

/// Is the element where the model saw it? Checked right before acting.
pub fn still_there(e: &Element, control: &Control) -> bool {
    join();
    let c = &control.0;
    let Some(now) = place(c) else {
        return false;
    };
    if kind(c) != e.kind_name || (!e.name.is_empty() && clip(&name(c), 80) != e.name) {
        return false;
    }
    [(now.0, e.left), (now.1, e.top), (now.2, e.right), (now.3, e.bottom)].iter().all(|(now, was)| (now - was).abs() <= 8)
}

/// Put text into a field through its Value pattern. Never a password field.
pub fn set_value(control: &Control, text: &str) -> bool {
    join();
    let c = &control.0;
    if password(c) {
        return false;
    }
    unsafe {
        let Ok(pattern) = c.GetCurrentPattern(UIA_ValuePatternId).and_then(|p| p.cast::<IUIAutomationValuePattern>()) else {
            return false;
        };
        if pattern.CurrentIsReadOnly().map_or(true, |b| b.as_bool()) {
            return false;
        }
        pattern.SetValue(&BSTR::from(text)).is_ok()
    }
}
