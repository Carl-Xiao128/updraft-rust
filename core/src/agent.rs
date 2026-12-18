//! The loop: look at the screen, ask the model for command lines, pass each through the safety
//! gate, run it, look again. A port of `updraft/agent.py`.

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::config::Settings;
use crate::desktop::{describe, sample_difference, Desktop, Element, Fingerprint};
use crate::frame::Frame;
use crate::grammar::{parse_line, Action, LineSplitter};
use crate::instant::Matcher;
use crate::providers::{system_prompt, Provider};
use crate::safety::{self, Context, Outcome};
use crate::{py_repr, strip};

/// The pointer further than this from where Updraft left it means the person took the mouse.
const TAKEOVER_PX: i64 = 60;

static STARTED: LazyLock<Instant> = LazyLock::new(Instant::now);

/// What the agent shows while it works. Every method does nothing unless an interface overrides it.
pub trait Ui: Send {
    fn status(&mut self, _state: &str, _text: &str) {}
    fn target(&mut self, _x: i64, _y: i64, _label: &str) {}
    fn say(&mut self, _text: &str) {}
    fn ink(&mut self, _kind: &str, _coords: &[i64], _label: &str) {}
    fn clear(&mut self) {}
}

pub struct NullUi;
impl Ui for NullUi {}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct RunResult {
    pub ok: bool,
    pub summary: String,
    pub steps: Vec<String>,
    pub said: Vec<String>,
    /// "", "user", "takeover", "denied", "error" or "limit".
    pub stopped: String,
}

/// The run ends here: who or what ended it, and the sentence for the person.
#[derive(Debug)]
struct Stop {
    why: &'static str,
    message: String,
}

fn stop(why: &'static str, message: impl Into<String>) -> Stop {
    Stop { why, message: message.into() }
}

/// Why one command line did not finish: the run must end, or just this line failed.
enum Fail {
    Stop(Stop),
    Error(String),
}

impl From<Stop> for Fail {
    fn from(s: Stop) -> Self {
        Fail::Stop(s)
    }
}

impl From<String> for Fail {
    fn from(e: String) -> Self {
        Fail::Error(e)
    }
}

/// What became of one command line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Line {
    Acted,
    Shown,
    Done,
    Refused,
    Error,
    Skip,
}

/// When the person last pressed a key themself; the keyboard watch keeps it current.
pub type Watch = Arc<Mutex<Option<Instant>>>;

type Ask = Box<dyn FnMut(&str) -> bool + Send>;

pub struct Agent {
    pub cfg: Settings,
    pub desktop: Box<dyn Desktop>,
    pub provider: Option<Box<dyn Provider>>,
    pub ui: Box<dyn Ui>,
    /// (question) -> yes or no. None: every question is answered no.
    pub confirm: Option<Ask>,
    /// (service) -> may it receive the screen?
    pub consent: Option<Ask>,
    pub watch: Option<Watch>,
    /// Timing records go here. Never the request text, the screen or typed text.
    pub log_dir: Option<PathBuf>,
    /// Earlier (request, outcome) pairs of this session.
    pub history: Vec<(String, String)>,
    /// (kind, text) for a live transcript: you | step | say | result.
    pub on_event: Option<Box<dyn FnMut(&str, &str) + Send>>,
    /// Called when the agent changed a setting (the person agreed to a service), so it can be saved.
    pub on_settings_changed: Option<Box<dyn FnMut(&Settings) + Send>>,
    /// False: do not wait for the screen to settle. For tests and comparisons only.
    pub waits: bool,
    /// The instructions sent to the model.
    pub system: String,
    pub busy: bool,
    stop: Arc<AtomicBool>,
    instant: Matcher,
    expect_pointer: Option<(i64, i64)>,
    acting_since: Option<Instant>,
    steps: Vec<String>,
    said: Vec<String>,
    summary: String,
    problems: usize,
    t0: Instant,
    request: String,
    view: Option<(Frame, Vec<Element>)>,
    seen: Option<Fingerprint>,
}

