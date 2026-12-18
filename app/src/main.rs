//! `updraft-app`: the side panel. Requests typed here go to the planner, or to the Live session
//! when Live is on; what happens is listed as it happens.
//!
//! The window runs on the main thread. Everything that can take time (the model, the desktop, the
//! Live session) runs on threads of its own and reaches the window through `Panel::as_weak`.

mod panel;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel, Weak};
use updraft_core::agent::Agent;
use updraft_core::config::{self, Settings};
use updraft_core::desktop::{el, Desktop, FakeDesktop};
use updraft_core::live::RECIPIENT;
use updraft_core::safety::MODES;
use updraft_live::{Decider, Live, Options};

use panel::{Entry, Panel};

struct App {
    window: Weak<Panel>,
    cfg: Mutex<Settings>,
    pretend: bool,
    live: Mutex<Option<Arc<Live>>>,
    /// Stops the request the planner is running.
    stopper: Mutex<Option<Arc<AtomicBool>>>,
    /// Where the answer to the question now on show goes.
    answer: Mutex<Option<Sender<bool>>>,
    /// The last window in front that was not this panel: where a typed request is meant to happen.
    last_front: Mutex<Option<i64>>,
}

impl App {
    fn on_window(&self, change: impl FnOnce(Panel) + Send + 'static) {
        let _ = self.window.upgrade_in_event_loop(change);
    }

    fn push(&self, kind: &str, text: &str) {
        let entry = Entry { kind: kind.into(), text: text.into() };
        self.on_window(move |window| {
            let entries = window.get_entries();
            if let Some(list) = entries.as_any().downcast_ref::<VecModel<Entry>>() {
                list.push(entry);
                while list.row_count() > 400 {
                    list.remove(0);
                }
            }
            // once the new line has been laid out
            let weak = window.as_weak();
            slint::Timer::single_shot(Duration::from_millis(30), move || {
                if let Some(window) = weak.upgrade() {
                    window.invoke_scroll_to_end();
                }
            });
        });
    }

    fn phase(&self, phase: &str) {
        let phase = SharedString::from(phase);
        self.on_window(move |window| window.set_phase(phase));
    }

    fn busy(&self, busy: bool) {
        self.on_window(move |window| window.set_busy(busy));
    }

    /// Put a yes/no question in the panel and wait for the answer. Never call this on the window's thread.
    fn ask(&self, question: &str) -> bool {
        let (answer, answered) = channel();
        *self.answer.lock().unwrap() = Some(answer);
        let shown = SharedString::from(question);
        self.on_window(move |window| window.set_question(shown));
        let yes = answered.recv().unwrap_or(false);
        self.on_window(|window| window.set_question("".into()));
        yes
    }

    fn desktop(&self) -> Result<Box<dyn Desktop>, String> {
        if self.pretend {
            let controls = vec![el(1, "Edit", "Search"), el(2, "Button", "Save"), el(3, "Button", "Close"), el(4, "Document", "Notes")];
            return Ok(Box::new(FakeDesktop::new(controls)));
        }
        real_desktop()
    }

    fn agent(self: &Arc<Self>) -> Result<Agent, String> {
        let cfg = self.cfg.lock().unwrap().clone();
        let planner = updraft_models::make(cfg.text("provider"), &cfg).map_err(|e| e.0);
        let mut agent = Agent::new(cfg, self.desktop()?, planner.ok());
        let app = self.clone();
        agent.confirm = Some(Box::new(move |question| app.ask(question)));
        let app = self.clone();
        agent.consent = Some(Box::new(move |who| app.ask(&format!("Share the screen with {who}?"))));
        let app = self.clone();
        agent.on_event = Some(Box::new(move |kind, text| app.push(kind, text)));
        let app = self.clone();
        agent.on_settings_changed = Some(Box::new(move |cfg: &Settings| {
            *app.cfg.lock().unwrap() = cfg.clone();
            let _ = config::save(cfg);
        }));
        Ok(agent)
    }

