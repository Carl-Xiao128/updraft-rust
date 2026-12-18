//! The accessibility view of the window in front (macOS Accessibility API).
//!
//! A model that can say `click #7` instead of guessing pixels is far more accurate. Password values
//! are never read: a secure field is recognised by its role and its value is not asked for.
//!
//! Roles are reported under the names the Windows layer uses ("ButtonControl", "EditControl", ...)
//! so the model, the safety gate and the tests see one vocabulary on every system.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use core_foundation::base::TCFType;
use core_foundation::boolean::CFBoolean;
use core_foundation::string::CFString;
use updraft_core::desktop::Element;

use crate::ffi::*;

const FACTS: [&str; 8] = ["AXRole", "AXSubrole", "AXTitle", "AXDescription", "AXPosition", "AXSize", "AXEnabled", "AXChildren"];
const SECURE: &str = "AXSecureTextField";

fn role_type(role: &str) -> &'static str {
    match role {
        "AXButton" | "AXDisclosureTriangle" | "AXDockItem" => "ButtonControl",
        "AXTextField" | "AXTextArea" | "AXSearchField" | "AXSecureTextField" => "EditControl",
        "AXComboBox" | "AXPopUpButton" => "ComboBoxControl",
        "AXMenuButton" => "SplitButtonControl",
        "AXCheckBox" => "CheckBoxControl",
        "AXRadioButton" => "RadioButtonControl",
        "AXLink" => "HyperlinkControl",
        "AXMenuItem" | "AXMenuBarItem" => "MenuItemControl",
        "AXSlider" => "SliderControl",
        "AXIncrementor" => "SpinnerControl",
        "AXRow" => "ListItemControl",
        "AXCell" => "DataItemControl",
        "AXTab" => "TabItemControl",
        "AXStaticText" => "TextControl",
        "AXWebArea" => "DocumentControl",
        _ => "",
    }
}

fn subrole_type(subrole: &str) -> &'static str {
    match subrole {
        "AXTabButton" => "TabItemControl",
        "AXSecureTextField" => "EditControl",
        "AXSwitch" | "AXToggle" => "CheckBoxControl",
        "AXOutlineRow" => "TreeItemControl",
        _ => "",
    }
}

/// What one call told about a control. An attribute the control does not have is simply absent.
#[derive(Default)]
pub struct Facts {
    role: String,
    subrole: String,
    title: String,
    description: String,
    place: Option<(i64, i64, i64, i64)>,
    enabled: Option<bool>,
    children: Vec<Cf>,
}

impl Facts {
    pub fn of(element: &Cf) -> Facts {
        let mut found = attributes(element, &FACTS).into_iter();
        let mut text = || found.next().flatten().and_then(|v| v.string()).unwrap_or_default();
        let (role, subrole, title, description) = (text(), text(), text(), text());
        let position = found.next().flatten().and_then(|v| v.point());
        let size = found.next().flatten().and_then(|v| v.size());
        let enabled = found.next().flatten().and_then(|v| v.flag());
        let children = found.next().flatten().map(|v| v.items(400)).unwrap_or_default();
        let place = match (position, size) {
            (Some((x, y)), Some((w, h))) => Some((x as i64, y as i64, (x + w) as i64, (y + h) as i64)),
            _ => None,
        };
        Facts { role, subrole, title, description, place, enabled, children }
    }

    pub fn kind(&self) -> &'static str {
        match subrole_type(&self.subrole) {
            "" => role_type(&self.role),
            kind => kind,
        }
    }

    pub fn secure(&self) -> bool {
        self.role == SECURE || self.subrole == SECURE
    }

    /// What the control is called: its title, else its description, else the text drawn inside it.
    pub fn name(&self) -> String {
        for said in [&self.title, &self.description] {
            if !said.trim().is_empty() {
                return said.trim().to_string();
            }
        }
        for child in self.children.iter().take(4) {
            if attribute(child, "AXRole").and_then(|r| r.string()).as_deref() == Some("AXStaticText") {
                let said = attribute(child, "AXValue").and_then(|v| v.string()).unwrap_or_default();
                if !said.trim().is_empty() {
                    return said.trim().to_string();
                }
            }
        }
        String::new()
    }

    pub fn role(&self) -> &str {
        &self.role
    }
}

fn clip(name: &str, most: usize) -> String {
    name.chars().take(most).collect()
}

fn overlap(a: (i64, i64, i64, i64), b: (i64, i64, i64, i64)) -> bool {
    a.0 < b.2 && a.2 > b.0 && a.1 < b.3 && a.3 > b.1
}

pub fn application(pid: i32) -> Option<Cf> {
    Cf::owned(unsafe { AXUIElementCreateApplication(pid) })
}

pub fn system_wide() -> Option<Cf> {
    Cf::owned(unsafe { AXUIElementCreateSystemWide() })
}

/// Electron and Chromium programs build their accessibility tree only when asked.
fn wake(app: &Cf) {
    unsafe { AXUIElementSetMessagingTimeout(app.ptr(), 1.0) };
    let yes = CFBoolean::true_value();
    set_attribute(app, "AXManualAccessibility", yes.as_CFTypeRef());
    // Chrome and other Chromium browsers keep the page's own controls (a site's search box, its
    // buttons) to themselves until this is set; the call reports an error there and works anyway.
    // The page's controls show up a second or two later.
    set_attribute(app, "AXEnhancedUserInterface", yes.as_CFTypeRef());
}