impl Agent {
    pub fn new(cfg: Settings, desktop: Box<dyn Desktop>, provider: Option<Box<dyn Provider>>) -> Agent {
        Agent {
            cfg,
            desktop,
            provider,
            ui: Box::new(NullUi),
            confirm: None,
            consent: None,
            watch: None,
            log_dir: None,
            history: Vec::new(),
            on_event: None,
            on_settings_changed: None,
            waits: true,
            system: system_prompt(cfg!(target_os = "macos")),
            busy: false,
            stop: Arc::new(AtomicBool::new(false)),
            instant: Matcher::default(),
            expect_pointer: None,
            acting_since: None,
            steps: Vec::new(),
            said: Vec::new(),
            summary: String::new(),
            problems: 0,
            t0: Instant::now(),
            request: String::new(),
            view: None,
            seen: None,
        }
    }

    // ---------------------------------------------------------------- public

    /// Set this from any thread to stop the run at its next step.
    pub fn stopper(&self) -> Arc<AtomicBool> {
        self.stop.clone()
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    fn mode(&self) -> String {
        match self.cfg.text("mode") {
            "" => "dry-run".to_string(),
            mode => mode.to_string(),
        }
    }

    fn reset(&mut self) {
        self.stop.store(false, Ordering::SeqCst);
        self.busy = true;
        self.expect_pointer = None;
        self.acting_since = None;
        self.steps.clear();
        self.said.clear();
        self.summary.clear();
        self.problems = 0;
        self.t0 = Instant::now();
    }

    pub fn run(&mut self, request: &str) -> RunResult {
        self.reset();
        let request = strip(request).to_string();
        self.emit("you", &format!("[{}] {}", self.mode(), request));
        let res = match self.run_request(&request) {
            Ok(res) => res,
            Err(Fail::Stop(s)) => self.ended(s.message, s.why),
            // never let a task take the app down
            Err(Fail::Error(e)) => self.ended(safety::scrub(&e), "error"),
        };
        self.busy = false;
        let state = match (res.ok, res.stopped.as_str()) {
            (true, _) => "done",
            (false, "user" | "takeover") => "paused",
            _ => "error",
        };
        self.ui.status(state, &res.summary);
        let how = if res.ok { "ok".to_string() } else { format!("stopped ({})", if res.stopped.is_empty() { "problem" } else { &res.stopped }) };
        self.emit("result", &format!("{how}: {}", res.summary));
        let seconds = (self.t0.elapsed().as_secs_f64() * 1000.0).round() / 1000.0;
        self.log(json!({"event": "result", "ok": res.ok, "stopped": res.stopped, "steps": res.steps.len(), "seconds": seconds}));
        res
    }

    fn ended(&self, summary: String, stopped: &str) -> RunResult {
        RunResult { ok: false, summary, steps: self.steps.clone(), said: self.said.clone(), stopped: stopped.to_string() }
    }

    fn finished(&self, summary: String) -> RunResult {
        RunResult { ok: true, summary, steps: self.steps.clone(), said: self.said.clone(), stopped: String::new() }
    }

    // ---------------------------------------------------------------- live mode

    /// Look at the screen and remember what was seen: `lines` acts on exactly this picture and
    /// element list, so a number or position the model was given means the same thing here.
    pub fn view(&mut self, tier: &str) -> Result<(Frame, Vec<Element>), String> {
        let frame = self.desktop.frame(tier)?;
        let elements = self.desktop.elements();
        self.view = Some((frame.clone(), elements.clone()));
        self.seen = self.desktop.fingerprint();
        Ok((frame, elements))
    }

    /// Is there a look that `lines` can act on? Acting uses one up.
    pub fn has_view(&self) -> bool {
        self.view.is_some()
    }

    /// Run command lines for a live session, each through the safety gate, against the last `view`.
    /// `request` is what the person said, in their words: the gate uses it to tell what they named.
    /// Returns (what happened to each line, why it stopped or "").
    pub fn lines(&mut self, lines: &[&str], request: &str) -> (Vec<String>, String) {
        self.reset();
        self.request = strip(request).to_string();
        let mode = self.mode();
        let stopped = match self.run_lines(lines, &mode) {
            Ok(()) => String::new(),
            Err(Fail::Stop(s)) => format!("{}: {}", s.why, s.message),
            // never let a line take the session down
            Err(Fail::Error(e)) => format!("error: {}", safety::scrub(&e)),
        };
        self.busy = false;
        self.view = None; // the screen has moved on: the next lines need a fresh look
        (self.steps.clone(), stopped)
    }

    fn run_lines(&mut self, lines: &[&str], mode: &str) -> Result<(), Fail> {
        let (frame, elements) = match self.view.clone() {
            Some(seen) => seen,
            None => self.view("standard")?,
        };
        let mut acted = false;
        for line in lines {
            let outcome = self.do_line(line, &frame, &elements, mode)?;
            acted = acted || outcome == Line::Acted;
            if matches!(outcome, Line::Refused | Line::Error | Line::Done) {
                break;
            }
        }
        if acted && mode != "dry-run" {
            self.settle_seen(0.6, 0.12, false)?;
        }
        Ok(())
    }

    // ---------------------------------------------------------------- loop

    fn run_request(&mut self, request: &str) -> Result<RunResult, Fail> {
        if request.is_empty() {
            return Ok(RunResult { ok: false, summary: "Nothing was asked.".into(), stopped: "error".into(), ..RunResult::default() });
        }
        let mode = self.mode();
        let provider_name = self.provider.as_ref().map(|p| p.name()).unwrap_or_default();
        self.log(json!({"event": "request", "mode": mode, "provider": provider_name, "chars": request.chars().count()}));

        self.request = request.to_string();
        let mut lines = self.instant.matches(request, STARTED.elapsed().as_secs_f64() + 1.0);
        if let Some(found) = &lines {
            let unknown_target = found.iter().any(|l| {
                l.starts_with("open ")
                    && match parse_line(l) {
                        Ok(Some(a)) => self.desktop.resolve_open(&a.text, true).is_none(),
                        _ => true,
                    }
            });
            if unknown_target {
                lines = None; // not exactly an app, folder or address: let the model work it out
            }
        }
        if let Some(lines) = lines {
            self.ui.status("working", request);
            let frame = self.desktop.frame("standard")?; // local only: nothing is sent
            let pointer = self.desktop.pointer();
            let (px, py) = frame.to_image(pointer.0, pointer.1);
            for line in lines {
                self.do_line(&line.replace("@pointer", &format!("{px} {py}")), &frame, &[], &mode)?;
            }
            if self.problems > 0 {
                return Ok(self.ended(self.steps.join("; "), "denied"));
            }
            let tail = if mode == "dry-run" { " (dry run: nothing was pressed)" } else { "" };
            return Ok(self.finished(format!("{}{tail}", self.steps.join("; "))));
        }

        let Some(provider) = self.provider.as_ref() else {
            return Err(Fail::Error("no model is set up for this request".into()));
        };
        let tier = provider.tier().to_string();
        if let Some(who) = provider.recipient().filter(|who| !self.cfg.list("consent").contains(who)) {
            self.ui.status("paused", &format!("Waiting for your OK to share the screen with {who}"));
            let before = self.desktop.foreground().window;
            if !self.consent.as_mut().is_some_and(|ask| ask(&who)) {
                return Err(stop("denied", format!("Not started: you have not agreed to share your screen with {who}.")).into());
            }
            self.return_front(before);
            let mut agreed = self.cfg.list("consent");
            agreed.push(who);
            self.cfg.set("consent", json!(agreed));
            if let Some(changed) = self.on_settings_changed.as_mut() {
                changed(&self.cfg);
            }
        }

        let max_steps = match self.cfg.number("max_steps") {
            0 => 25,
            n => n,
        };
        let mut empty_turns = 0;
        let mut refusals = 0;
        for step in 0..max_steps {
            self.check_stop()?;
            self.ui.status("thinking", request);
            let t_look = Instant::now();
            let frame = self.desktop.frame(&tier)?;
            let elements = self.desktop.elements();
            self.seen = self.desktop.fingerprint();
            let prompt = self.prompt(request, &mode, &frame, &elements);
            let t_ask = Instant::now();

            let (mut acted, mut finished, mut any_line) = (false, false, false);
            let (said_before, problems_before) = (self.said.len(), self.problems);
            let mut first_line_at = None;
            let mut splitter = LineSplitter::new();
            let image = frame.jpeg_b64();
            let system = self.system.clone();
            let stream = self
                .provider
                .as_mut()
                .expect("checked above")
                .stream(&system, &prompt, image.as_deref())
                .map_err(|e| Fail::Error(e.0))?;
            let mut cut_short = false;
            'reply: for chunk in stream {
                let chunk = chunk.map_err(|e| Fail::Error(e.0))?;
                self.check_stop()?;
                for line in splitter.feed(&chunk) {
                    first_line_at.get_or_insert_with(Instant::now);
                    let outcome = self.do_line(&line, &frame, &elements, &mode)?;
                    any_line = any_line || outcome != Line::Skip;
                    match outcome {
                        Line::Done => finished = true,
                        Line::Acted => {
                            if !acted && mode != "dry-run" {
                                self.warm_next(); // another round is likely: start its program now
                            }
                            acted = true;
                        }
                        Line::Refused => refusals += 1,
                        _ => {}
                    }
                    if matches!(outcome, Line::Done | Line::Refused | Line::Error) {
                        cut_short = true;
                        break 'reply; // dropping the stream ends the request
                    }
                }
            }
            if !cut_short {
                for line in splitter.flush() {
                    let outcome = self.do_line(&line, &frame, &elements, &mode)?;
                    any_line = any_line || outcome != Line::Skip;
                    finished = finished || outcome == Line::Done;
                    acted = acted || outcome == Line::Acted;
                    refusals += usize::from(outcome == Line::Refused);
                }
            }
            self.log(json!({"event": "turn", "step": step, "elements": elements.len(),
                            "look_ms": (t_ask - t_look).as_millis() as u64,
                            "first_line_ms": (first_line_at.unwrap_or_else(Instant::now) - t_ask).as_millis() as u64,
                            "turn_ms": t_look.elapsed().as_millis() as u64}));

            if finished {
                let summary = if self.summary.is_empty() { "Done.".to_string() } else { self.summary.clone() };
                return Ok(self.finished(summary));
            }
            if acted && mode != "dry-run" {
                self.warm_next();
            }
            if refusals >= 3 {
                return Err(stop("denied", "Stopped: the safety gate refused three steps.").into());
            }
            if mode == "dry-run" {
                return Ok(self.finished(format!(
                    "Dry run: planned {} step(s), pressed nothing. Switch to Drive to let it act.",
                    self.steps.len()
                )));
            }
            if !acted && self.said.len() > said_before && self.problems == problems_before {
                return Ok(self.finished(self.said.last().cloned().unwrap_or_default())); // it answered
            }
            empty_turns = if any_line { 0 } else { empty_turns + 1 };
            if empty_turns >= 2 {
                return match self.said.last() {
                    Some(last) => Ok(self.finished(last.clone())),
                    None => Err(stop("error", "The model gave no usable steps.").into()),
                };
            }
            if acted {
                self.settle_seen(0.6, 0.12, false)?;
            } else {
                self.settle(0.2)?;
            }
        }
        Err(stop("limit", format!("Stopped after {max_steps} rounds without finishing.")).into())
    }