    /// A typed request: to Live when it is on, else to the planner on a thread of its own.
    fn submit(self: &Arc<Self>, text: String) {
        if let Some(live) = self.live.lock().unwrap().clone() {
            live.say_text(&text);
            return;
        }
        if self.stopper.lock().unwrap().is_some() {
            self.push("note", "Still working on the last request. Press Stop first.");
            return;
        }
        let app = self.clone();
        std::thread::spawn(move || {
            let mut agent = match app.agent() {
                Ok(agent) => agent,
                Err(why) => return app.push("error", &why),
            };
            *app.stopper.lock().unwrap() = Some(agent.stopper());
            app.busy(true);
            app.phase("working");
            // The panel took the keyboard when the request was typed: give it back to the window the
            // request is about.
            if let Some(window) = *app.last_front.lock().unwrap() {
                agent.desktop.bring_front(window);
                std::thread::sleep(Duration::from_millis(250));
            }
            agent.run(&text);
            *app.stopper.lock().unwrap() = None;
            app.busy(false);
            app.phase("ready");
        });
    }

    fn stop(&self) {
        if let Some(live) = self.live.lock().unwrap().as_ref() {
            live.halt();
        }
        if let Some(stopper) = self.stopper.lock().unwrap().as_ref() {
            stopper.store(true, Ordering::SeqCst);
        }
    }

    fn live_switch(self: &Arc<Self>, on: bool) {
        let app = self.clone();
        std::thread::spawn(move || {
            if !on {
                if let Some(live) = app.live.lock().unwrap().take() {
                    live.stop();
                }
                app.busy(false);
                return app.phase("ready");
            }
            if let Err(why) = app.live_start() {
                app.push("error", &why);
                app.phase("ready");
                app.on_window(|window| window.set_live_on(false));
            }
        });
    }

    fn live_start(self: &Arc<Self>) -> Result<(), String> {
        let key = config::get_key("openai");
        if key.is_empty() {
            return Err("Live needs an OpenAI key: OPENAI_API_KEY in the environment or in ~/.updraft/.env".into());
        }
        let agreed = self.cfg.lock().unwrap().list("consent").iter().any(|who| who == RECIPIENT);
        if !agreed {
            if !self.ask(&format!("Share the microphone and the screen with {RECIPIENT} while Live is on?")) {
                return Err("Not shared: Live stays off.".into());
            }
            let mut cfg = self.cfg.lock().unwrap();
            let mut consent = cfg.list("consent");
            consent.push(RECIPIENT.to_string());
            cfg.set("consent", serde_json::json!(consent));
            let _ = config::save(&cfg);
        }
        let agent = self.agent()?;
        let cfg = self.cfg.lock().unwrap().clone();
        let app = self.clone();
        let on_event = Box::new(move |kind: &str, text: &str| match kind {
            "phase" => {
                app.busy(matches!(text, "working" | "thinking"));
                app.phase(text);
            }
            "off" => {
                app.on_window(|window| window.set_live_on(false));
                app.live_switch(false);
            }
            _ => app.push(kind, text),
        });
        let decider = Some(Decider::new(&key, cfg.text("decide_model")));
        let live = Live::start(&cfg, agent, Options { key, decider, on_event, microphone: true, mac: cfg!(target_os = "macos") });
        *self.live.lock().unwrap() = Some(Arc::new(live));
        Ok(())
    }
}

#[cfg(target_os = "macos")]
fn real_desktop() -> Result<Box<dyn Desktop>, String> {
    let mut desktop = updraft_macos::MacDesktop::new();
    desktop.leave_out = vec![std::process::id() as i32]; // the model is never shown this panel
    Ok(Box::new(desktop))
}

#[cfg(windows)]
fn real_desktop() -> Result<Box<dyn Desktop>, String> {
    // Not done on Windows yet: leaving this panel out of the pictures the model gets.
    Ok(Box::new(updraft_windows::WinDesktop::new()))
}

#[cfg(not(any(target_os = "macos", windows)))]
fn real_desktop() -> Result<Box<dyn Desktop>, String> {
    Err("the Rust version has a real desktop on macOS and Windows only; start with --pretend".into())
}

