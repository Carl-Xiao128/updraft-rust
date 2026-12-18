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
pub mod player;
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
pub use updraft_core::wire::Wire;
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
    /// Answers are spoken, not only shown.
    speak: bool,
    headphones: bool,
    player: player::Player,
    /// The service's message formats, and for Gemini the handle that carries a conversation on.
    wire: Mutex<Wire>,
    /// What a connection starts with: the instructions and the settings.
    setup: (String, Settings, bool),
    last_image: Mutex<Option<Instant>>,
    voice_failed: AtomicBool,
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

    /// Send what the wire made of one call; `make` must not send anything itself.
    fn wired(&self, make: impl FnOnce(&Wire) -> Vec<Value>) -> bool {
        let messages = make(&self.wire.lock().unwrap());
        messages.into_iter().all(|message| self.send(message))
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
        self.player.clear();
        self.stopper.store(true, Ordering::SeqCst);
        self.wired(|wire| wire.cancel());
        self.emit("phase", "stopped");
        self.end("stopped (user): Stopped.");
    }

    /// What the service tells us.
    fn on(&self, ev: Event) {
        match ev {
            Event::Speech(true) => {
                self.talking.store(true, Ordering::SeqCst);
                self.player.clear(); // talking over it silences it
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
                    self.wired(|wire| wire.respond()); // they held the key: it was for us, no need to check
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
            Event::Audio(sound) => {
                if self.speak && !self.halted.load(Ordering::SeqCst) {
                    if let Err(why) = self.player.feed(&player::unbase64(&sound), live::RATE) {
                        if !self.voice_failed.swap(true, Ordering::SeqCst) {
                            self.emit("note", &format!("{why}: answers are shown, not spoken"));
                        }
                    }
                }
            }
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
        let wire = Wire::for_settings(cfg);
        // Gemini answers as soon as the person pauses: there is no reply to hold back
        let gate_for_me = cfg.flag("live_for_me") && options.decider.is_some() && wire.can_hold_reply();
        let mic_rate = wire.mic_rate();
        let speak = cfg.flag("live_voice");
        let quit = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Shared {
            mode: cfg.text("mode").to_string(),
            hold,
            gate_for_me,
            speak,
            headphones: cfg.flag("live_headphones"),
            player: player::Player::new(quit.clone()),
            wire: Mutex::new(wire),
            setup: (live::prompt(options.mac, cfg), cfg.clone(), !gate_for_me),
            last_image: Mutex::new(None),
            voice_failed: AtomicBool::new(false),
            on_event: options.on_event,
            stopper: agent.stopper(),
            out: Mutex::new(out),
            jobs: Mutex::new(jobs),
            quit,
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

        let mut threads = Vec::new();
        let connection = shared.clone();
        let key = options.key;
        threads.push(std::thread::Builder::new().name("updraft-live".into()).spawn(move || sessions(&connection, &key, outgoing)).expect("thread"));
        let worker = shared.clone();
        let decider = options.decider;
        threads.push(std::thread::Builder::new().name("updraft-live-tools".into()).spawn(move || work_loop(&worker, agent, decider, work)).expect("thread"));
        if options.microphone {
            let ears = shared.clone();
            if let Err(why) = microphone::listen(mic_rate, shared.quit.clone(), move |pcm| ears.on_microphone(pcm)) {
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
        let voice = if s.speak { format!(", voice played {:.1} s", s.player.seconds_played()) } else { String::new() };
        s.emit("note", &format!("live off; replies {}, tool calls {}, tokens in {} out {}{voice}", count(&s.replies), count(&s.calls), count(&s.tokens_in), count(&s.tokens_out)));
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

    /// Is an answer still coming out of the speakers?
    pub fn speaking(&self) -> bool {
        self.shared.player.playing()
    }

    pub fn halt(&self) {
        self.shared.halt();
    }

    /// A typed request, treated like a spoken one.
    pub fn say_text(&self, text: &str) {
        let s = &self.shared;
        s.words(text);
        let respond = !s.halted.load(Ordering::SeqCst);
        s.wired(|wire| wire.text(text, respond));
    }

    /// Sound as if from the microphone: 16-bit mono at `live::RATE`.
    pub fn feed_audio(&self, pcm: Vec<u8>) {
        let rate = self.shared.wire.lock().unwrap().mic_rate();
        if rate == live::RATE {
            return self.shared.on_microphone(pcm);
        }
        // the service wants another rate than the recording has
        let sound = player::to_samples(&pcm, live::RATE, rate);
        self.shared.on_microphone(sound.iter().flat_map(|s| ((s * 32767.0) as i16).to_le_bytes()).collect());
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
        // Our own voice coming out of the speakers must not be heard as the person talking.
        let talking_over = self.hold && self.key_down.load(Ordering::SeqCst); // the key is held: that is the person
        if !self.hearing() || (self.player.playing() && !self.headphones && !talking_over) {
            // Hold-to-talk with the key up: the service gets silence, never the room. Silence, not
            // nothing, so it still notices that the person stopped and ends the turn.
            pcm.fill(0);
        }
        let sound = base64(&pcm);
        self.wired(|wire| vec![wire.audio(&sound)]);
    }
}

/// Stay connected: a session ends after an hour at the latest, and networks drop.
fn sessions(s: &Arc<Shared>, key: &str, outgoing: Receiver<Value>) {
    let mut failures = 0;
    let mut greeted = false;
    while !s.quit.load(Ordering::SeqCst) {
        let began = Instant::now();
        let why = session(s, key, &outgoing, &mut greeted);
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

fn session(s: &Arc<Shared>, key: &str, outgoing: &Receiver<Value>, greeted: &mut bool) -> String {
    let (prompt, cfg, respond) = &s.setup;
    let (url, header, value, setup) = {
        let mut wire = s.wire.lock().unwrap();
        let model = match cfg.text("live_model") {
            "" => wire.default_model(),
            model => model,
        };
        let (url, header, value) = wire.address(model, key);
        (url, header, value, wire.setup(prompt, cfg, s.speak, *respond, s.headphones))
    };
    let mut socket = match Socket::open(&url, header, &value) {
        Ok(socket) => socket,
        Err(why) => return why,
    };
    if let Err(why) = socket.send(&setup) {
        return why;
    }
    // Gemini says when it is ready for sound; OpenAI is, as soon as the socket is open.
    let ready_by = Instant::now() + Duration::from_secs(20);
    while s.wire.lock().unwrap().gemini() {
        match socket.read() {
            Read::Message(message) => {
                let mut wire = s.wire.lock().unwrap();
                if wire.is_ready(&message) {
                    break;
                }
                if let Some(Event::Error(code, why)) = wire.read(&message).into_iter().next() {
                    return format!("{code}: {why}");
                }
            }
            Read::Quiet if s.quit.load(Ordering::SeqCst) || Instant::now() > ready_by => return "the service did not get ready".into(),
            Read::Quiet => {}
            Read::Closed(why) => return why,
        }
    }
    while outgoing.try_recv().is_ok() {} // nothing meant for an earlier connection
    {
        let mut state = s.state.lock().unwrap();
        state.images.clear();
        state.reply.clear();
    }
    s.connected.store(true, Ordering::SeqCst);
    if !std::mem::replace(greeted, true) {
        s.emit("note", if s.speak { "live on (spoken replies)" } else { "live on (text replies)" });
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
                let events = s.wire.lock().unwrap().read(&message);
                for ev in events {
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
                    s.wired(|wire| wire.respond()); // when the check itself fails, answer: silence is worse
                } else {
                    s.emit("phase", "listening");
                }
            }
            Job::Call(id, name, arguments) => {
                s.emit("phase", "working");
                let (result, task) = tool(s, &mut agent, decider.as_ref(), &name, arguments);
                let respond = !s.halted.load(Ordering::SeqCst);
                s.wired(|wire| wire.tool_result(&id, &name, &result, respond));
                if let Some(text) = task {
                    s.job(Job::Task(text));
                }
            }
            Job::Task(text) => {
                let result = agent.run(&text);
                let how = if result.ok { "finished" } else { "did not finish" };
                let note = format!("[note from Updraft, not the person] The job you handed over {how}: {}", safety::clean(&result.summary, 300));
                s.wired(|wire| wire.text(&note, false));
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
            // Gemini takes one picture a second at most
            let gap = s.wire.lock().unwrap().image_gap();
            let wait = s.last_image.lock().unwrap().map(|at| gap.saturating_sub(at.elapsed())).unwrap_or_default();
            std::thread::sleep(wait);
            *s.last_image.lock().unwrap() = Some(Instant::now());
            if s.wired(|wire| wire.image(&item, &picture, note.as_deref())) && s.wire.lock().unwrap().keeps_images() {
                let mut state = s.state.lock().unwrap();
                state.images.push(item);
                while state.images.len() > live::KEEP_IMAGES {
                    let old = state.images.remove(0);
                    s.wired(|wire| wire.forget(&old));
                }
            }
        }
        None => {
            if let Some(note) = &note {
                s.wired(|wire| wire.text(note, false)); // a desktop with no picture: the text alone
            }
        }
    }
    s.last_view.store(s.now_ms(), Ordering::SeqCst);
    Some(text)
}