    fn prompt(&mut self, request: &str, mode: &str, frame: &Frame, elements: &[Element]) -> String {
        let fg = self.desktop.foreground();
        let pointer = self.desktop.pointer();
        let (px, py) = frame.to_image(pointer.0, pointer.1);
        let (w, h) = frame.size();
        let recent = &self.steps[self.steps.len().saturating_sub(40)..];
        let log = if recent.is_empty() { "(nothing yet)".to_string() } else { recent.join("\n") };
        let listing = match describe(elements, frame) {
            list if list.is_empty() => "(none found; use coordinates)".to_string(),
            list => list,
        };
        let earlier: String = self.history[self.history.len().saturating_sub(8)..]
            .iter()
            .map(|(q, a)| format!("- asked: \"{}\" -> {}\n", safety::clean(q, 200), safety::clean(a, 300)))
            .collect();
        let earlier = if earlier.is_empty() { earlier } else { format!("EARLIER IN THIS SESSION (oldest first):\n{earlier}") };
        format!(
            "REQUEST: {request}\nMODE: {mode}\n{earlier}SCREENSHOT: {w}x{h} pixels\nWINDOW IN FRONT: {} ({})\nPOINTER: {px},{py}\nELEMENTS:\n{listing}\nLOG:\n{log}\n",
            safety::clean(&fg.title, 120),
            fg.process
        )
    }