/// Keep track of the window in front while it is not ours, and watch the talk key and Esc twice.
#[cfg(target_os = "macos")]
fn watch_system(app: &Arc<App>) {
    use std::time::Instant;
    use updraft_macos::keys;

    let watcher = app.clone();
    std::thread::spawn(move || {
        let mut desktop = updraft_macos::MacDesktop::new();
        let ours = std::process::id() as i64;
        loop {
            if let Some(window) = desktop.foreground().window.filter(|window| window >> 32 != ours) {
                *watcher.last_front.lock().unwrap() = Some(window);
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    });

    let talk_key = keys::key_code(app.cfg.lock().unwrap().text("talk_key")).unwrap_or(61);
    let (heard, last_escape) = (app.clone(), Mutex::new(None::<Instant>));
    let watching = keys::watch(move |code, down| {
        if code == talk_key {
            if let Some(live) = heard.live.lock().unwrap().as_ref() {
                live.talk(down);
            }
        } else if code == keys::ESCAPE && down {
            let mut last = last_escape.lock().unwrap();
            if last.is_some_and(|at| at.elapsed() < Duration::from_millis(600)) {
                heard.stop(); // Esc twice
                *last = None;
            } else {
                *last = Some(Instant::now());
            }
        }
    });
    if !watching {
        app.push("note", "The talk key and Esc twice cannot be watched: allow this app under Privacy & Security > Input Monitoring.");
    }
}

#[cfg(not(target_os = "macos"))]
fn watch_system(_app: &Arc<App>) {}

fn main() -> Result<(), String> {
    let mut cfg = config::load();
    let (mut pretend, mut say) = (false, None);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--pretend" => pretend = true,
            "--say" => say = Some(args.next().ok_or("--say needs the request in quotes")?),
            "--mode" => {
                let mode = args.next().filter(|m| MODES.contains(&m.as_str())).ok_or(format!("--mode is one of: {}", MODES.join(", ")))?;
                cfg.set("mode", serde_json::json!(mode));
            }
            "--provider" => cfg.set("provider", serde_json::json!(args.next().ok_or("--provider needs a value")?)),
            other => return Err(format!("updraft-app has no option {other} (it has --pretend, --mode, --provider, --say)")),
        }
    }

    let window = Panel::new().map_err(|e| e.to_string())?;
    window.set_entries(ModelRc::new(VecModel::<Entry>::default()));
    window.set_mode(cfg.text("mode").into());
    let planner = match cfg.text("provider") {
        "" | "auto" => updraft_models::resolve_auto(),
        spec => spec.to_string(),
    };
    window.set_planner(format!("{planner}{}", if pretend { " · pretend desktop" } else { "" }).into());

    let app = Arc::new(App {
        window: window.as_weak(),
        cfg: Mutex::new(cfg),
        pretend,
        live: Mutex::new(None),
        stopper: Mutex::new(None),
        answer: Mutex::new(None),
        last_front: Mutex::new(None),
    });
    let handler = app.clone();
    window.on_submit(move |text| handler.submit(text.to_string()));
    let handler = app.clone();
    window.on_stop(move || handler.stop());
    let handler = app.clone();
    window.on_live_toggled(move |on| handler.live_switch(on));
    let handler = app.clone();
    window.on_answered(move |yes| {
        if let Some(answer) = handler.answer.lock().unwrap().take() {
            let _ = answer.send(yes);
        }
    });
    let handler = app.clone();
    window.on_mode_picked(move |mode| {
        let mut cfg = handler.cfg.lock().unwrap();
        cfg.set("mode", serde_json::json!(mode.as_str()));
        let _ = config::save(&cfg);
        if handler.live.lock().unwrap().is_some() {
            handler.push("note", "The new mode applies to Live the next time it is switched on.");
        }
    });

    if !pretend {
        // what is in front now, before this window takes its place
        #[cfg(target_os = "macos")]
        {
            *app.last_front.lock().unwrap() = updraft_macos::MacDesktop::new().foreground().window;
        }
        watch_system(&app);
    }
    if let Some(text) = say {
        let first = app.clone();
        slint::Timer::single_shot(Duration::from_millis(400), move || first.submit(text));
    }
    window.show().map_err(|e| e.to_string())?;
    #[cfg(target_os = "macos")]
    {
        let (width, _) = updraft_macos::screen_size();
        window.window().set_position(slint::LogicalPosition::new(width as f32 - 400.0, 70.0));
    }
    slint::run_event_loop().map_err(|e| e.to_string())?;
    if let Some(live) = app.live.lock().unwrap().take() {
        live.stop();
    }
    Ok(())
}