/// Where to look: the window that has the keyboard, then the program's menu bar.
fn roots(app: &Cf) -> Vec<Cf> {
    let window = attribute(app, "AXFocusedWindow")
        .or_else(|| attribute(app, "AXMainWindow"))
        .or_else(|| attribute(app, "AXWindows").and_then(|w| w.items(1).into_iter().next()));
    window.into_iter().chain(attribute(app, "AXMenuBar")).collect()
}

/// What a look at the window in front found.
#[derive(Default)]
pub struct Snapshot {
    pub elements: Vec<Element>,
    /// The system's handle for each element, in the same order.
    pub controls: Vec<Cf>,
    /// The plain text in the window: results, labels, messages.
    pub texts: Vec<String>,
}

/// Interactive elements of the window in front of process `pid`, visible ones only.
pub fn snapshot(pid: i32, woken: &mut HashSet<i32>, limit: usize, budget: Duration) -> Snapshot {
    let mut out = Snapshot::default();
    let deadline = Instant::now() + budget;
    let Some(app) = application(pid) else {
        return out;
    };
    if woken.insert(pid) {
        wake(&app);
    }
    for root in roots(&app) {
        let window = Facts::of(&root).place;
        let mut stack: Vec<(Cf, usize)> = vec![(root, 0)];
        while let Some((element, depth)) = stack.pop() {
            if Instant::now() > deadline || out.elements.len() >= limit {
                return out;
            }
            let facts = if depth > 0 {
                Facts::of(&element)
            } else {
                Facts { children: attribute(&element, "AXChildren").map(|c| c.items(400)).unwrap_or_default(), ..Facts::default() }
            };
            let kind = facts.kind();
            let seen = facts.place.is_some_and(|b| window.is_none_or(|w| overlap(b, w)));
            if depth > 0 && facts.place.is_some() && !seen && kind != "DocumentControl" {
                continue; // scrolled out of the window, and so is what it holds
            }
            if depth < 40 && facts.role != "AXMenuBarItem" {
                // a closed menu's items are not on screen
                stack.extend(facts.children.iter().rev().map(|c| (c.clone(), depth + 1)));
            }
            if kind == "TextControl" {
                if out.texts.len() < 60 && seen {
                    let said = attribute(&element, "AXValue").and_then(|v| v.string()).unwrap_or_default();
                    if !said.trim().is_empty() {
                        out.texts.push(clip(said.trim(), 200));
                    }
                }
                continue;
            }
            let Some(place) = facts.place.filter(|_| !kind.is_empty() && seen && facts.enabled != Some(false)) else {
                continue;
            };
            if place.2 - place.0 < 4 || place.3 - place.1 < 4 {
                continue;
            }
            let name = facts.name();
            if name.is_empty() && !["EditControl", "DocumentControl", "ComboBoxControl"].contains(&kind) {
                continue;
            }
            out.elements.push(Element {
                id: out.elements.len() as u64 + 1,
                kind_name: kind.to_string(),
                name: clip(&name, 80),
                left: place.0,
                top: place.1,
                right: place.2,
                bottom: place.3,
                password: facts.secure(),
            });
            out.controls.push(element);
        }
    }
    out
}

/// Is the element where the model saw it? Checked right before acting.
pub fn still_there(e: &Element, control: &Cf) -> bool {
    let facts = Facts::of(control);
    let Some(now) = facts.place else {
        return false;
    };
    if facts.kind() != e.kind_name || (!e.name.is_empty() && clip(&facts.name(), 80) != e.name) {
        return false;
    }
    [(now.0, e.left), (now.1, e.top), (now.2, e.right), (now.3, e.bottom)].iter().all(|(now, was)| (now - was).abs() <= 8)
}

/// (name, kind, is a password field) of whatever is under a screen point.
pub fn at_point(x: i64, y: i64) -> (String, String, bool) {
    let nothing = (String::new(), String::new(), false);
    let Some(system) = system_wide() else {
        return nothing;
    };
    let mut found: AXUIElementRef = std::ptr::null();
    let err = unsafe { AXUIElementCopyElementAtPosition(system.ptr(), x as f32, y as f32, &mut found) };
    match Cf::owned(found) {
        Some(element) if err == 0 => {
            let facts = Facts::of(&element);
            (facts.name(), facts.kind().to_string(), facts.secure())
        }
        _ => nothing,
    }
}

/// The control that has the keyboard.
/// The text a control holds; None for a secure field or a control with no text value.
pub fn value(control: &Cf) -> Option<String> {
    if Facts::of(control).secure() {
        return None;
    }
    attribute(control, "AXValue").and_then(|v| v.string())
}

pub fn focused() -> Option<Cf> {
    attribute(&system_wide()?, "AXFocusedUIElement")
}

/// The process that has the keyboard, when the Accessibility API says.
pub fn focused_pid() -> Option<i32> {
    let app = attribute(&system_wide()?, "AXFocusedApplication")?;
    let mut pid = 0;
    (unsafe { AXUIElementGetPid(app.ptr(), &mut pid) } == 0 && pid != 0).then_some(pid)
}

/// Put text into a field through its value attribute. Never a password field.
pub fn set_value(control: &Cf, text: &str) -> bool {
    if Facts::of(control).secure() {
        return false;
    }
    let name = CFString::new("AXValue");
    let mut settable = 0u8;
    if unsafe { AXUIElementIsAttributeSettable(control.ptr(), name.as_concrete_TypeRef(), &mut settable) } != 0 || settable == 0 {
        return false;
    }
    set_attribute(control, "AXValue", CFString::new(text).as_CFTypeRef())
}