    // ---------------------------------------------------------------- one line

    /// Run one command line.
    fn do_line(&mut self, line: &str, frame: &Frame, elements: &[Element], mode: &str) -> Result<Line, Stop> {
        let a = match parse_line(line) {
            Err(e) => {
                self.problems += 1;
                self.steps.push(format!("{} -> not understood: {e}", strip(line)));
                let step = self.steps.last().cloned().unwrap_or_default();
                self.emit("step", &step);
                return Ok(Line::Error);
            }
            Ok(None) => return Ok(Line::Skip),
            Ok(Some(a)) => a,
        };
        self.check_stop()?;
        let t = Instant::now();
        let (outcome, note) = match self.execute(&a, frame, elements, mode) {
            Ok(done) => done,
            Err(Fail::Stop(s)) => return Err(s),
            Err(Fail::Error(e)) => (Line::Error, safety::scrub(&format!("failed: {e}"))),
        };
        self.problems += usize::from(matches!(outcome, Line::Refused | Line::Error));
        self.steps.push(format!("{} -> {note}", a.raw));
        if a.verb != "say" {
            let step = self.steps.last().cloned().unwrap_or_default();
            self.emit("step", &step);
        }
        let outcome_name = format!("{outcome:?}").to_lowercase();
        self.log(json!({"event": "line", "verb": a.verb, "outcome": outcome_name, "ms": t.elapsed().as_millis() as u64}));
        Ok(outcome)
    }

