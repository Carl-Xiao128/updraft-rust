//! The desktop as the agent uses it: look, find, act, open. The agent only talks to this trait, so a
//! system layer and the pretend desktop (`fake`) are interchangeable, and tests touch nothing real.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use crate::frame::Frame;
use crate::safety::clean;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Element {
    pub id: u64,
    /// The system's name for the kind of control, such as `ButtonControl`.
    pub kind_name: String,
    pub name: String,
    pub left: i64,
    pub top: i64,
    pub right: i64,
    pub bottom: i64,
    pub password: bool,
}

impl Element {
    pub fn center(&self) -> (i64, i64) {
        ((self.left + self.right).div_euclid(2), (self.top + self.bottom).div_euclid(2))
    }

    pub fn kind(&self) -> &str {
        self.kind_name.strip_suffix("Control").unwrap_or(&self.kind_name)
    }
}

/// The element list as the model reads it, in the picture's pixels.
pub fn describe(elements: &[Element], frame: &Frame) -> String {
    let mut lines = Vec::new();
    for e in elements {
        let (cx, cy) = e.center();
        if !frame.contains_screen(cx, cy) {
            continue;
        }
        let (ix, iy) = frame.to_image(cx, cy);
        let label = if e.password { "(password field)".to_string() } else { format!("\"{}\"", clean(&e.name, 80)) };
        lines.push(format!("#{} {} {} at {},{}", e.id, e.kind(), label, ix, iy));
    }
    lines.join("\n")
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Foreground {
    pub process: String,
    pub title: String,
    pub class: String,
    /// The system's handle for the window, when it has one.
    pub window: Option<i64>,
}

/// (window in front, the whole screen shrunk to a small grid of 4-byte cells): to see when the screen
/// has changed and when it has stopped changing.
pub type Fingerprint = (Option<i64>, Vec<u8>);

/// The share of cells, 0 to 1, that differ between two screen samples.
pub fn sample_difference(a: &[u8], b: &[u8]) -> f64 {
    if a.len() != b.len() {
        return 1.0;
    }
    let cells = a.len() / 4;
    let differ = a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(x, y)| x != y).count();
    differ as f64 / cells.max(1) as f64
}

pub type Done = Result<(), String>;

pub trait Desktop: Send {
    // ---- look
    fn frame(&mut self, tier: &str) -> Result<Frame, String>;
    fn elements(&mut self) -> Vec<Element>;
    fn foreground(&mut self) -> Foreground;
    fn pointer(&mut self) -> (i64, i64);
    /// (name, kind, is a password field) of what is at a screen position.
    fn at_point(&mut self, x: i64, y: i64) -> (String, String, bool);
    fn focus_is_password(&mut self) -> bool;
    fn focus_name(&mut self) -> String {
        String::new()
    }
    /// (kind, name) of the control that has the keyboard, when the system can say.
    fn focus_info(&mut self) -> Option<(String, String)> {
        None
    }
    /// The text a control holds (a field, a document), or the one with the keyboard when no
    /// element is given. None: the system cannot say. Callers never ask for a password field.
    fn read(&mut self, _e: Option<&Element>, _limit: usize) -> Option<String> {
        None
    }
    fn still_there(&mut self, e: &Element) -> bool;
    fn modifiers_held(&mut self) -> bool;
    fn fingerprint(&mut self) -> Option<Fingerprint> {
        None
    }
    fn bring_front(&mut self, _window: i64) {}

    // ---- act
    fn click(&mut self, x: i64, y: i64, button: &str, double: bool) -> Done;
    fn move_to(&mut self, x: i64, y: i64) -> Done;
    fn drag(&mut self, x1: i64, y1: i64, x2: i64, y2: i64) -> Done;
    fn scroll(&mut self, direction: &str, amount: i64) -> Done;
    fn press(&mut self, keys: &[String]) -> Done;
    /// Types the text, asking `should_stop` between characters; returns how many characters went out.
    fn type_text(&mut self, text: &str, should_stop: &mut dyn FnMut() -> bool) -> Result<usize, String>;
    /// Puts text straight into a field, where the system can. False: it cannot, type instead.
    fn set_value(&mut self, e: &Element, text: &str) -> bool;
    /// The key combinations that select everything in a text field.
    fn select_all(&self) -> Vec<Vec<String>> {
        vec![vec!["ctrl".into(), "home".into()], vec!["ctrl".into(), "shift".into(), "end".into()]]
    }

