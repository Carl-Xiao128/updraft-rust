//! Answers cases for rust/parity.py: one JSON case per line in, one JSON answer per line out.

use std::io::{self, BufRead, Write};

use serde_json::{json, Value};
use updraft_core::grammar::{parse_keys, parse_line, Action, LineSplitter};
use updraft_core::safety::{check, clean, scrub, went_wrong, Context};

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