    fn execute(&mut self, a: &Action, frame: &Frame, elements: &[Element], mode: &str) -> Result<(Line, String), Fail> {
        let mut element = None;
        if let Some(id) = a.element {
            element = elements.iter().rev().find(|e| e.id == id);
            if element.is_none() {
                return Ok((Line::Error, format!("there is no element #{id}")));
            }
        }
        let to_screen = |x: i64, y: i64| frame.to_screen(x as f64, y as f64);
        let (ax, ay) = (a.x.unwrap_or(0), a.y.unwrap_or(0));
        let (ax2, ay2) = (a.x2.unwrap_or(0), a.y2.unwrap_or(0));

        // where on the real screen this lands
        let at = match element {
            Some(e) => Some(e.center()),
            None if a.x.is_some() && a.verb != "box" => Some(to_screen(ax, ay)),
            None => None,
        };
        let (sx, sy) = at.unwrap_or((0, 0));

        // ---- things that never touch the desktop
        match a.verb.as_str() {
            "say" => {
                self.said.push(a.text.clone());
                self.emit("say", &a.text);
                if !(self.on_event.is_some() && self.cfg.flag("side_panel")) {
                    self.ui.say(&a.text); // the side panel shows it otherwise: once is enough
                }
                return Ok((Line::Shown, "said".into()));
            }
            "done" => {
                self.summary = match (a.text.is_empty(), self.said.last()) {
                    (false, _) => a.text.clone(),
                    (true, Some(last)) => last.clone(),
                    (true, None) => "Done.".into(),
                };
                return Ok((Line::Done, "finished".into()));
            }
            "wait" => {
                self.settle(a.ms as f64 / 1000.0)?;
                return Ok((Line::Shown, "waited".into()));
            }
            "clear" => {
                self.ui.clear();
                return Ok((Line::Shown, "cleared".into()));
            }
            "point" => {
                self.ui.target(sx, sy, &a.text);
                self.ui.ink("point", &[sx, sy], &a.text);
                return Ok((Line::Shown, "pointed".into()));
            }
            "box" => {
                let (x1, y1) = to_screen(ax, ay);
                let (x2, y2) = to_screen(ax + ax2, ay + ay2);
                self.ui.ink("box", &[x1, y1, x2, y2], &a.text);
                return Ok((Line::Shown, "drawn".into()));
            }
            "arrow" => {
                let (x1, y1) = to_screen(ax, ay);
                let (x2, y2) = to_screen(ax2, ay2);
                self.ui.ink("arrow", &[x1, y1, x2, y2], "");
                return Ok((Line::Shown, "drawn".into()));
            }
            "ask" => {
                if mode == "dry-run" {
                    return Ok((Line::Shown, "would ask you first".into()));
                }
                if self.ask(&a.text)? {
                    return Ok((Line::Shown, "the person said yes".into()));
                }
                return Err(stop("denied", format!("Stopped: you declined “{}”.", a.text)).into());
            }
            _ => {}
        }

        // ---- everything below acts, so it goes through the gate
        let ctx = self.context(a, element, at, mode);
        let verdict = safety::check(a, &ctx);
        if verdict.outcome == Outcome::Deny {
            self.ui.status("error", &verdict.reason);
            return Ok((Line::Refused, format!("REFUSED: {}", verdict.reason)));
        }

        let label = match element {
            Some(e) if !e.name.is_empty() => e.name.as_str(),
            _ => a.verb.as_str(),
        };
        if at.is_some() {
            self.ui.target(sx, sy, label);
        }
        self.ui.status("working", &a.raw);

        if mode == "dry-run" {
            let extra = if verdict.outcome == Outcome::Confirm { " (would ask you first)" } else { "" };
            return Ok((Line::Acted, format!("dry run, nothing pressed{extra}")));
        }

        if verdict.outcome == Outcome::Confirm {
            let question = self.l(
                &format!("Updraft 想要执行：{}\n\n允许吗？", verdict.reason),
                &format!("Updraft wants to {}. Allow?", verdict.reason),
            );
            if !self.ask(&question)? {
                return Err(stop("denied", format!("Stopped: you declined to {}.", verdict.reason)).into());
            }
        }

        let mut opening = None;
        if a.verb == "open" {
            opening = self.desktop.resolve_open(&a.text, false);
            if opening.is_none() {
                return Ok((Line::Error, format!("nothing called {} was found to open", py_repr(&a.text))));
            }
        }
        if let Some(e) = element {
            if !self.desktop.still_there(e) {
                return Ok((Line::Error, format!("element #{} moved or changed; look again", e.id)));
            }
        }
        self.takeover_check()?;
        self.wait_modifiers()?;

        match a.verb.as_str() {
            "click" => {
                self.desktop.click(sx, sy, &a.button, a.double)?;
                self.expect_pointer = Some((sx, sy));
            }
            "move" => {
                self.desktop.move_to(sx, sy)?;
                self.expect_pointer = Some((sx, sy));
            }
            "drag" => {
                let (ex, ey) = to_screen(ax2, ay2);
                self.desktop.drag(sx, sy, ex, ey)?;
                self.expect_pointer = Some((ex, ey));
            }
            "scroll" => {
                if at.is_some() {
                    self.desktop.move_to(sx, sy)?;
                    self.expect_pointer = Some((sx, sy));
                }
                self.desktop.scroll(&a.direction, a.amount)?;
            }
            "key" => self.desktop.press(&a.keys)?,
            "type" => {
                // the typing can be cut short from another thread or by the person's own keys
                let (halt, watch, since) = (self.stop.clone(), self.watch.clone(), self.acting_since);
                let mut interrupted = move || halt.load(Ordering::SeqCst) || typed_since(&watch, since);
                match element {
                    Some(e) => {
                        if !self.desktop.set_value(e, &a.text) {
                            self.desktop.click(sx, sy, "left", false)?;
                            self.expect_pointer = Some((sx, sy));
                            std::thread::sleep(Duration::from_millis(150));
                            if self.desktop.focus_is_password() {
                                return Ok((Line::Refused, "REFUSED: that is a password field".into()));
                            }
                            for combo in self.desktop.select_all() {
                                self.desktop.press(&combo)?;
                            }
                            self.desktop.type_text(&a.text, &mut interrupted)?;
                        }
                    }
                    None => {
                        let typed = self.desktop.type_text(&a.text, &mut interrupted)?;
                        if typed < a.text.chars().count() {
                            self.check_stop()?;
                            let message = self.l("你接手了键盘，Updraft 已停止输入。", "You took over, so Updraft stopped typing.");
                            return Err(stop("takeover", message).into());
                        }
                    }
                }
            }
            "open" => {
                let (label, command) = opening.expect("resolved above");
                self.desktop.open(&command)?;
                self.acting_since.get_or_insert_with(Instant::now);
                self.settle_seen(2.0, 0.3, true)?;
                return Ok((Line::Acted, format!("opened {label}")));
            }
            _ => {}
        }
        self.acting_since.get_or_insert_with(Instant::now);
        Ok((Line::Acted, "ok".into()))
    }