    // ---- open
    /// (label, command) for a thing to open, or None when nothing matches.
    fn resolve_open(&mut self, target: &str, exact: bool) -> Option<(String, Vec<String>)>;
    fn open(&mut self, command: &[String]) -> Done;
}

/// (label, command) for a thing to open, or None when nothing matches: a web address, one of the
/// home folders, or an installed app. Apps match by whole name, or by the start of the name unless
/// `exact`. `apps` is (name, what to start) for every installed app. A port of `Desktop.resolve_open`
/// for systems without drive letters.
pub fn resolve_open(target: &str, exact: bool, apps: &[(String, String)], home: &std::path::Path) -> Option<(String, Vec<String>)> {
    let t = crate::strip(target).trim_matches('"');
    let low = t.to_lowercase();
    if low.starts_with("http://") || low.starts_with("https://") {
        return Some((t.to_string(), vec!["url".into(), t.to_string()]));
    }
    for folder in ["Downloads", "Documents", "Desktop", "Pictures", "Music", "Videos"] {
        if low == folder.to_lowercase() {
            return Some((folder.to_string(), vec!["path".into(), home.join(folder).to_string_lossy().into_owned()]));
        }
    }
    apps.iter()
        .filter_map(|(name, what)| {
            let n = name.to_lowercase();
            let rank = if n == low {
                0
            } else if !exact && low.chars().count() >= 3 && n.starts_with(&low) {
                1
            } else {
                return None;
            };
            (!crate::safety::never_open(name) && !n.contains("uninstall")).then_some((rank, name.chars().count(), name, what))
        })
        .min()
        .map(|(_, _, name, what)| (name.clone(), vec!["app".into(), what.clone()]))
}

// ---------------------------------------------------------------- the pretend desktop

/// What the pretend desktop is and what it was asked to do. Tests and the command line keep a handle
/// (`FakeDesktop::state`) to set it up and to read `calls` afterwards.
pub struct Fake {
    pub calls: Vec<String>,
    pub elements: Vec<Element>,
    pub process: String,
    pub title: String,
    pub class: String,
    pub window: Option<i64>,
    pub pointer: (i64, i64),
    pub focus_password: bool,
    pub focus_name: String,
    pub focus: Option<(String, String)>,
    pub under: (String, String, bool),
    pub modifiers: bool,
    /// Element ids that changed since the list was read.
    pub moved: HashSet<u64>,
    pub value_ok: bool,
    /// After this many calls the person grabs the mouse.
    pub user_moves_after: Option<usize>,
}

impl Default for Fake {
    fn default() -> Self {
        Fake {
            calls: Vec::new(),
            elements: Vec::new(),
            process: "notepad.exe".into(),
            title: "Untitled - Notepad".into(),
            class: String::new(),
            window: None,
            pointer: (100, 100),
            focus_password: false,
            focus_name: String::new(),
            focus: None,
            under: (String::new(), String::new(), false),
            modifiers: false,
            moved: HashSet::new(),
            value_ok: true,
            user_moves_after: None,
        }
    }
}

type Hook = Box<dyn FnMut(&mut Fake) + Send>;

/// A desktop that records what it was asked to do and touches nothing.
pub struct FakeDesktop {
    pub state: Arc<Mutex<Fake>>,
    /// Called after every click, with the state: a test's way to have something happen mid-run.
    pub after_click: Option<Hook>,
    /// Called before every question about the keyboard focus.
    pub before_focus: Option<Hook>,
}

impl FakeDesktop {
    pub fn new(elements: Vec<Element>) -> FakeDesktop {
        let fake = Fake { elements, ..Fake::default() };
        FakeDesktop { state: Arc::new(Mutex::new(fake)), after_click: None, before_focus: None }
    }

    pub fn with(self, set: impl FnOnce(&mut Fake)) -> FakeDesktop {
        set(&mut self.state.lock().unwrap());
        self
    }

