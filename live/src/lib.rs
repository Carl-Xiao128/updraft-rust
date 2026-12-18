//! Live mode: one realtime model that keeps listening.
//!
//! ```text
//! microphone ──────────────┐
//! screen: picture + the    ├─> realtime model (one web socket)
//! controls read as text ───┘        │ tool calls              │ what it says
//!                                   v                         v
//!                      look / act / check / task           the caller's events
//!                        │     │      │      └─ the usual planner, for long jobs
//!                        │     │      └─ Decider: has this happened?
//!                        │     └─ Agent::lines -> safety gate -> real input
//!                        └─ Agent::view: the picture and the numbered controls
//! ```
//!
//! The model never touches the computer itself. While Live is on, the microphone and the screen go
//! to the realtime service the whole time. Nothing here writes speech, screen content or typed
//! text to a log.

mod decider;
pub mod microphone;
mod socket;

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use updraft_core::agent::Agent;
use updraft_core::config::Settings;
use updraft_core::frame::base64;
use updraft_core::live::{self, Event};
use updraft_core::{decide, safety};

pub use decider::Decider;
use socket::{Read, Socket};

enum Job {
    Glance,
    ForMe(String),
    Call(String, String, Option<Map<String, Value>>),
    Task(String),
    Quit,
}

/// (kind, text). Kinds: you | say | result (as the agent's own events), phase (connecting |
/// listening | hearing | thinking | working | stopped | off), note (one line for a log: never
/// speech or screen content), off (the person asked, aloud, to end Live).
pub type OnEvent = Box<dyn Fn(&str, &str) + Send + Sync>;

struct Shared {
    mode: String,
    hold: bool,
    gate_for_me: bool,
    on_event: OnEvent,
    stopper: Arc<AtomicBool>,
    out: Mutex<Sender<Value>>,
    jobs: Mutex<Sender<Job>>,
    quit: Arc<AtomicBool>,
    connected: AtomicBool,
    halted: AtomicBool,
    talking: AtomicBool,
    waiting_words: AtomicBool,
    key_down: AtomicBool,
    /// The reply now arriving holds a tool call, so another reply follows its result.
    call_in_reply: AtomicBool,
    /// Jobs handed to the worker and not finished yet.
    pending: AtomicI64,
    replies: AtomicU64,
    calls: AtomicU64,
    tokens_in: AtomicU64,
    tokens_out: AtomicU64,
    started: Instant,
    /// Milliseconds since `started`: until when the microphone stays open after the key came up.
    open_until: AtomicU64,
    last_view: AtomicU64,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// The last things the person said: what the gate takes as their request.
    heard: Vec<String>,
    reply: String,
    /// A request is open for the caller: it needs an end.
    exchange: bool,
    /// Why the last action call of this exchange did not go through.
    trouble: String,
    images: Vec<String>,
    why: String,
}

impl Shared {
    fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    fn emit(&self, kind: &str, text: &str) {
        (self.on_event)(kind, text);
    }

    fn send(&self, message: Value) -> bool {
        self.connected.load(Ordering::SeqCst) && self.out.lock().unwrap().send(message).is_ok()
    }