    // ---------------------------------------------------------------- helpers

    fn context(&mut self, a: &Action, element: Option<&Element>, at: Option<(i64, i64)>, mode: &str) -> Context {
        let fg = self.desktop.foreground();
        // what the person named: this request and their earlier ones in the session
        let mut named = vec![self.request.as_str()];
        named.extend(self.history[self.history.len().saturating_sub(8)..].iter().map(|(q, _)| q.as_str()));
        let confirm = match self.cfg.text("confirm") {
            "" => "always",
            level => level,
        };
        let mut ctx = Context {
            mode: mode.to_string(),
            request: named.join(" "),
            process: fg.process,
            window_title: fg.title,
            window_class: fg.class,
            confirm_risky: self.cfg.flag("confirm_risky"),
            confirm: confirm.to_string(),
            ..Context::default()
        };
        let verb = a.verb.as_str();
        if let Some(e) = element {
            (ctx.target_name, ctx.target_type, ctx.target_password) = (e.name.clone(), e.kind_name.clone(), e.password);
        } else if let (Some((sx, sy)), "click" | "drag") = (at, verb) {
            (ctx.target_name, ctx.target_type, ctx.target_password) = self.desktop.at_point(sx, sy);
        }
        if matches!(verb, "type" | "key" | "click" | "drag") {
            ctx.focus_name = self.desktop.focus_name();
        }
        if matches!(verb, "type" | "key") && element.is_none() {
            ctx.focus_password = self.desktop.focus_is_password();
        }
        ctx
    }

