//! What the record panel shows and when. A port of the panel in `updraft/overlay.qml`: it comes up
//! when the person starts talking or a request arrives, lists the request, each step and each
//! reply, and goes away a while after the request ends.

use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Line {
    /// you | step | say | result | note
    pub kind: &'static str,
    pub a: String,
    pub b: String,
    pub bad: bool,
    pub warn: bool,
}

/// At most this many steps are listed; older ones are counted in `hidden`.
const STEPS: usize = 9;
/// How long the panel stays when a request never reports its end.
const UNFINISHED: Duration = Duration::from_secs(240);
/// How long a note shown by itself stays.
const NOTE: Duration = Duration::from_secs(8);
/// How long the edge light stays after a request ends.
const AFTERGLOW: Duration = Duration::from_millis(1800);

#[derive(Default)]
pub struct Record {
    pub lines: Vec<Line>,
    pub hearing: bool,
    pub ended: bool,
    pub mode: String,
    pub hidden: usize,
    pub shown: bool,
    /// "" | hear | work | good | bad: the light along the screen's edges.
    pub glow: &'static str,
    started: Option<Instant>,
    finished: Option<Instant>,
    hide_at: Option<Instant>,
    glow_off_at: Option<Instant>,
}

pub fn went_wrong(outcome: &str) -> bool {
    let outcome = outcome.trim_start().to_lowercase();
    ["refused", "error", "failed", "not understood", "you said no", "stopped"].iter().any(|start| outcome.starts_with(start))
}

impl Record {
    /// Take one event: hear (the person started talking), you, step, say, result, cancel, or a
    /// note or error. `stay`: seconds the panel stays after a result.
    pub fn feed(&mut self, kind: &str, text: &str, now: Instant, stay: f64) {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if kind == "cancel" {
            (self.shown, self.hearing, self.glow) = (false, false, "");
            return;
        }
        if !matches!(kind, "hear" | "you" | "step" | "say" | "result") {
            // a note or an error: beside the request it belongs to, or by itself for a moment
            if !self.shown {
                *self = Record { ended: true, ..Record::default() };
            }
            self.lines.push(Line { kind: "note", a: text, bad: kind != "note", ..Line::default() });
            if self.ended {
                self.hide_at = Some(self.hide_at.unwrap_or(now).max(now + NOTE));
            }
            self.shown = true;
            return;
        }
        let fresh = kind == "hear" || (kind == "you" && !self.hearing);
        if fresh || self.ended {
            *self = Record { started: Some(now), ..Record::default() };
        }
        match kind {
            "hear" => (self.hearing, self.glow) = (true, "hear"),
            "you" => {
                self.hearing = false;
                let mut said = text.as_str();
                if let Some((mode, rest)) = said.strip_prefix('[').and_then(|s| s.split_once(']')) {
                    self.mode = mode.to_string();
                    said = rest.trim_start();
                }
                self.lines.push(Line { kind: "you", a: said.to_string(), ..Line::default() });
                (self.started, self.glow) = (Some(now), "work");
            }
            "step" => {
                let (command, outcome) = text.split_once(" -> ").unwrap_or((&text, ""));
                self.lines.push(Line { kind: "step", a: command.to_string(), b: outcome.to_string(), bad: went_wrong(outcome), warn: outcome.contains("dry run") });
                if self.lines.iter().filter(|line| line.kind == "step").count() > STEPS {
                    let oldest = self.lines.iter().position(|line| line.kind == "step").unwrap_or(0);
                    self.lines.remove(oldest);
                    self.hidden += 1;
                }
                self.glow = "work";
            }
            "say" => {
                self.lines.push(Line { kind: "say", a: text, ..Line::default() });
                self.glow = "work";
            }
            _ => {
                let ok = text.starts_with("ok");
                (self.hearing, self.ended, self.finished) = (false, true, Some(now));
                let summary = text.split_once(": ").map_or("", |(_, summary)| summary).to_string();
                self.lines.push(Line { kind: "result", a: summary, bad: !ok, ..Line::default() });
                self.glow = if ok { "good" } else { "bad" };
                self.glow_off_at = Some(now + AFTERGLOW);
            }
        }
        self.shown = true;
        self.hide_at = Some(now + if kind == "result" { Duration::from_secs_f64(stay.max(1.0)) } else { UNFINISHED });
    }

