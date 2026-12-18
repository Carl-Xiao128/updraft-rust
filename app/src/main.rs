//! `updraft-app`: the side panel. Requests typed here go to the planner, or to the Live session
//! when Live is on; what happens is listed as it happens.
//!
//! The window runs on the main thread. Everything that can take time (the model, the desktop, the
//! Live session) runs on threads of its own and reaches the window through `Panel::as_weak`.

mod overlay;
mod panel;
mod record;
mod system;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slint::{ComponentHandle, ModelRc, SharedString, VecModel, Weak};
use updraft_core::agent::Agent;
use updraft_core::config::{self, Settings};
use updraft_core::desktop::{el, Desktop, FakeDesktop};
use updraft_core::safety::MODES;
use updraft_live::{Decider, Live, Options, Wire};

use overlay::OverlayUi;
use panel::{Act, Ask, Confirm, History, Totals, Lang, LiveBar, Overlay, Panel, Permission, Planner, Record, Row, Setup, Tray};
use updraft_core::history::{self, Recorder};

struct App {
    window: Weak<Panel>,
    bar: Weak<LiveBar>,
    tray: Weak<Tray>,
    overlay: OverlayUi,
    history: Weak<History>,
    setup: Weak<Setup>,
    ask_window: Weak<Ask>,
    confirm: Weak<Confirm>,
    /// What the record panel shows, and when it comes and goes.
    record: Mutex<record::Record>,
    /// The talk key is down.
    held: AtomicBool,
    recorder: Mutex<Recorder>,
    /// What was asked and how it ended, this session: the planner is told.
    session: Mutex<Vec<(String, String)>>,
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

