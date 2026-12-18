//! The history: every request with its steps, replies and result, kept on this computer in
//! `history.jsonl` in Updraft's folder. The Python version reads and writes the same file.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::config;
use crate::safety::scrub;

pub fn path() -> PathBuf {
    config::home().join("history.jsonl")
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// Collects one request's events and appends the finished record to the file.
pub struct Recorder {
    file: PathBuf,
    /// Changes when a new session starts.
    pub session: i64,
    current: Option<Value>,
}

impl Default for Recorder {
    fn default() -> Self {
        Recorder::new(path())
    }
}

impl Recorder {
    pub fn new(file: PathBuf) -> Recorder {
        Recorder { file, session: now() as i64, current: None }
    }

    pub fn new_session(&mut self) {
        self.session = now() as i64;
    }

    /// Take one event. True when it finished a record and the record was written.
    pub fn event(&mut self, kind: &str, text: &str) -> bool {
        let text = scrub(&text.split_whitespace().collect::<Vec<_>>().join(" "));
        if kind == "you" {
            let (mode, request) = match text.strip_prefix('[').and_then(|rest| rest.split_once(']')) {
                Some((mode, request)) => (mode.to_string(), request.trim().to_string()),
                None => (String::new(), text),
            };
            self.current = Some(json!({"t": now(), "session": self.session, "mode": mode, "request": request,
                                       "steps": [], "said": [], "ok": null, "summary": "", "seconds": 0.0}));
            return false;
        }
        let Some(current) = self.current.as_mut() else {
            return false;
        };
        match kind {
            "step" | "say" => {
                let list = if kind == "step" { "steps" } else { "said" };
                if let Some(items) = current[list].as_array_mut() {
                    items.push(json!(text));
                }
                false
            }
            "result" => {
                let mut record = self.current.take().unwrap_or_default();
                record["ok"] = json!(text.starts_with("ok"));
                record["summary"] = json!(text.split_once(": ").map_or(text.as_str(), |(_, rest)| rest));
                let took = now() - record["t"].as_f64().unwrap_or(0.0);
                record["seconds"] = json!((took * 10.0).round() / 10.0);
                append(&self.file, &record).is_ok()
            }
            _ => false,
        }
    }
}

fn append(file: &Path, record: &Value) -> std::io::Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut out = std::fs::OpenOptions::new().create(true).append(true).open(file)?;
    writeln!(out, "{record}")
}

/// Every record in the file, oldest first. Lines that are not records are skipped.
pub fn load(file: &Path) -> Vec<Value> {
    let Ok(text) = std::fs::read_to_string(file) else {
        return Vec::new();
    };
    text.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()).filter(|r| r.is_object() && r.get("request").is_some()).collect()
}

/// "just now", "5 min ago", "3 h ago", "2 d ago".
pub fn ago(then: f64) -> String {
    let seconds = (now() - then).max(0.0) as i64;
    match seconds {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", seconds / 60),
        3600..=86_399 => format!("{} h ago", seconds / 3600),
        _ => format!("{} d ago", seconds / 86_400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_becomes_one_record_and_keys_are_scrubbed() {
        let file = std::env::temp_dir().join(format!("updraft-history-{}.jsonl", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let mut recorder = Recorder::new(file.clone());
        assert!(!recorder.event("step", "before any request: dropped"));
        recorder.event("you", "[drive] open   Notes");
        recorder.event("step", "open \"notes\" -> opened Notes");
        recorder.event("say", "the key is sk-abcdefghijklmnopqrstuvwxyz0123456789");
        assert!(recorder.event("result", "ok: opened Notes"));
        std::fs::OpenOptions::new().append(true).open(&file).unwrap().write_all(b"not a record\n").unwrap();
        let records = load(&file);
        let _ = std::fs::remove_file(&file);
        assert_eq!(records.len(), 1);
        let r = &records[0];
        assert_eq!((r["mode"].as_str(), r["request"].as_str()), (Some("drive"), Some("open Notes")));
        assert_eq!((r["ok"].as_bool(), r["summary"].as_str()), (Some(true), Some("opened Notes")));
        assert_eq!(r["steps"].as_array().map(Vec::len), Some(1));
        assert!(!r["said"][0].as_str().unwrap().contains("abcdefghijklmnop"));
    }
}