    /// Bring the last record back for a while, when there is one.
    pub fn recall(&mut self, now: Instant, stay: f64) {
        if !self.lines.is_empty() {
            (self.shown, self.hide_at) = (true, Some(now + Duration::from_secs_f64(stay.max(1.0))));
        }
    }

    /// Seconds since the request began, or how long it took once it has ended.
    pub fn seconds(&self, now: Instant) -> Option<f64> {
        let started = self.started?;
        Some(self.finished.filter(|_| self.ended).unwrap_or(now).saturating_duration_since(started).as_secs_f64())
    }

    /// Time passing: the panel's stay runs out, the light goes out. True when something changed.
    pub fn tick(&mut self, now: Instant) -> bool {
        let mut changed = false;
        if self.shown && self.hide_at.is_some_and(|at| now >= at) {
            (self.shown, self.hide_at, changed) = (false, None, true);
        }
        if self.glow_off_at.is_some_and(|at| now >= at) {
            (self.glow, self.glow_off_at, changed) = ("", None, true);
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn it_shows_when_talking_starts_and_goes_a_minute_after_the_result() {
        let (mut r, t) = (Record::default(), Instant::now());
        assert!(!r.shown);
        r.feed("hear", "", t, 60.0);
        assert!(r.shown && r.hearing && r.lines.is_empty() && r.glow == "hear");
        r.feed("you", "[live · drive] open Notes", t + secs(2), 60.0);
        assert_eq!((r.mode.as_str(), r.lines[0].a.as_str(), r.hearing), ("live · drive", "open Notes", false));
        r.feed("step", "open \"Notes\" -> opened Notes", t + secs(3), 60.0);
        r.feed("say", "Notes is open.", t + secs(4), 60.0);
        r.feed("result", "ok: Done", t + secs(5), 60.0);
        assert!(r.ended && r.glow == "good" && r.seconds(t + secs(50)) == Some(3.0));
        assert!(r.tick(t + secs(7)) && r.glow.is_empty() && r.shown); // the light goes first
        assert!(!r.tick(t + secs(64)) && r.shown);
        assert!(r.tick(t + secs(65)) && !r.shown);
        // the next request starts a clean list
        r.feed("you", "[dry-run] scroll down", t + secs(90), 60.0);
        assert!(r.shown && r.lines.len() == 1 && !r.ended);
    }

    #[test]
    fn steps_are_capped_failures_are_marked_and_cancel_hides() {
        let (mut r, t) = (Record::default(), Instant::now());
        r.feed("you", "do a lot", t, 60.0);
        for n in 0..12 {
            r.feed("step", &format!("click {n} 5 -> dry run, nothing pressed"), t, 60.0);
        }
        assert_eq!((r.lines.iter().filter(|l| l.kind == "step").count(), r.hidden), (9, 3));
        assert!(r.lines[1].warn && r.lines[1].a == "click 3 5");
        r.feed("step", "type \"x\" -> REFUSED: password field", t, 60.0);
        assert!(r.lines.last().unwrap().bad);
        r.feed("result", "error: a step did not go through: refused", t, 60.0);
        assert!(r.glow == "bad" && r.lines.last().unwrap().a.starts_with("a step did not"));
        // an unfinished request is not left up for ever, and "not for me" takes the panel down
        let mut r = Record::default();
        r.feed("hear", "", t, 60.0);
        assert!(!r.tick(t + secs(239)) && r.tick(t + secs(241)) && !r.shown);
        r.feed("hear", "", t, 60.0);
        r.feed("cancel", "", t, 60.0);
        assert!(!r.shown && r.glow.is_empty());
        // a note by itself shows for a moment
        let mut r = Record::default();
        r.feed("error", "Live needs a key", t, 60.0);
        assert!(r.shown && r.lines[0].bad && !r.tick(t + secs(7)) && r.tick(t + secs(9)) && !r.shown);
    }
}