    /// Fill the setup window with what is true now, and show it.
    fn show_setup(&self) {
        #[cfg(target_os = "macos")]
        let checks = updraft_macos::checks(false);
        #[cfg(not(target_os = "macos"))]
        let checks: Vec<(bool, &'static str, String)> = Vec::new();
        let permissions: Vec<Permission> = checks
            .iter()
            .map(|(ok, what, _)| {
                let (name, what) = what.split_once(':').unwrap_or((what, ""));
                Permission { name: name.trim().into(), what: what.trim().into(), ok: *ok }
            })
            .collect();
        let permissions_ok = permissions.iter().all(|p| p.ok);
        let (service, spec, live_model) = {
            let cfg = self.cfg.lock().unwrap();
            (cfg.text("live_provider").to_string(), cfg.text("provider").to_string(), cfg.text("live_model").to_string())
        };
        let (key_openai, key_gemini) = (!config::get_key("openai").is_empty(), !config::get_key("gemini").is_empty());
        let auto = updraft_models::resolve_auto();
        let ready = auto != "demo";
        let claude = updraft_models::claude_ready();
        let spec = if spec.is_empty() { "auto".to_string() } else { spec };
        let planners: Vec<Planner> = [("auto", "Automatic", ready), ("openai:gpt-6.3-astra", "OpenAI gpt-6.3-astra", key_openai), ("claude-cli:opus", "Claude Opus (Claude Code)", claude)]
            .iter()
            .map(|(spec, label, ok)| Planner { spec: (*spec).into(), label: (*label).into(), ok: *ok })
            .collect();
        // "" when the chosen planner cannot be used yet
        let planner = match spec.as_str() {
            "auto" if ready => auto,
            "auto" => String::new(),
            named => planners.iter().find(|p| p.spec == named).map_or(true, |p| p.ok).then(|| named.to_string()).unwrap_or_default(),
        };
        let can_restart = system::bundle().is_some();
        let _ = self.setup.upgrade_in_event_loop(move |window| {
            window.set_permissions(ModelRc::new(VecModel::from(permissions)));
            window.set_permissions_ok(permissions_ok);
            window.set_service(service.into());
            window.set_key_openai(key_openai);
            window.set_key_gemini(key_gemini);
            window.set_planner(planner.into());
            window.set_planner_spec(spec.into());
            window.set_planners(ModelRc::new(VecModel::from(planners)));
            window.set_can_restart(can_restart);
            if !window.window().is_visible() {
                window.set_live_model(live_model.into());
                window.set_note("".into());
                let (wide, high) = overlay::screen();
                let _ = window.show();
                let size = window.window().size().to_logical(window.window().scale_factor());
                // With a permission missing, System Settings and macOS's own question are open in the
                // middle of the screen: this window goes to the left, out of their way.
                let x = if permissions_ok { (wide - size.width) / 2.0 } else { 30.0 };
                window.window().set_position(slint::LogicalPosition::new(x, ((high - size.height) / 2.0 - 20.0).max(30.0)));
                overlay::order(window.window(), true, true);
            }
        });
    }

    /// A key typed in the setup window: ask OpenAI whether it is good, and keep it only if it is.
    fn save_key(self: &Arc<Self>, key: String) {
        let app = self.clone();
        let note = |app: &App, checking: bool, bad: bool, text: String| {
            let _ = app.setup.upgrade_in_event_loop(move |window| {
                window.set_checking(checking);
                window.set_note_bad(bad);
                window.set_note(text.into());
            });
        };
        note(&app, true, false, "Checking the key with the service…".into());
        std::thread::spawn(move || {
            let wire = Wire::for_settings(&app.cfg.lock().unwrap());
            let (vendor, service) = (wire.key_name(), wire.recipient());
            let (bad, said) = match updraft_models::check_key(vendor, &key) {
                ("ok", _) => match updraft_core::setup::save_key(vendor, &key, &config::home()) {
                    Ok(()) => (false, "Saved. Live can be switched on now.".to_string()),
                    Err(why) => (true, format!("The key is good, but it could not be saved: {why}")),
                },
                ("refused", why) => (true, format!("Not saved: {why}.")),
                (_, why) => (true, format!("Not saved: {service} could not be reached ({why}).")),
            };
            note(&app, false, bad, said);
            app.show_setup();
        });
    }

    /// Fill the history window from the file, newest first, and show it in front.
    fn show_history(&self) {
        self.fill_history(String::new(), true);
    }

    /// Fill the history window with the requests that contain `query` (all of them when it is empty).
    fn fill_history(&self, query: String, show: bool) {
        use chrono::{Local, TimeZone};
        let all = history::load(&history::path());
        let at = |r: &serde_json::Value| Local.timestamp_opt(r["t"].as_f64().unwrap_or(0.0) as i64, 0).single();
        let strings = |r: &serde_json::Value, name: &str| -> Vec<String> {
            r[name].as_array().map(|items| items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default()
        };
        // totals are over everything, whatever is being searched for
        let mut sessions: Vec<i64> = all.iter().map(|r| r["session"].as_i64().unwrap_or(0)).collect();
        let count_in = |session: i64| sessions.iter().filter(|s| **s == session).count() as i32;
        let per_session: std::collections::BTreeMap<i64, i32> = sessions.iter().map(|s| (*s, count_in(*s))).collect();
        let first_in: std::collections::BTreeMap<i64, String> = all.iter().rev().fold(Default::default(), |mut first, r| {
            first.insert(r["session"].as_i64().unwrap_or(0), at(r).map(|t| t.format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default());
            first
        });
        sessions.sort_unstable();
        sessions.dedup();
        let seconds: f64 = all.iter().map(|r| r["seconds"].as_f64().unwrap_or(0.0)).sum();
        let totals = Totals {
            sessions: sessions.len() as i32,
            requests: all.len() as i32,
            ok: all.iter().filter(|r| r["ok"].as_bool().unwrap_or(false)).count() as i32,
            steps: all.iter().map(|r| r["steps"].as_array().map_or(0, Vec::len)).sum::<usize>() as i32,
            time: if seconds < 120.0 { format!("{} s", seconds.round()) } else { format!("{:.1} min", seconds / 60.0) }.into(),
            all: all.len() as i32,
        };
        let needle = query.trim().to_lowercase();
        let mut last_session = None;
        // the lists inside a record can only be made on the window's thread: carry them as plain lists
        struct Row {
            head: bool,
            when: String,
            count: i32,
            request: String,
            summary: String,
            ok: bool,
            mode: String,
            clock: String,
            stamp: String,
            seconds: String,
            steps: Vec<Act>,
            said: Vec<SharedString>,
        }
        let rows: Vec<Row> = all
            .iter()
            .rev()
            .filter(|r| needle.is_empty() || r.to_string().to_lowercase().contains(&needle))
            .take(500)
            .map(|r| {
                let session = r["session"].as_i64().unwrap_or(0);
                let head = last_session != Some(session);
                last_session = Some(session);
                let steps: Vec<Act> = strings(r, "steps")
                    .iter()
                    .map(|step| {
                        let (cmd, out) = step.split_once(" -> ").unwrap_or((step, ""));
                        Act { cmd: cmd.into(), out: out.into(), bad: record::went_wrong(out), warn: out.contains("dry run") }
                    })
                    .collect();
                let said: Vec<SharedString> = strings(r, "said").iter().map(SharedString::from).collect();
                let seconds = r["seconds"].as_f64().unwrap_or(0.0);
                Row {
                    head,
                    when: first_in.get(&session).cloned().unwrap_or_default(),
                    count: per_session.get(&session).copied().unwrap_or(0),
                    request: r["request"].as_str().unwrap_or_default().to_string(),
                    summary: r["summary"].as_str().unwrap_or_default().to_string(),
                    ok: r["ok"].as_bool().unwrap_or(false),
                    mode: r["mode"].as_str().unwrap_or_default().to_uppercase(),
                    clock: at(r).map(|t| t.format("%H:%M").to_string()).unwrap_or_default(),
                    stamp: at(r).map(|t| t.format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default(),
                    seconds: if seconds.fract() == 0.0 { format!("{seconds:.0}") } else { format!("{seconds:.1}") },
                    steps,
                    said,
                }
            })
            .collect();
        let _ = self.history.upgrade_in_event_loop(move |window| {
            let records: Vec<Record> = rows
                .into_iter()
                .map(|row| Record {
                    head: row.head,
                    when: row.when.into(),
                    count: row.count,
                    request: row.request.into(),
                    summary: row.summary.into(),
                    ok: row.ok,
                    mode: row.mode.into(),
                    clock: row.clock.into(),
                    stamp: row.stamp.into(),
                    seconds: row.seconds.into(),
                    steps: ModelRc::new(VecModel::from(row.steps)),
                    said: ModelRc::new(VecModel::from(row.said)),
                })
                .collect();
            window.set_records(ModelRc::new(VecModel::from(records)));
            window.set_totals(totals);
            window.set_selected(0);
            if show {
                window.set_query("".into());
                let _ = window.show();
                // a window of a menu bar program opens behind whatever is in use: bring it to the front
                overlay::order(window.window(), true, true);
            }
        });
    }

    /// Something happened: into the history file and onto the record panel.
    fn push(&self, kind: &str, text: &str) {
        self.recorder.lock().unwrap().event(kind, text);
        self.feed(kind, text);
    }

    /// One event for the record panel: hear, you, step, say, result, cancel, or a note.
    fn feed(&self, kind: &str, text: &str) {
        let stay = self.cfg.lock().unwrap().number("panel_seconds").max(1) as f64;
        self.record.lock().unwrap().feed(kind, text, Instant::now(), stay);
        self.show_record();
    }

    /// Draw the record as it now is: the panel, and the light along the screen's edges.
    fn show_record(&self) {
        let (panel_on, glow_on) = {
            let cfg = self.cfg.lock().unwrap();
            (cfg.flag("side_panel"), cfg.flag("edge_glow"))
        };
        let record = self.record.lock().unwrap();
        let rows: Vec<Row> = record.lines.iter().map(|l| Row { kind: l.kind.into(), a: l.a.as_str().into(), b: l.b.as_str().into(), bad: l.bad, warn: l.warn }).collect();
        let (shown, hearing, ended, hidden) = (record.shown && panel_on, record.hearing, record.ended, record.hidden as i32);
        let mode = SharedString::from(record.mode.to_uppercase());
        let seconds = record.seconds(Instant::now()).map(|s| format!("{s:.1}")).unwrap_or_default();
        self.overlay.glow(if glow_on { record.glow } else { "" });
        drop(record);
        let held = self.held.load(Ordering::SeqCst);
        self.on_window(move |window| {
            window.set_rows(ModelRc::new(VecModel::from(rows)));
            window.set_hearing(hearing);
            window.set_ended(ended);
            window.set_hidden(hidden);
            window.set_mode(mode);
            window.set_held(held);
            window.set_elapsed(if seconds.is_empty() { "".into() } else { format!("{seconds}s").into() });
            window.set_took(seconds.into());
            if shown {
                overlay::order(window.window(), true, false);
            } else if window.get_shown() {
                // once it has faded
                let weak = window.as_weak();
                slint::Timer::single_shot(Duration::from_millis(350), move || {
                    if let Some(window) = weak.upgrade().filter(|window| !window.get_shown()) {
                        overlay::order(window.window(), false, false);
                    }
                });
            }
            window.set_shown(shown);
        });
    }

    /// Ten times a second: the timer in the panel's corner, and the panel's stay running out.
    fn tick(&self) {
        overlay::enforce();
        let mut record = self.record.lock().unwrap();
        let changed = record.tick(Instant::now());
        let running = record.shown && !record.ended;
        let seconds = record.seconds(Instant::now());
        drop(record);
        if changed {
            self.show_record();
        } else if let (true, Some(seconds)) = (running, seconds) {
            self.on_window(move |window| window.set_elapsed(format!("{seconds:.1}s").into()));
        }
    }

    fn phase(&self, phase: &str) {
        match phase {
            // the panel comes up as soon as you start talking
            "hearing" => self.feed("hear", ""),
            // what was heard was not a request: the panel goes again
            "listening" | "stopped" => {
                let idle = {
                    let record = self.record.lock().unwrap();
                    record.hearing && record.lines.is_empty()
                };
                if idle {
                    self.feed("cancel", "");
                }
            }
            _ => {}
        }
        let shown = SharedString::from(phase);
        let _ = self.bar.upgrade_in_event_loop(move |bar| bar.set_phase(shown));
    }

    /// Live went on or off: the panel's switch and the menu follow.
    fn live_shown(&self, on: bool) {
        self.overlay.quiet.store(on, Ordering::SeqCst);
        let _ = self.tray.upgrade_in_event_loop(move |tray| tray.set_live_on(on));
    }

    /// Change one setting, save it, and show it in the panel and the menu.
    /// Put every window and the menu into the language the settings name.
    fn apply_language(&self) {
        let zh = self.cfg.lock().unwrap().text("language") == "zh";
        self.on_window(move |window| window.global::<Lang>().set_zh(zh));
        let _ = self.bar.upgrade_in_event_loop(move |bar| bar.global::<Lang>().set_zh(zh));
        let _ = self.tray.upgrade_in_event_loop(move |tray| tray.global::<Lang>().set_zh(zh));
        let _ = self.history.upgrade_in_event_loop(move |window| window.global::<Lang>().set_zh(zh));
        let _ = self.setup.upgrade_in_event_loop(move |window| window.global::<Lang>().set_zh(zh));
        let _ = self.ask_window.upgrade_in_event_loop(move |window| window.global::<Lang>().set_zh(zh));
        let _ = self.confirm.upgrade_in_event_loop(move |window| window.global::<Lang>().set_zh(zh));
    }

    /// The ask key, or "Ask…" in the menu: the box a request is typed into, with the keyboard in it.
    fn ask_box(self: &Arc<Self>) {
        let mode = SharedString::from(self.cfg.lock().unwrap().text("mode").to_uppercase());
        let _ = self.ask_window.upgrade_in_event_loop(move |window| {
            window.set_mode(mode);
            overlay::order(window.window(), true, true);
            window.set_focus_tick(window.get_focus_tick() + 1);
        });
    }

    /// Take the ask box down and hand the keyboard back to the window the person was in.
    fn ask_done(&self) {
        let _ = self.ask_window.upgrade_in_event_loop(|window| overlay::order(window.window(), false, false));
        #[cfg(target_os = "macos")]
        if !self.pretend {
            if let Some(window) = *self.last_front.lock().unwrap() {
                updraft_macos::MacDesktop::new().bring_front(window);
            }
        }
    }

    fn choose(&self, name: &'static str, value: &str) {
        let mut cfg = self.cfg.lock().unwrap();
        cfg.set(name, serde_json::json!(value));
        let _ = config::save(&cfg);
        drop(cfg);
        let planner = match (name, value) {
            ("provider", "" | "auto") => updraft_models::resolve_auto(),
            _ => value.to_string(),
        };
        let shown = SharedString::from(value);
        let _ = self.tray.upgrade_in_event_loop(move |tray| match name {
            "mode" => tray.set_mode(shown),
            "live_listen" => tray.set_listen(shown),
            "live_provider" => tray.set_service(shown),
            "provider" => {
                tray.set_planner(shown);
                tray.set_planner_name(planner.into());
            }
            _ => {}
        });
        if name == "language" {
            return self.apply_language();
        }
        if name != "provider" && self.live.lock().unwrap().is_some() {
            self.push("note", "This applies to Live the next time it is switched on.");
        }
    }

    /// Put the Live bar up at the top of the screen, or take it down.
    fn show_bar(&self, on: bool) {
        let cfg = self.cfg.lock().unwrap();
        let mode = SharedString::from(cfg.text("mode").to_uppercase());
        let hold_key = SharedString::from(if cfg.text("live_listen") == "hold" { cfg.text("talk_key") } else { "" });
        drop(cfg);
        let _ = self.bar.upgrade_in_event_loop(move |bar| {
            if on {
                bar.set_mode(mode);
                bar.set_hold_key(hold_key);
                bar.set_phase("connecting".into());
            }
            overlay::order(bar.window(), on, false);
        });
    }

    fn busy(&self, busy: bool) {
        self.on_window(move |window| window.set_busy(busy));
    }

    /// Put a yes/no question on the screen and wait for the answer; none within a minute is a no.
    /// Never call this on the window's thread.
    fn ask(&self, question: &str) -> bool {
        const WAIT: i32 = 60;
        let (answer, answered) = channel();
        *self.answer.lock().unwrap() = Some(answer);
        let shown = SharedString::from(question);
        let _ = self.confirm.upgrade_in_event_loop(move |window| {
            window.set_question(shown);
            window.set_left(WAIT);
            overlay::order(window.window(), true, false);
        });
        let mut yes = false;
        for left in (0..WAIT).rev() {
            match answered.recv_timeout(Duration::from_secs(1)) {
                Ok(said) => {
                    yes = said;
                    break;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    let _ = self.confirm.upgrade_in_event_loop(move |window| window.set_left(left));
                }
                Err(_) => break,
            }
        }
        self.answer.lock().unwrap().take();
        let _ = self.confirm.upgrade_in_event_loop(|window| overlay::order(window.window(), false, false));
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
        agent.ui = Box::new(self.overlay.clone());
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
            if live.connected() {
                live.say_text(&text);
                return;
            }
            // typed while Live is still connecting: hold it until the line is up
            let app = self.clone();
            std::thread::spawn(move || {
                for _ in 0..80 {
                    if live.connected() {
                        return live.say_text(&text);
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                app.push("error", "Live is not connected, so the request was not sent.");
            });
            return;
        }
        if self.stopper.lock().unwrap().is_some() {
            self.push("note", "Still working on the last request. Press Stop first.");
            return;
        }
        self.overlay.wipe();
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
            agent.history = app.session.lock().unwrap().clone();
            agent.run(&text);
            *app.session.lock().unwrap() = std::mem::take(&mut agent.history);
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
                app.show_bar(false);
                app.overlay.wipe();
                app.feed("cancel", ""); // Live is over: its panel goes with it
                app.live_shown(false);
                app.busy(false);
                return app.phase("ready");
            }
            if let Err(why) = app.live_start() {
                app.push("error", &why);
                app.phase("ready");
                app.live_shown(false);
            }
        });
    }

    fn live_start(self: &Arc<Self>) -> Result<(), String> {
        let wire = Wire::for_settings(&self.cfg.lock().unwrap());
        let recipient = wire.recipient();
        let key = config::get_key(wire.key_name());
        if key.is_empty() {
            let name = config::key_env(wire.key_name()).unwrap_or_default();
            return Err(format!("Live with {recipient} needs a key: {name} in the environment or in ~/.updraft/.env"));
        }
        let agreed = self.cfg.lock().unwrap().list("consent").iter().any(|who| who == recipient);
        if !agreed {
            if !self.ask(&format!("Share the microphone and the screen with {recipient} while Live is on?")) {
                return Err("Not shared: Live stays off.".into());
            }
            let mut cfg = self.cfg.lock().unwrap();
            let mut consent = cfg.list("consent");
            consent.push(recipient.to_string());
            cfg.set("consent", serde_json::json!(consent));
            let _ = config::save(&cfg);
        }
        let agent = self.agent()?;
        let cfg = self.cfg.lock().unwrap().clone();
        self.show_bar(true);
        self.live_shown(true);
        let app = self.clone();
        let on_event = Box::new(move |kind: &str, text: &str| match kind {
            "phase" => {
                app.busy(matches!(text, "working" | "thinking"));
                app.phase(text);
            }
            "off" => app.live_switch(false),
            _ => app.push(kind, text),
        });
        let decider = Decider::for_settings(&cfg);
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
    let ask_key = keys::key_code(app.cfg.lock().unwrap().text("ask_key"));
    let (heard, last_escape) = (app.clone(), Mutex::new(None::<Instant>));
    let watching = keys::watch(move |code, down| {
        if code == talk_key {
            heard.held.store(down, Ordering::SeqCst);
            let live = heard.live.lock().unwrap().clone();
            if let Some(live) = live {
                live.talk(down);
                if down {
                    heard.feed("hear", ""); // holding the key brings the panel up
                }
            }
        } else if Some(code) == ask_key && down {
            heard.ask_box();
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
    let _ = watching; // when macOS does not allow it, the start says which permission is missing
}

#[cfg(not(target_os = "macos"))]
fn watch_system(_app: &Arc<App>) {}

fn main() -> Result<(), String> {
    let mut cfg = config::load();
    let (mut pretend, mut say, mut live, mut show_history, mut show_setup) = (false, None, false, false, false);
    let mut menu_test: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--pretend" => pretend = true,
            "--live" => live = true,
            "--history" => show_history = true,
            "--setup" => show_setup = true,
            // for testing: choose menu entries one after another, as if clicked ("live,mode:guide,history")
            "--menu" => menu_test = Some(args.next().ok_or("--menu needs a list of entries")?),
            "--say" => say = Some(args.next().ok_or("--say needs the request in quotes")?),
            "--mode" => {
                let mode = args.next().filter(|m| MODES.contains(&m.as_str())).ok_or(format!("--mode is one of: {}", MODES.join(", ")))?;
                cfg.set("mode", serde_json::json!(mode));
            }
            "--provider" => cfg.set("provider", serde_json::json!(args.next().ok_or("--provider needs a value")?)),
            other => return Err(format!("updraft-app has no option {other} (it has --pretend, --live, --history, --setup, --mode, --provider, --say)")),
        }
    }

    // One Updraft at a time, real desktop only: a second one would also listen for the talk key.
    let _lock = if pretend {
        None
    } else {
        Some(system::only_instance().ok_or("Updraft is already running (look for its icon in the menu bar).")?)
    };

    let window = Panel::new().map_err(|e| e.to_string())?;
    window.set_rows(ModelRc::new(VecModel::<Row>::default()));
    let ask_window = Ask::new().map_err(|e| e.to_string())?;
    let confirm = Confirm::new().map_err(|e| e.to_string())?;
    let planner = match cfg.text("provider") {
        "" | "auto" => updraft_models::resolve_auto(),
        spec => spec.to_string(),
    };

    let bar = LiveBar::new().map_err(|e| e.to_string())?;
    let tray = Tray::new().map_err(|e| e.to_string())?;
    let overlay = Overlay::new().map_err(|e| e.to_string())?;
    let history_window = History::new().map_err(|e| e.to_string())?;
    let setup_window = Setup::new().map_err(|e| e.to_string())?;
    tray.set_planner(cfg.text("provider").into());
    tray.set_planner_name(planner.as_str().into());
    tray.set_mode(cfg.text("mode").into());
    tray.set_listen(cfg.text("live_listen").into());
    tray.set_talk_key(cfg.text("talk_key").into());
    tray.set_service(cfg.text("live_provider").into());
    tray.set_speak(cfg.flag("live_voice"));
    tray.set_at_login(system::starts_at_login());
    tray.set_ask_key(cfg.text("ask_key").to_uppercase().into());
    let app = Arc::new(App {
        window: window.as_weak(),
        bar: bar.as_weak(),
        tray: tray.as_weak(),
        overlay: OverlayUi::new(&overlay),
        history: history_window.as_weak(),
        setup: setup_window.as_weak(),
        ask_window: ask_window.as_weak(),
        confirm: confirm.as_weak(),
        record: Mutex::new(record::Record::default()),
        held: AtomicBool::new(false),
        recorder: Mutex::new(Recorder::default()),
        session: Mutex::new(Vec::new()),
        cfg: Mutex::new(cfg),
        pretend,
        live: Mutex::new(None),
        stopper: Mutex::new(None),
        answer: Mutex::new(None),
        last_front: Mutex::new(None),
    });
    let handler = app.clone();
    ask_window.on_send(move |text| {
        handler.ask_done();
        handler.submit(text.to_string());
    });
    let handler = app.clone();
    ask_window.on_closed(move || handler.ask_done());
    let handler = app.clone();
    tray.on_ask(move || handler.ask_box());
    let handler = app.clone();
    window.on_stop(move || handler.stop());
    let handler = app.clone();
    bar.on_stop(move || handler.stop());
    let handler = app.clone();
    bar.on_off(move || handler.live_switch(false));
    let handler = app.clone();
    confirm.on_answered(move |yes| {
        if let Some(answer) = handler.answer.lock().unwrap().take() {
            let _ = answer.send(yes);
        }
    });

    let handler = app.clone();
    tray.on_show_setup(move || handler.show_setup());
    let handler = app.clone();
    setup_window.on_save_key(move |key| handler.save_key(key.to_string()));
    let handler = app.clone();
    setup_window.on_check_again(move || handler.show_setup());
    setup_window.on_open_settings(|name| {
        #[cfg(target_os = "macos")]
        updraft_macos::open_privacy(name.as_str());
        #[cfg(not(target_os = "macos"))]
        let _ = name;
    });
    let handler = app.clone();
    setup_window.on_pick_service(move |service| {
        handler.choose("live_provider", service.as_str());
        handler.show_setup();
    });
    let handler = app.clone();
    setup_window.on_pick_planner(move |spec| {
        handler.choose("provider", spec.as_str());
        handler.show_setup();
    });
    setup_window.on_restart(|| {
        if system::restart() {
            let _ = slint::quit_event_loop();
        }
    });
    let handler = app.clone();
    setup_window.on_closed(move || {
        let _ = handler.setup.upgrade_in_event_loop(|window| drop(window.hide()));
    });
    let moved = setup_window.as_weak();
    setup_window.on_drag(move |dx, dy| {
        if let Some(window) = moved.upgrade() {
            let native = window.window();
            let at = native.position().to_logical(native.scale_factor());
            native.set_position(slint::LogicalPosition::new(at.x + dx, at.y + dy));
        }
    });
    // "Finish and turn Live on": keep the model name, mark setup as done, and start Live.
    let handler = app.clone();
    setup_window.on_done(move |model| {
        {
            let mut cfg = handler.cfg.lock().unwrap();
            cfg.set("live_model", serde_json::json!(model.trim()));
            cfg.set("setup_done", serde_json::json!(true));
            let _ = config::save(&cfg);
        }
        let _ = handler.setup.upgrade_in_event_loop(|window| drop(window.hide()));
        if handler.live.lock().unwrap().is_none() {
            handler.live_switch(true);
        }
    });
    let handler = app.clone();
    window.on_show_history(move || handler.show_history());
    let handler = app.clone();
    tray.on_show_history(move || handler.show_history());
    let new_session = {
        let handler = app.clone();
        move || {
            handler.recorder.lock().unwrap().new_session();
            handler.session.lock().unwrap().clear();
            handler.push("note", "New session: earlier requests are forgotten.");
        }
    };
    window.on_new_session(new_session.clone());
    tray.on_new_session(new_session);
    let moved = window.as_weak();
    window.on_drag(move |dx, dy| {
        if let Some(window) = moved.upgrade() {
            let native = window.window();
            let at = native.position().to_logical(native.scale_factor());
            native.set_position(slint::LogicalPosition::new(at.x + dx, at.y + dy));
        }
    });
    let sized = window.as_weak();
    window.on_wants_height(move |height| {
        if let Some(window) = sized.upgrade() {
            window.window().set_size(slint::LogicalSize::new(470.0, height.max(40.0)));
        }
    });
    let handler = app.clone();
    history_window.on_search(move |query| handler.fill_history(query.to_string(), false));
    let handler = app.clone();
    history_window.on_refresh(move || handler.show_history());
    let handler = app.clone();
    history_window.on_closed(move || {
        let _ = handler.history.upgrade_in_event_loop(|window| drop(window.hide()));
    });
    let handler = app.clone();
    history_window.on_clear_all(move || {
        let _ = std::fs::remove_file(history::path());
        handler.show_history();
    });
    let handler = app.clone();
    tray.on_show_panel(move || {
        let stay = handler.cfg.lock().unwrap().number("panel_seconds").max(1) as f64;
        let empty = handler.record.lock().unwrap().lines.is_empty();
        if empty {
            // nothing asked since the start: bring back the last request the history holds
            match history::load(&history::path()).last() {
                Some(last) => {
                    let list = |name: &str| last[name].as_array().map(|items| items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect::<Vec<_>>()).unwrap_or_default();
                    handler.feed("you", &format!("[{}] {}", last["mode"].as_str().unwrap_or_default(), last["request"].as_str().unwrap_or_default()));
                    for step in list("steps") {
                        handler.feed("step", &step);
                    }
                    for said in list("said") {
                        handler.feed("say", &said);
                    }
                    let state = if last["ok"].as_bool().unwrap_or(false) { "ok" } else { "stopped" };
                    handler.feed("result", &format!("{state}: {}", last["summary"].as_str().unwrap_or_default()));
                }
                None => {
                    let zh = handler.cfg.lock().unwrap().text("language") == "zh";
                    handler.overlay.capsule("paused", if zh { "还没有请求：按住说话键，或按 F9 输入" } else { "No request yet: hold the talk key, or press F9 to type" });
                }
            }
            return;
        }
        handler.record.lock().unwrap().recall(Instant::now(), stay);
        handler.show_record();
    });
    let handler = app.clone();
    tray.on_toggle_live(move || {
        let on = handler.live.lock().unwrap().is_none();
        handler.live_switch(on);
    });
    let handler = app.clone();
    tray.on_pick_planner(move |spec| handler.choose("provider", spec.as_str()));
    let handler = app.clone();
    tray.on_pick_listen(move |how| handler.choose("live_listen", how.as_str()));
    let handler = app.clone();
    tray.on_pick_service(move |service| handler.choose("live_provider", service.as_str()));
    let handler = app.clone();
    tray.on_toggle_speak(move || {
        let mut cfg = handler.cfg.lock().unwrap();
        let speak = !cfg.flag("live_voice");
        cfg.set("live_voice", serde_json::json!(speak));
        let _ = config::save(&cfg);
        drop(cfg);
        let _ = handler.tray.upgrade_in_event_loop(move |tray| tray.set_speak(speak));
        if handler.live.lock().unwrap().is_some() {
            handler.push("note", "This applies to Live the next time it is switched on.");
        }
    });
    let handler = app.clone();
    tray.on_pick_language(move |code| handler.choose("language", code.as_str()));
    app.apply_language();
    let handler = app.clone();
    tray.on_toggle_at_login(move || {
        let on = !system::starts_at_login();
        if let Err(why) = system::set_start_at_login(on) {
            handler.push("error", &format!("Start at login could not be changed: {why}"));
        }
        let now = system::starts_at_login();
        let _ = handler.tray.upgrade_in_event_loop(move |tray| tray.set_at_login(now));
    });
    let handler = app.clone();
    tray.on_pick_mode(move |mode| handler.choose("mode", mode.as_str()));
    let handler = app.clone();
    tray.on_stop(move || handler.stop());
    tray.on_quit(|| drop(slint::quit_event_loop()));

    // what is in front now, before these windows take its place
    #[cfg(target_os = "macos")]
    {
        *app.last_front.lock().unwrap() = updraft_macos::MacDesktop::new().foreground().window;
    }
    if !pretend {
        watch_system(&app);
        // Without these nothing Updraft does can work: macOS asks, and System Settings opens on the page.
        #[cfg(target_os = "macos")]
        {
            let missing = updraft_macos::request_permissions();
            let (zh, mode, talk, ask) = {
                let cfg = app.cfg.lock().unwrap();
                (cfg.text("language") == "zh", cfg.text("mode").to_string(), cfg.text("talk_key").to_string(), cfg.text("ask_key").to_uppercase())
            };
            let (state, said) = if missing.is_empty() {
                let said = if zh {
                    format!("Updraft 已就绪（{planner}，{mode}）· 按住 {talk} 说话，{ask} 输入")
                } else {
                    format!("Updraft is ready ({planner}, {mode}) · hold {talk} to talk, {ask} to type")
                };
                ("done", said)
            } else {
                let names = missing.join(if zh { "、" } else { ", " });
                let said = if zh {
                    format!("还差系统权限：{names}。已为你打开“系统设置”，把 Updraft Rust 打开，然后退出并重新启动 Updraft。")
                } else {
                    format!("Still needs permission: {names}. System Settings is open for you: turn on Updraft Rust there, then quit Updraft and start it again.")
                };
                ("error", said)
            };
            let overlay = app.overlay.clone();
            slint::Timer::single_shot(Duration::from_millis(900), move || overlay.capsule(state, &said));
        }
    }
    // unasked, only for someone who has not been through setup and has no key for Live
    let first_run = !app.cfg.lock().unwrap().flag("setup_done") && config::get_key("openai").is_empty() && config::get_key("gemini").is_empty();
    if show_setup || (first_run && !pretend) {
        let later = app.clone();
        slint::Timer::single_shot(Duration::from_millis(600), move || later.show_setup());
    }
    if show_history {
        let later = app.clone();
        slint::Timer::single_shot(Duration::from_millis(2500), move || later.show_history());
    }
    if live {
        app.live_switch(true);
    }
    if let Some(text) = say {
        let first = app.clone();
        slint::Timer::single_shot(Duration::from_millis(400), move || first.submit(text));
    }
    // The floating windows are made once, off the screen, and from then on put up and taken down
    // without this program becoming the active one.
    let (wide, high) = overlay::screen();
    window.set_most(high - 300.0);
    overlay::prepare(&window, (wide - 470.0 - 18.0, 96.0), (470.0, 120.0), false);
    overlay::prepare(&bar, ((wide - 520.0) / 2.0, 44.0), (520.0, 46.0), false);
    overlay::prepare(&overlay, (0.0, 0.0), (wide, high - 1.0), true); // one short: not a full-screen app
    overlay::prepare(&ask_window, ((wide - 600.0) / 2.0, high * 0.26), (600.0, 132.0), false);
    overlay::prepare(&confirm, ((wide - 520.0) / 2.0, 110.0), (520.0, 196.0), false);
    // Slint puts a new window on the screen when its loop starts, which also makes this program the
    // active one: the windows are taken off again by `overlay::enforce` on every tick, and the
    // keyboard is given back to the program that had it.
    #[cfg(target_os = "macos")]
    if let Some(front) = *app.last_front.lock().unwrap() {
        for wait in [60, 800] {
            slint::Timer::single_shot(Duration::from_millis(wait), move || {
                overlay::enforce();
                updraft_macos::MacDesktop::new().bring_front(front);
            });
        }
    }
    if let Some(list) = menu_test {
        let tray = app.tray.clone();
        std::thread::spawn(move || {
            for entry in list.split(',').map(str::to_string) {
                std::thread::sleep(Duration::from_millis(2500));
                let _ = tray.upgrade_in_event_loop(move |tray| {
                    let (name, value) = entry.split_once(':').unwrap_or((&entry, ""));
                    let value = SharedString::from(value);
                    match name {
                        "ask" => tray.invoke_ask(),
                        "panel" => tray.invoke_show_panel(),
                        "live" => tray.invoke_toggle_live(),
                        "service" => tray.invoke_pick_service(value),
                        "speak" => tray.invoke_toggle_speak(),
                        "listen" => tray.invoke_pick_listen(value),
                        "planner" => tray.invoke_pick_planner(value),
                        "mode" => tray.invoke_pick_mode(value),
                        "history" => tray.invoke_show_history(),
                        "setup" => tray.invoke_show_setup(),
                        "new" => tray.invoke_new_session(),
                        "language" => tray.invoke_pick_language(value),
                        "stop" => tray.invoke_stop(),
                        "quit" => tray.invoke_quit(),
                        _ => eprintln!("menu: no entry called {name}"),
                    }
                    eprintln!(
                        "menu: {entry} -> live={} service={} speak={} listen={} planner={} model={} mode={}",
                        tray.get_live_on(), tray.get_service(), tray.get_speak(), tray.get_listen(), tray.get_planner(), tray.get_planner_name(), tray.get_mode()
                    );
                });
            }
        });
    }
    let ticking = app.clone();
    let ticker = slint::Timer::default();
    ticker.start(slint::TimerMode::Repeated, Duration::from_millis(100), move || ticking.tick());
    slint::run_event_loop_until_quit().map_err(|e| e.to_string())?;
    if let Some(live) = app.live.lock().unwrap().take() {
        live.stop();
    }
    Ok(())
}
