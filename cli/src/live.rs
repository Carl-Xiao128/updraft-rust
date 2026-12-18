//! `updraft-rs live`: a Live session from the command line.

use std::io::BufRead;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use updraft_core::agent::Agent;
use updraft_core::config;
use updraft_core::desktop::{Desktop, FakeDesktop};
use updraft_core::live::RATE;
use updraft_core::safety::MODES;
use updraft_live::{Decider, Live, Options};

/// The sound of a WAV file, which must already be 16-bit mono at the rate the service hears.
fn wav_sound(file: &str) -> Result<Vec<u8>, String> {
    let bytes = std::fs::read(file).map_err(|e| format!("{file} could not be read: {e}"))?;
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(format!("{file} is not a WAV file"));
    }
    let (mut at, mut format) = (12, None);
    while at + 8 <= bytes.len() {
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        let body = &bytes[at + 8..(at + 8 + size).min(bytes.len())];
        match &bytes[at..at + 4] {
            b"fmt " if body.len() >= 16 => {
                let n = |i: usize| u16::from_le_bytes([body[i], body[i + 1]]);
                format = Some((n(0), n(2), u32::from_le_bytes(body[4..8].try_into().unwrap()), n(14)));
            }
            b"data" => {
                return match format {
                    Some((1, 1, RATE, 16)) => Ok(body.to_vec()),
                    other => Err(format!("{file} must be 16-bit mono PCM at {RATE} Hz (it is {other:?})")),
                };
            }
            _ => {}
        }
        at += 8 + size + size % 2;
    }
    Err(format!("{file} has no sound in it"))
}

pub fn live(args: &[String]) -> Result<bool, String> {
    let mut cfg = config::load();
    let (mut say, mut wav, mut agree, mut real) = (None, None, false, false);
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--mode" => {
                let mode = rest.next().ok_or("--mode needs a value")?;
                if !MODES.contains(&mode.as_str()) {
                    return Err(format!("--mode is one of: {}", MODES.join(", ")));
                }
                cfg.set("mode", serde_json::json!(mode));
            }
            "--say" => say = Some(rest.next().ok_or("--say needs the request in quotes")?.clone()),
            "--wav" => wav = Some(wav_sound(rest.next().ok_or("--wav needs a file")?)?),
            "--yes" => agree = true,
            "--service" => {
                let service = rest.next().filter(|s| ["openai", "gemini"].contains(&s.as_str())).ok_or("--service is openai or gemini")?;
                cfg.set("live_provider", serde_json::json!(service));
            }
            "--voice" => cfg.set("live_voice", serde_json::json!(true)),
            "--real" => real = true,
            other => return Err(format!("live has no option {other}")),
        }
    }
    let wire = updraft_live::Wire::for_settings(&cfg);
    let recipient = wire.recipient();
    let key = config::get_key(wire.key_name());
    if key.is_empty() {
        let name = config::key_env(wire.key_name()).unwrap_or_default();
        return Err(format!("Live with {recipient} needs a key: {name} in the environment or in ~/.updraft/.env"));
    }
    let scripted = say.is_some() || wav.is_some();
    let what = if scripted { "the screen" } else { "the microphone and the screen" };
    if !agree && !cfg.list("consent").iter().any(|who| who == recipient) && !crate::yes_or_no(&format!("Share {what} with {recipient} while Live is on?")) {
        return Err("not shared: Live was not started".into());
    }

    let desk: Box<dyn Desktop> = if real {
        println!("(this Mac's real screen: the mouse and keyboard move unless the mode is dry-run)");
        crate::real_desktop()?
    } else {
        println!("(pretend desktop: nothing is captured or pressed; the model gets a list of controls and no picture)");
        Box::new(FakeDesktop::new(crate::pretend_controls()))
    };
    println!("service: {recipient}   mode: {}   listening: {}", cfg.text("mode"), if cfg.text("live_listen") == "hold" { "while the talk key is held" } else { "always" });
    let planner = updraft_models::make(cfg.text("provider"), &cfg).ok(); // for jobs handed over with `task`
    let mut agent = Agent::new(cfg.clone(), desk, planner);
    agent.confirm = Some(Box::new(crate::yes_or_no));
    agent.consent = Some(Box::new(|_| true)); // agreed above, for this session
    let started = Instant::now();
    agent.on_event = Some(Box::new(move |kind, text| println!("{:6.2}s  {kind:6} {text}", started.elapsed().as_secs_f64())));

    let (ended, results) = channel::<String>();
    let ended = Mutex::new(ended);
    let on_event = Box::new(move |kind: &str, text: &str| {
        println!("{:6.2}s  {kind:6} {text}", started.elapsed().as_secs_f64());
        if kind == "result" || kind == "off" {
            let _ = ended.lock().unwrap().send(kind.to_string());
        }
    });
    let decider = Decider::for_settings(&cfg);
    let session = Arc::new(Live::start(&cfg, agent, Options { key, decider, on_event, microphone: !scripted, mac: cfg!(target_os = "macos") }));

    let until = Instant::now() + Duration::from_secs(20);
    while !session.connected() {
        if session.failed() || Instant::now() > until {
            session.stop();
            return Err("Live did not connect".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    println!("{:6.2}s  connected", started.elapsed().as_secs_f64());

    if scripted {
        if let Some(text) = &say {
            session.say_text(text);
        }
        if let Some(sound) = &wav {
            session.talk(true);
            for chunk in sound.chunks(RATE as usize * 2 / 10) {
                session.feed_audio(chunk.to_vec());
                std::thread::sleep(Duration::from_millis(100));
            }
            session.talk(false);
            for _ in 0..15 {
                session.feed_audio(vec![0; RATE as usize * 2 / 10]); // quiet, so the turn counts as finished
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        let outcome = results.recv_timeout(Duration::from_secs(120));
        // let a spoken answer finish before the session goes
        let finish_by = Instant::now() + Duration::from_secs(30);
        std::thread::sleep(Duration::from_millis(300));
        while session.speaking() && Instant::now() < finish_by {
            std::thread::sleep(Duration::from_millis(50));
        }
        session.stop();
        return outcome.map(|_| true).map_err(|_| "no answer came within two minutes".into());
    }

    #[cfg(target_os = "macos")]
    {
        use updraft_macos::keys;
        let talk_key = keys::key_code(cfg.text("talk_key")).unwrap_or(61);
        let (heard, last_escape) = (session.clone(), Mutex::new(None::<Instant>));
        let watching = keys::watch(move |code, down| {
            if code == talk_key {
                heard.talk(down);
            } else if code == keys::ESCAPE && down {
                // Esc twice: stop what is running
                let mut last = last_escape.lock().unwrap();
                if last.is_some_and(|at| at.elapsed() < Duration::from_millis(600)) {
                    heard.halt();
                    *last = None;
                } else {
                    *last = Some(Instant::now());
                }
            }
        });
        if watching {
            println!("hold {} to talk; Esc twice stops what is running", cfg.text("talk_key"));
        } else {
            println!("the talk key cannot be watched: allow this terminal under Privacy & Security > Input Monitoring");
        }
    }
    println!("type a request and press Enter, or `quit`");
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        match line.trim() {
            "" => {}
            "quit" | "exit" => break,
            text => session.say_text(text),
        }
        if session.failed() || results.try_iter().any(|kind| kind == "off") {
            break;
        }
    }
    session.stop();
    Ok(true)
}
