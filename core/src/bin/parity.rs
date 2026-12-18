//! Answers cases for rust/parity.py: one JSON case per line in, one JSON answer per line out.

use std::io::{self, BufRead, Write};

use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

use updraft_core::agent::Agent;
use updraft_core::config::Settings;
use updraft_core::desktop::{describe, Element, FakeDesktop};
use updraft_core::frame::{resized_size, tier, Frame};
use updraft_core::grammar::{parse_keys, parse_line, Action, LineSplitter};
use updraft_core::instant::Matcher;
use updraft_core::{decide, live};
use updraft_core::providers::{system_prompt, Script};
use updraft_core::safety::{check, clean, scrub, went_wrong, Context};

fn elements(v: &Value) -> Vec<Element> {
    let int = |v: &Value| v.as_i64().unwrap_or(0);
    v.as_array()
        .map(|list| {
            list.iter()
                .map(|e| Element {
                    id: e["id"].as_u64().unwrap_or(0),
                    kind_name: e["type"].as_str().unwrap_or("").to_string(),
                    name: e["name"].as_str().unwrap_or("").to_string(),
                    left: int(&e["box"][0]),
                    top: int(&e["box"][1]),
                    right: int(&e["box"][2]),
                    bottom: int(&e["box"][3]),
                    password: e["password"].as_bool().unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// One whole run of the agent on the pretend desktop with a scripted model.
fn agent_run(case: &Value) -> Value {
    let text = |key: &str| case.get(key).and_then(Value::as_str).unwrap_or("").to_string();
    let desk = FakeDesktop::new(elements(&case["elements"])).with(|f| {
        f.process = text("process");
        f.title = text("title");
        f.focus_password = case["focus_password"].as_bool().unwrap_or(false);
        f.value_ok = case["value_ok"].as_bool().unwrap_or(true);
        f.user_moves_after = case["user_moves_after"].as_u64().map(|n| n as usize);
        if let Some(under) = case["under"].as_array() {
            f.under = (under[0].as_str().unwrap_or("").into(), under[1].as_str().unwrap_or("").into(), under[2].as_bool().unwrap_or(false));
        }
    });
    let state = desk.state.clone();
    let replies: Vec<&str> = case["replies"].as_array().map(|r| r.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    let mut script = Script::new(&replies);
    if let Some(who) = case["recipient"].as_str() {
        script = script.sent_to(who);
    }
    let prompts = script.prompts.clone();
    let mut agent = Agent::new(Settings::with(case["cfg"].clone()), Box::new(desk), Some(Box::new(script)));
    agent.waits = false;
    agent.history = case["history"]
        .as_array()
        .map(|h| h.iter().map(|qa| (qa[0].as_str().unwrap_or("").to_string(), qa[1].as_str().unwrap_or("").to_string())).collect())
        .unwrap_or_default();
    let asked = Arc::new(Mutex::new(Vec::<String>::new()));
    if let Some(yes) = case["confirm"].as_bool() {
        let asked = asked.clone();
        agent.confirm = Some(Box::new(move |q| {
            asked.lock().unwrap().push(q.to_string());
            yes
        }));
    }
    if let Some(yes) = case["consent"].as_bool() {
        agent.consent = Some(Box::new(move |_| yes));
    }
    let r = agent.run(&text("request"));
    let calls = state.lock().unwrap().calls.clone();
    let prompts = prompts.lock().unwrap().clone();
    let asked = asked.lock().unwrap().clone();
    json!({"ok": r.ok, "summary": r.summary, "stopped": r.stopped, "steps": r.steps, "said": r.said,
           "calls": calls, "prompts": prompts, "asked": asked})
}

fn action_json(a: &Action) -> Value {
    json!({"verb": a.verb, "x": a.x, "y": a.y, "x2": a.x2, "y2": a.y2, "element": a.element, "text": a.text,
           "button": a.button, "double": a.double, "direction": a.direction, "amount": a.amount, "keys": a.keys,
           "ms": a.ms, "raw": a.raw})
}

fn context(v: &Value) -> Context {
    let mut c = Context::default();
    let text = |key: &str, into: &mut String| {
        if let Some(s) = v.get(key).and_then(Value::as_str) {
            *into = s.to_string();
        }
    };
    text("mode", &mut c.mode);
    text("request", &mut c.request);
    text("target_name", &mut c.target_name);
    text("target_type", &mut c.target_type);
    text("focus_name", &mut c.focus_name);
    text("process", &mut c.process);
    text("window_title", &mut c.window_title);
    text("window_class", &mut c.window_class);
    text("confirm", &mut c.confirm);
    let flag = |key: &str, into: &mut bool| {
        if let Some(b) = v.get(key).and_then(Value::as_bool) {
            *into = b;
        }
    };
    flag("target_password", &mut c.target_password);
    flag("focus_password", &mut c.focus_password);
    flag("confirm_risky", &mut c.confirm_risky);
    c
}

fn answer(case: &Value) -> Value {
    let text = |key: &str| case.get(key).and_then(Value::as_str).unwrap_or("");
    match text("kind") {
        "parse" => match parse_line(text("line")) {
            Ok(Some(a)) => json!({"action": action_json(&a)}),
            Ok(None) => json!({"none": true}),
            Err(e) => json!({"error": e.0}),
        },
        "instant" => {
            let mut matcher = Matcher::new(case["mac"].as_bool().unwrap_or(true));
            let lines: Vec<Value> = case["said"]
                .as_array()
                .map(|said| said.iter().map(|s| json!(matcher.matches(s[0].as_str().unwrap_or(""), s[1].as_f64().unwrap_or(0.0)))).collect())
                .unwrap_or_default();
            json!({"lines": lines})
        }
        "resize" => {
            let (edge, tokens) = tier(text("tier"));
            let (w, h) = resized_size(case["w"].as_i64().unwrap_or(1), case["h"].as_i64().unwrap_or(1), edge, tokens);
            json!({"size": [w, h]})
        }
        "map" => {
            let frame = Frame::fake(case["w"].as_i64().unwrap_or(1), case["h"].as_i64().unwrap_or(1), text("tier"));
            let points: Vec<Value> = case["points"]
                .as_array()
                .map(|points| {
                    points
                        .iter()
                        .map(|p| {
                            let (x, y) = (p[0].as_i64().unwrap_or(0), p[1].as_i64().unwrap_or(0));
                            let (ix, iy) = frame.to_image(x, y);
                            let (sx, sy) = frame.to_screen(x as f64, y as f64);
                            json!([ix, iy, sx, sy, frame.contains_screen(x, y)])
                        })
                        .collect()
                })
                .unwrap_or_default();
            json!({"size": [frame.image_width, frame.image_height], "points": points})
        }
        "heard" => json!({"stop": live::is_stop(text("text")), "off": live::is_off(text("text"))}),
        "needs_look" => json!({"needs": live::needs_look(text("line"))}),
        "probability" => {
            let p = decide::probability(&case["reply"]);
            json!({"p": p, "verdict": decide::verdict(p)})
        }
        "live_setup" => {
            let cfg = Settings::with(case["cfg"].clone());
            let prompt = live::prompt(true, &cfg);
            let flag = |name: &str| case[name].as_bool().unwrap_or(false);
            let voice = match cfg.text("live_voice_name") {
                "" => "marin",
                voice => voice,
            };
            let session = live::session_update(&prompt, flag("speak"), voice, live::silence_ms(&cfg), flag("respond"), live::hearing_hint(&cfg), flag("close_mic"));
            json!({"words": live::spoken_words(&cfg), "session": session})
        }
        "live_event" => match live::read_event(&case["message"]) {
            None => json!({"event": null}),
            Some(live::Event::Speech(on)) => json!({"event": ["speech", on]}),
            Some(live::Event::Heard(said)) => json!({"event": ["heard", said]}),
            Some(live::Event::Reply(piece, done)) => json!({"event": ["reply", piece, done]}),
            Some(live::Event::Audio(sound)) => json!({"event": ["audio", sound]}),
            Some(live::Event::Call(id, name, arguments)) => json!({"event": ["call", id, name, arguments]}),
            Some(live::Event::Done(status, tokens_in, tokens_out)) => json!({"event": ["done", status, tokens_in, tokens_out]}),
            Some(live::Event::Error(code, message)) => json!({"event": ["error", code, message]}),
        },
        "describe" => json!({"text": describe(&elements(&case["elements"]), &Frame::fake(1920, 1080, "standard"))}),
        "system" => json!({"text": system_prompt(true)}),
        "agent" => agent_run(case),
        "keys" => match parse_keys(text("combo")) {
            Ok(keys) => json!({"keys": keys}),
            Err(e) => json!({"error": e.0}),
        },
        "check" => match parse_line(text("line")) {
            Ok(Some(a)) => {
                let v = check(&a, &context(&case["ctx"]));
                json!({"outcome": v.outcome.as_str(), "reason": v.reason, "routine": v.routine})
            }
            Ok(None) => json!({"none": true}),
            Err(e) => json!({"error": e.0}),
        },
        "scrub" => json!({"text": scrub(text("text"))}),
        "clean" => json!({"text": clean(text("text"), 80)}),
        "wrong" => json!({"wrong": went_wrong(text("text"))}),
        "stream" => {
            let mut splitter = LineSplitter::new();
            let mut lines: Vec<String> = Vec::new();
            for chunk in case["chunks"].as_array().into_iter().flatten() {
                lines.extend(splitter.feed(chunk.as_str().unwrap_or("")));
            }
            lines.extend(splitter.flush());
            json!({"lines": lines})
        }
        other => json!({"error": format!("unknown kind {other}")}),
    }
}

fn main() {
    let stdin = io::stdin();
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in stdin.lock().lines() {
        let line = line.expect("a line of input");
        let case: Value = serde_json::from_str(&line).expect("a JSON case");
        writeln!(out, "{}", answer(&case)).expect("write an answer");
    }
}