    fn job(&self, job: Job) {
        self.pending.fetch_add(1, Ordering::SeqCst);
        if self.jobs.lock().unwrap().send(job).is_err() {
            self.pending.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// Is the person's sound let through right now?
    fn hearing(&self) -> bool {
        !self.hold || self.key_down.load(Ordering::SeqCst) || self.now_ms() < self.open_until.load(Ordering::SeqCst)
    }

    /// Close the open request, so the caller's view of it ends.
    fn end(&self, outcome: &str) {
        let open = std::mem::take(&mut self.state.lock().unwrap().exchange);
        if open {
            self.emit("result", outcome);
        }
    }

    fn words(&self, text: &str) {
        if !live::is_stop(text) && !live::is_off(text) {
            self.halted.store(false, Ordering::SeqCst); // a new request lifts an earlier stop
        }
        {
            let mut state = self.state.lock().unwrap();
            state.heard.push(text.to_string());
            let extra = state.heard.len().saturating_sub(3);
            state.heard.drain(..extra);
            state.exchange = true;
            state.trouble.clear();
        }
        self.emit("you", &format!("[live · {}] {text}", self.mode));
    }

    /// Esc twice, or a spoken stop: drop what is running and what the model was about to say.
    fn halt(&self) {
        self.halted.store(true, Ordering::SeqCst);
        self.stopper.store(true, Ordering::SeqCst);
        self.send(live::cancel_message());
        self.emit("phase", "stopped");
        self.end("stopped (user): Stopped.");
    }

    /// What the service tells us.
    fn on(&self, ev: Event) {
        match ev {
            Event::Speech(true) => {
                self.talking.store(true, Ordering::SeqCst);
                if self.pending.load(Ordering::SeqCst) > 0 {
                    self.stopper.store(true, Ordering::SeqCst); // talking over it stops what it was doing
                }
                self.emit("phase", "hearing");
                if self.now_ms().saturating_sub(self.last_view.load(Ordering::SeqCst)) > (live::GLANCE_EVERY * 1000.0) as u64 {
                    self.job(Job::Glance); // so it sees what they are talking about
                }
            }
            Event::Speech(false) => {
                self.talking.store(false, Ordering::SeqCst);
                self.waiting_words.store(true, Ordering::SeqCst);
                self.emit("phase", "thinking");
            }
            Event::Heard(said) => {
                self.waiting_words.store(false, Ordering::SeqCst);
                if said.is_empty() {
                    return;
                }
                self.words(&said);
                if live::is_off(&said) {
                    self.halt();
                    self.emit("off", "");
                } else if live::is_stop(&said) {
                    self.halt();
                } else if self.gate_for_me && self.hold {
                    self.send(live::respond_message()); // they held the key: it was for us, no need to check
                } else if self.gate_for_me {
                    self.job(Job::ForMe(said));
                }
            }
            Event::Reply(piece, done) => {
                let mut state = self.state.lock().unwrap();
                state.reply.push_str(&piece);
                if done {
                    let text = std::mem::take(&mut state.reply);
                    drop(state);
                    if !text.trim().is_empty() && !self.halted.load(Ordering::SeqCst) {
                        self.emit("say", text.trim());
                    }
                }
            }
            Event::Audio(_) => {} // spoken answers are not built yet: the words are shown instead
            Event::Call(id, name, arguments) => {
                self.calls.fetch_add(1, Ordering::SeqCst);
                self.call_in_reply.store(true, Ordering::SeqCst);
                self.job(Job::Call(id, name, arguments));
            }
            Event::Done(_, tokens_in, tokens_out) => {
                self.replies.fetch_add(1, Ordering::SeqCst);
                self.tokens_in.fetch_add(tokens_in.max(0) as u64, Ordering::SeqCst);
                self.tokens_out.fetch_add(tokens_out.max(0) as u64, Ordering::SeqCst);
                // A reply that called a tool is not the end: the tool's result brings the next one. (A fast
                // tool can be finished before this message arrives, so an empty job list does not tell.)
                let more_to_come = self.call_in_reply.swap(false, Ordering::SeqCst) && !self.halted.load(Ordering::SeqCst);
                if !more_to_come && self.pending.load(Ordering::SeqCst) == 0 && !self.talking.load(Ordering::SeqCst) {
                    self.emit("phase", if self.halted.load(Ordering::SeqCst) { "stopped" } else { "listening" });
                    let trouble = self.state.lock().unwrap().trouble.clone();
                    if trouble.is_empty() {
                        self.end("ok: Done");
                    } else {
                        self.end(&format!("error: a step did not go through: {trouble}"));
                    }
                }
            }
            Event::Error(code, message) => {
                if !["response_cancel_not_active", "conversation_already_has_active_response"].contains(&code.as_str()) {
                    self.emit("note", &format!("live error: {code}"));
                    self.state.lock().unwrap().why = message;
                }
            }
        }
    }
}

/// What a session needs besides the agent.
pub struct Options {
    pub key: String,
    pub decider: Option<Decider>,
    pub on_event: OnEvent,
    pub microphone: bool,
    pub mac: bool,
}

/// One live session. `start` returns at once; everything runs on its own threads until `stop`.
pub struct Live {
    shared: Arc<Shared>,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

impl Live {
    pub fn start(cfg: &Settings, agent: Agent, options: Options) -> Live {
        let (out, outgoing) = channel::<Value>();
        let (jobs, work) = channel::<Job>();
        let hold = cfg.text("live_listen") == "hold";
        let gate_for_me = cfg.flag("live_for_me") && options.decider.is_some();
        let shared = Arc::new(Shared {
            mode: cfg.text("mode").to_string(),
            hold,
            gate_for_me,
            on_event: options.on_event,
            stopper: agent.stopper(),
            out: Mutex::new(out),
            jobs: Mutex::new(jobs),
            quit: Arc::new(AtomicBool::new(false)),
            connected: AtomicBool::new(false),
            halted: AtomicBool::new(false),
            talking: AtomicBool::new(false),
            waiting_words: AtomicBool::new(false),
            key_down: AtomicBool::new(false),
            call_in_reply: AtomicBool::new(false),
            pending: AtomicI64::new(0),
            replies: AtomicU64::new(0),
            calls: AtomicU64::new(0),
            tokens_in: AtomicU64::new(0),
            tokens_out: AtomicU64::new(0),
            started: Instant::now(),
            open_until: AtomicU64::new(0),
            last_view: AtomicU64::new(0),
            state: Mutex::new(State::default()),
        });
        shared.emit("phase", "connecting");

        let model = match cfg.text("live_model") {
            "" => live::MODEL,
            model => model,
        };
        let voice = match cfg.text("live_voice_name") {
            "" => "marin",
            voice => voice,
        };
        // Spoken answers are not built yet, so the session is asked for text whatever `live_voice` says.
        let setup = live::session_update(&live::prompt(options.mac, cfg), false, voice, live::silence_ms(cfg), !gate_for_me, live::hearing_hint(cfg), cfg.flag("live_headphones"));
        let url = live::address(model);
        let mut threads = Vec::new();
        let connection = shared.clone();
        let key = options.key;
        threads.push(std::thread::Builder::new().name("updraft-live".into()).spawn(move || sessions(&connection, &url, &key, &setup, outgoing)).expect("thread"));
        let worker = shared.clone();
        let decider = options.decider;
        threads.push(std::thread::Builder::new().name("updraft-live-tools".into()).spawn(move || work_loop(&worker, agent, decider, work)).expect("thread"));
        if options.microphone {
            let ears = shared.clone();
            if let Err(why) = microphone::listen(live::RATE, shared.quit.clone(), move |pcm| ears.on_microphone(pcm)) {
                shared.emit("note", &why);
            }
        }
        Live { shared, threads: Mutex::new(threads) }
    }

    pub fn stop(&self) {
        let s = &self.shared;
        if s.quit.swap(true, Ordering::SeqCst) {
            return;
        }
        s.stopper.store(true, Ordering::SeqCst);
        let _ = s.jobs.lock().unwrap().send(Job::Quit);
        for thread in self.threads.lock().unwrap().drain(..) {
            let _ = thread.join();
        }
        s.emit("phase", "off");
        s.end("stopped (user): Live is off");
        let count = |n: &AtomicU64| n.load(Ordering::SeqCst);
        s.emit("note", &format!("live off; replies {}, tool calls {}, tokens in {} out {}", count(&s.replies), count(&s.calls), count(&s.tokens_in), count(&s.tokens_out)));
    }

    /// Has the connection given up for good?
    pub fn failed(&self) -> bool {
        self.shared.quit.load(Ordering::SeqCst)
    }

    pub fn connected(&self) -> bool {
        self.shared.connected.load(Ordering::SeqCst)
    }

    /// The talk key went down or came up. It only matters in hold-to-talk.
    pub fn talk(&self, down: bool) {
        let s = &self.shared;
        if !s.hold {
            return;
        }
        s.key_down.store(down, Ordering::SeqCst);
        if !down {
            s.open_until.store(s.now_ms() + (live::KEY_TAIL * 1000.0) as u64, Ordering::SeqCst);
        }
        s.emit("phase", if down { "hearing" } else { "listening" });
    }

    pub fn halt(&self) {
        self.shared.halt();
    }

    /// A typed request, treated like a spoken one.
    pub fn say_text(&self, text: &str) {
        let s = &self.shared;
        s.words(text);
        s.send(live::text_message(text));
        if !s.halted.load(Ordering::SeqCst) {
            s.send(live::respond_message());
        }
    }

    /// Sound as if from the microphone: 16-bit mono at `live::RATE`.
    pub fn feed_audio(&self, pcm: Vec<u8>) {
        self.shared.on_microphone(pcm);
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Shared {
    fn on_microphone(&self, mut pcm: Vec<u8>) {
        if !self.connected.load(Ordering::SeqCst) {
            return;
        }
        if !self.hearing() {
            // Hold-to-talk with the key up: the service gets silence, never the room. Silence, not
            // nothing, so it still notices that the person stopped and ends the turn.
            pcm.fill(0);
        }
        self.send(live::audio_message(&base64(&pcm)));
    }
}

/// Stay connected: a session ends after an hour at the latest, and networks drop.
fn sessions(s: &Arc<Shared>, url: &str, key: &str, setup: &Value, outgoing: Receiver<Value>) {
    let mut failures = 0;
    let mut greeted = false;
    while !s.quit.load(Ordering::SeqCst) {
        let began = Instant::now();
        let why = session(s, url, key, setup, &outgoing, &mut greeted);
        s.connected.store(false, Ordering::SeqCst);
        if s.quit.load(Ordering::SeqCst) {
            return;
        }
        s.emit("note", &format!("live connection ended: {}", safety::scrub(&why).chars().take(160).collect::<String>()));
        failures = if began.elapsed() > Duration::from_secs(30) { 0 } else { failures + 1 };
        if failures >= 4 {
            s.emit("say", &format!("Live stopped: {}", if why.is_empty() { "the connection kept failing" } else { &why }));
            s.quit.store(true, Ordering::SeqCst);
            s.emit("phase", "off");
            let _ = s.jobs.lock().unwrap().send(Job::Quit);
            return;
        }
        s.emit("phase", "connecting");
        std::thread::sleep(Duration::from_millis((1500 * failures).min(8000)));
    }
}

fn session(s: &Arc<Shared>, url: &str, key: &str, setup: &Value, outgoing: &Receiver<Value>, greeted: &mut bool) -> String {
    let mut socket = match Socket::open(url, key) {
        Ok(socket) => socket,
        Err(why) => return why,
    };
    if let Err(why) = socket.send(setup) {
        return why;
    }
    while outgoing.try_recv().is_ok() {} // nothing meant for an earlier connection
    {
        let mut state = s.state.lock().unwrap();
        state.images.clear();
        state.reply.clear();
    }
    s.connected.store(true, Ordering::SeqCst);
    if !std::mem::replace(greeted, true) {
        s.emit("note", "live on (text replies)");
    }
    s.emit("phase", "listening");
    loop {
        if s.quit.load(Ordering::SeqCst) {
            socket.close();
            return String::new();
        }
        while let Ok(message) = outgoing.try_recv() {
            if let Err(why) = socket.send(&message) {
                return why;
            }
        }
        match socket.read() {
            Read::Message(message) => {
                if let Some(ev) = live::read_event(&message) {
                    s.on(ev);
                }
            }
            Read::Quiet => {}
            Read::Closed(why) => return why,
        }
    }
}

/// Tools, on their own thread, which also owns the agent.
fn work_loop(s: &Arc<Shared>, mut agent: Agent, decider: Option<Decider>, work: Receiver<Job>) {
    while let Ok(job) = work.recv() {
        if s.quit.load(Ordering::SeqCst) {
            return;
        }
        match job {
            Job::Quit => return,
            Job::Glance => {
                if s.now_ms().saturating_sub(s.last_view.load(Ordering::SeqCst)) > (live::GLANCE_EVERY * 1000.0) as u64 {
                    show(s, &mut agent, true);
                }
            }
            Job::ForMe(said) => {
                let p = decider.as_ref().and_then(|d| d.ask(decide::FOR_ME, &said, None));
                if p.is_none_or(|p| p >= 0.5) {
                    s.send(live::respond_message()); // when the check itself fails, answer: silence is worse
                } else {
                    s.emit("phase", "listening");
                }
            }
            Job::Call(id, name, arguments) => {
                s.emit("phase", "working");
                let (result, task) = tool(s, &mut agent, decider.as_ref(), &name, arguments);
                s.send(live::tool_result_message(&id, &result));
                if !s.halted.load(Ordering::SeqCst) {
                    s.send(live::respond_message());
                }
                if let Some(text) = task {
                    s.job(Job::Task(text));
                }
            }
            Job::Task(text) => {
                let result = agent.run(&text);
                let how = if result.ok { "finished" } else { "did not finish" };
                s.send(live::text_message(&format!("[note from Updraft, not the person] The job you handed over {how}: {}", safety::clean(&result.summary, 300))));
            }
        }
        s.pending.fetch_sub(1, Ordering::SeqCst);
    }
}

fn tool(s: &Arc<Shared>, agent: &mut Agent, decider: Option<&Decider>, name: &str, arguments: Option<Map<String, Value>>) -> (Value, Option<String>) {
    if s.halted.load(Ordering::SeqCst) {
        return (json!({"error": "refused: the person said stop; nothing runs until they ask again"}), None);
    }
    let Some(arguments) = arguments else {
        return (json!({"error": "the arguments were not valid JSON"}), None);
    };
    let result = match name {
        "look" => match show(s, agent, false) {
            Some(text) => json!({"screen": text}),
            None => json!({"error": "the screen could not be seen"}),
        },
        "act" => {
            let lines: Option<Vec<String>> = match arguments.get("lines") {
                Some(Value::String(line)) => Some(vec![line.clone()]),
                Some(Value::Array(items)) if !items.is_empty() => items.iter().map(|x| x.as_str().map(str::to_string)).collect(),
                _ => None,
            };
            let Some(lines) = lines else {
                return (json!({"error": "act takes a list of command lines"}), None);
            };
            if lines.len() > live::MAX_LINES {
                return (json!({"error": format!("at most {} lines per call", live::MAX_LINES)}), None);
            }
            if !agent.has_view() && lines.iter().any(|line| live::needs_look(line)) {
                return (json!({"error": "the screen has changed since your last look: call look, then use its numbers and positions"}), None);
            }
            let end = Instant::now() + Duration::from_millis(1500); // the words usually arrive just after the call
            while s.waiting_words.load(Ordering::SeqCst) && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(30));
            }
            let request = s.state.lock().unwrap().heard.join(" ");
            let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
            let (steps, mut stopped) = agent.lines(&lines, &request);
            // What the last action call left behind decides how the exchange ends: a later call that works clears it.
            let wrong = steps.iter().filter_map(|step| step.split_once(" -> ")).map(|(_, outcome)| outcome).filter(|outcome| safety::went_wrong(outcome)).next_back();
            s.state.lock().unwrap().trouble = wrong.map(|w| w.chars().take(200).collect()).unwrap_or_default();
            if s.talking.load(Ordering::SeqCst) && stopped.starts_with("user") {
                stopped = "stopped: the person started talking over you".into();
            }
            let mut out = json!({"results": steps, "screen": show(s, agent, false).unwrap_or_default()});
            if !stopped.is_empty() {
                out["stopped"] = json!(stopped);
            }
            out
        }
        "check" => {
            let Some(decider) = decider else {
                return (json!({"error": "no verifier is set up; use look"}), None);
            };
            let Ok((frame, elements)) = agent.view("standard") else {
                return (json!({"error": "the screen could not be seen"}), None);
            };
            let question: String = arguments.get("question").and_then(Value::as_str).unwrap_or_default().chars().take(500).collect();
            let text = live::state_text(agent.desktop.as_mut(), &frame, &elements, &s.mode);
            let p = decider.ask(&question, &text, frame.jpeg_b64().as_deref());
            json!({"answer": decide::verdict(p), "probability": p})
        }
        "task" => {
            let text = arguments.get("text").and_then(Value::as_str).unwrap_or_default().trim().to_string();
            if text.is_empty() || agent.provider.is_none() {
                return (json!({"error": "nothing to hand over"}), None);
            }
            return (json!({"started": true, "note": "the planner is working on it; you will be told how it ended"}), Some(text));
        }
        other => json!({"error": format!("there is no tool called {other}")}),
    };
    (result, None)
}

/// Look, put the picture of this look into the conversation and return its text. Older pictures are
/// taken out again: each one left in is sent, and paid for, with every later reply. `glance`: nobody
/// asked, so the text rides along with the picture.
fn show(s: &Arc<Shared>, agent: &mut Agent, glance: bool) -> Option<String> {
    let (frame, elements) = agent.view("standard").ok()?;
    let text = live::state_text(agent.desktop.as_mut(), &frame, &elements, &s.mode);
    let note = glance.then(|| format!("[the screen now, from Updraft]\n{text}"));
    match frame.jpeg_b64() {
        Some(picture) => {
            static NUMBER: AtomicU64 = AtomicU64::new(0);
            let item = format!("img_{:06}", NUMBER.fetch_add(1, Ordering::SeqCst) + 1);
            if s.send(live::image_message(&item, &picture, note.as_deref())) {
                let mut state = s.state.lock().unwrap();
                state.images.push(item);
                while state.images.len() > live::KEEP_IMAGES {
                    let old = state.images.remove(0);
                    s.send(live::forget_message(&old));
                }
            }
        }
        None => {
            if let Some(note) = &note {
                s.send(live::text_message(note)); // a desktop with no picture: the text alone
            }
        }
    }
    s.last_view.store(s.now_ms(), Ordering::SeqCst);
    Some(text)
}