    fn pointer_to(s: &mut Fake, x: i64, y: i64) {
        s.pointer = (x, y);
        if s.user_moves_after.is_some_and(|n| s.calls.len() >= n) {
            s.pointer = (x + 500, y + 300);
        }
    }
}

/// An element for tests: `el(1, "Button", "Go")` at a default place.
pub fn el(id: u64, kind: &str, name: &str) -> Element {
    Element { id, kind_name: format!("{kind}Control"), name: name.into(), left: 100, top: 100, right: 200, bottom: 140, password: false }
}

impl Desktop for FakeDesktop {
    fn frame(&mut self, _tier: &str) -> Result<Frame, String> {
        Ok(Frame::fake(1920, 1080, "standard"))
    }
    fn elements(&mut self) -> Vec<Element> {
        self.state.lock().unwrap().elements.clone()
    }
    fn foreground(&mut self) -> Foreground {
        let s = self.state.lock().unwrap();
        Foreground { process: s.process.clone(), title: s.title.clone(), class: s.class.clone(), window: s.window }
    }
    fn pointer(&mut self) -> (i64, i64) {
        self.state.lock().unwrap().pointer
    }
    fn at_point(&mut self, _x: i64, _y: i64) -> (String, String, bool) {
        self.state.lock().unwrap().under.clone()
    }
    fn focus_is_password(&mut self) -> bool {
        self.state.lock().unwrap().focus_password
    }
    fn focus_name(&mut self) -> String {
        self.state.lock().unwrap().focus_name.clone()
    }
    fn focus_info(&mut self) -> Option<(String, String)> {
        let mut s = self.state.lock().unwrap();
        if let Some(hook) = self.before_focus.as_mut() {
            hook(&mut s);
        }
        s.focus.clone()
    }
    fn still_there(&mut self, e: &Element) -> bool {
        !self.state.lock().unwrap().moved.contains(&e.id)
    }
    fn modifiers_held(&mut self) -> bool {
        self.state.lock().unwrap().modifiers
    }

    fn click(&mut self, x: i64, y: i64, button: &str, double: bool) -> Done {
        let mut s = self.state.lock().unwrap();
        s.calls.push(format!("click {x} {y} {button} {double}"));
        Self::pointer_to(&mut s, x, y);
        if let Some(hook) = self.after_click.as_mut() {
            hook(&mut s);
        }
        Ok(())
    }
    fn move_to(&mut self, x: i64, y: i64) -> Done {
        let mut s = self.state.lock().unwrap();
        s.calls.push(format!("move {x} {y}"));
        Self::pointer_to(&mut s, x, y);
        Ok(())
    }
    fn drag(&mut self, x1: i64, y1: i64, x2: i64, y2: i64) -> Done {
        let mut s = self.state.lock().unwrap();
        s.calls.push(format!("drag {x1} {y1} {x2} {y2}"));
        Self::pointer_to(&mut s, x2, y2);
        Ok(())
    }
    fn scroll(&mut self, direction: &str, amount: i64) -> Done {
        self.state.lock().unwrap().calls.push(format!("scroll {direction} {amount}"));
        Ok(())
    }
    fn press(&mut self, keys: &[String]) -> Done {
        self.state.lock().unwrap().calls.push(format!("press {}", keys.join("+")));
        Ok(())
    }
    fn type_text(&mut self, text: &str, _should_stop: &mut dyn FnMut() -> bool) -> Result<usize, String> {
        self.state.lock().unwrap().calls.push(format!("type {text}"));
        Ok(text.chars().count())
    }
    fn set_value(&mut self, e: &Element, text: &str) -> bool {
        let mut s = self.state.lock().unwrap();
        if s.value_ok {
            s.calls.push(format!("set_value {} {text}", e.id));
        }
        s.value_ok
    }
    fn resolve_open(&mut self, target: &str, _exact: bool) -> Option<(String, Vec<String>)> {
        (target.to_lowercase() != "nonesuch").then(|| (target.to_string(), vec!["app".to_string(), target.to_string()]))
    }
    fn open(&mut self, command: &[String]) -> Done {
        self.state.lock().unwrap().calls.push(format!("open {}", command.join(" ")));
        Ok(())
    }
}