    fn ask(&mut self, question: &str) -> Result<bool, Stop> {
        self.ui.status("paused", question);
        let before = self.desktop.foreground().window.filter(|w| *w != 0);
        let focus = self.focus();
        let ok = self.confirm.as_mut().is_some_and(|ask| ask(question));
        if ok && !self.return_front(before) {
            return Err(stop("error", "The window in front changed while you were answering, so Updraft did not act."));
        }
        if ok && focus.is_some() {
            // The window can be back in front before the keyboard is back in its field: our dialog
            // held the keyboard, and what is typed in that gap goes nowhere.
            let deadline = Instant::now() + Duration::from_millis(1200);
            while self.focus() != focus && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        // answering used the mouse or keyboard: that is not a takeover
        self.expect_pointer = None;
        self.acting_since = self.acting_since.map(|_| Instant::now());
        Ok(ok)
    }

    /// (kind, name) of the control that has the keyboard, or None when the desktop cannot say.
    fn focus(&mut self) -> Option<(String, String)> {
        self.desktop.focus_info().filter(|(kind, name)| !kind.is_empty() || !name.is_empty())
    }

    /// A dialog of ours took the focus: wait for (and help) the window that had it to get it back.
    fn return_front(&mut self, window: Option<i64>) -> bool {
        let Some(window) = window.filter(|w| *w != 0) else {
            return true;
        };
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut nudged = false;
        while self.desktop.foreground().window != Some(window) {
            let now = Instant::now();
            if now > deadline {
                return false;
            }
            if !nudged && now + Duration::from_millis(1600) > deadline {
                self.desktop.bring_front(window);
                nudged = true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        std::thread::sleep(Duration::from_millis(150));
        true
    }

    fn check_stop(&self) -> Result<(), Stop> {
        if self.stop.load(Ordering::SeqCst) {
            return Err(stop("user", self.l("已停止。", "Stopped.")));
        }
        Ok(())
    }

    /// Your input wins: typing or moving the mouse while Updraft drives stops it.
    fn takeover_check(&mut self) -> Result<(), Stop> {
        self.check_stop()?;
        if typed_since(&self.watch, self.acting_since) {
            return Err(stop("takeover", "You started typing, so Updraft stopped."));
        }
        if let Some((ex, ey)) = self.expect_pointer {
            let (px, py) = self.desktop.pointer();
            if (px - ex).abs() > TAKEOVER_PX || (py - ey).abs() > TAKEOVER_PX {
                return Err(stop("takeover", self.l("你动了鼠标，Updraft 已停止。", "You moved the mouse, so Updraft stopped.")));
            }
        }
        Ok(())
    }

    fn wait_modifiers(&mut self) -> Result<(), Stop> {
        let deadline = Instant::now() + Duration::from_secs(2);
        while self.desktop.modifiers_held() {
            if Instant::now() > deadline {
                return Err(stop("takeover", "A modifier key is held down; let go and ask again."));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }

    /// Start the model's program for the next round while the actions run.
    fn warm_next(&mut self) {
        if let Some(provider) = self.provider.as_mut() {
            provider.prepare(&self.system);
        }
    }

    /// Wait for the screen to react to what was just done and then come to rest, at most `most`
    /// seconds. It returns early only when a change was seen (front: a different window came to the
    /// front) and three looks in a row were then alike; with no change seen it waits the whole time,
    /// so a slow program is never looked at too early. "Alike" allows for something small that never
    /// stops moving, such as a spinner or a blinking caret: under 0.4% of the screen.
    fn settle_seen(&mut self, most: f64, least: f64, front: bool) -> Result<(), Stop> {
        let Some(before) = self.seen.clone() else {
            return self.settle(if front { 1.2 } else { most });
        };
        if !self.waits {
            return self.check_stop();
        }
        let start = Instant::now();
        let (mut changed, mut last, mut same): (bool, Option<Fingerprint>, u32) = (false, None, 0);
        while start.elapsed().as_secs_f64() < most {
            self.check_stop()?;
            let Some(now) = self.desktop.fingerprint() else {
                return self.settle((most - start.elapsed().as_secs_f64()).max(0.0));
            };
            changed = changed || now.0 != before.0 || (!front && sample_difference(&now.1, &before.1) > 0.004);
            same = match &last {
                Some(l) if now.0 == l.0 && sample_difference(&now.1, &l.1) < 0.004 => same + 1,
                _ => 0,
            };
            last = Some(now);
            if changed && same >= 2 && start.elapsed().as_secs_f64() >= least {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }

    fn settle(&mut self, seconds: f64) -> Result<(), Stop> {
        if !self.waits {
            return self.check_stop();
        }
        let end = Instant::now() + Duration::from_secs_f64(seconds.max(0.0));
        loop {
            let now = Instant::now();
            if now >= end {
                return Ok(());
            }
            self.check_stop()?;
            std::thread::sleep((end - now).min(Duration::from_millis(50)));
        }
    }

    /// The text for the interface language: Chinese when the setting says zh, English otherwise.
    fn l(&self, zh: &str, en: &str) -> String {
        if self.cfg.text("language") == "zh" { zh.to_string() } else { en.to_string() }
    }

    fn emit(&mut self, kind: &str, text: &str) {
        if let Some(on_event) = self.on_event.as_mut() {
            on_event(kind, text);
        }
    }

    /// Timing only, to a local file. Never the request text, the screen or typed text.
    fn log(&self, record: Value) {
        let Some(dir) = &self.log_dir else {
            return;
        };
        let seconds = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
        let mut line = json!({"t": (seconds * 1000.0).round() / 1000.0});
        if let (Value::Object(line), Value::Object(record)) = (&mut line, record) {
            line.extend(record);
        }
        let _ = std::fs::create_dir_all(dir);
        let file = dir.join(format!("{}.jsonl", utc_date(seconds as i64)));
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
            let _ = writeln!(f, "{line}");
        }
    }
}

fn typed_since(watch: &Option<Watch>, since: Option<Instant>) -> bool {
    match (watch, since) {
        (Some(watch), Some(since)) => watch.lock().unwrap().is_some_and(|key| key > since),
        _ => false,
    }
}

/// YYYY-MM-DD for seconds since 1970, in UTC. (The Python version names its files by local date.)
fn utc_date(seconds: i64) -> String {
    let z = seconds.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}
