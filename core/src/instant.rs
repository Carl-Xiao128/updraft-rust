//! Requests that need no model: matched here, answered in about a millisecond. They return ordinary
//! command lines, so they pass the same safety gate and mode as everything a model writes.
//! A port of `updraft/instant.py`.

use std::sync::LazyLock;

use regex::Regex;

use crate::grammar::parse_keys;
use crate::{is_space, strip, words};

const FIXED: [(&str, &str); 35] = [
    ("next tab", "key ctrl+tab"),
    ("previous tab", "key ctrl+shift+tab"),
    ("prev tab", "key ctrl+shift+tab"),
    ("new tab", "key ctrl+t"),
    ("reopen tab", "key ctrl+shift+t"),
    ("zoom in", "key ctrl+="),
    ("zoom out", "key ctrl+-"),
    ("reset zoom", "key ctrl+0"),
    ("go back", "key alt+left"),
    ("go forward", "key alt+right"),
    ("refresh", "key f5"),
    ("reload", "key f5"),
    ("undo", "key ctrl+z"),
    ("redo", "key ctrl+y"),
    ("copy", "key ctrl+c"),
    ("paste", "key ctrl+v"),
    ("cut", "key ctrl+x"),
    ("select all", "key ctrl+a"),
    ("save", "key ctrl+s"),
    ("find", "key ctrl+f"),
    ("show desktop", "key win+d"),
    ("switch window", "key alt+tab"),
    ("task view", "key win+tab"),
    ("page down", "key pagedown"),
    ("page up", "key pageup"),
    ("top", "key ctrl+home"),
    ("bottom", "key ctrl+end"),
    ("click", "click @pointer"),
    ("double click", "click @pointer double"),
    ("right click", "click @pointer right"),
    ("maximize", "key win+up"),
    ("minimize", "key win+down"),
    ("snap left", "key win+left"),
    ("snap right", "key win+right"),
    ("screenshot", "key win+shift+s"),
];

/// macOS: the same requests with the Mac's own shortcuts. An empty line: there is no key for it, ask the model.
const MAC: [(&str, &str); 27] = [
    ("new tab", "key cmd+t"),
    ("reopen tab", "key cmd+shift+t"),
    ("zoom in", "key cmd+="),
    ("zoom out", "key cmd+-"),
    ("reset zoom", "key cmd+0"),
    ("go back", "key cmd+["),
    ("go forward", "key cmd+]"),
    ("refresh", "key cmd+r"),
    ("reload", "key cmd+r"),
    ("undo", "key cmd+z"),
    ("redo", "key cmd+shift+z"),
    ("copy", "key cmd+c"),
    ("paste", "key cmd+v"),
    ("cut", "key cmd+x"),
    ("select all", "key cmd+a"),
    ("save", "key cmd+s"),
    ("find", "key cmd+f"),
    ("show desktop", "key f11"),
    ("switch window", "key cmd+tab"),
    ("task view", "key ctrl+up"),
    ("top", "key cmd+up"),
    ("bottom", "key cmd+down"),
    ("maximize", "key ctrl+cmd+f"),
    ("minimize", "key cmd+m"),
    ("snap left", ""),
    ("snap right", ""),
    ("screenshot", "key cmd+shift+4"),
];

/// The fixed requests for a system, with the line each one stands for.
pub fn fixed(mac: bool) -> Vec<(&'static str, &'static str)> {
    let mut all: Vec<(&str, &str)> = FIXED.to_vec();
    if mac {
        for (said, line) in MAC {
            match all.iter_mut().find(|(s, _)| *s == said) {
                Some(entry) => entry.1 = line,
                None => all.push((said, line)),
            }
        }
        all.retain(|(_, line)| !line.is_empty());
    }
    all
}

// Python's \s also takes the four separator controls.
static LEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:please|hey|ok|okay)[,\s\x1c-\x1f]+").unwrap());
static END_MARKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[.!?。！？]+$").unwrap());
static END_PLEASE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s\x1c-\x1f]+please$").unwrap());
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s\x1c-\x1f]+").unwrap());
static SCROLL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^scroll (up|down|left|right)(?: (a bit|a little|a lot|\d+|\w+))?(?: (?:times|pages?|lines?|notches))?$").unwrap()
});
static PRESS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:press|hit) (.+)$").unwrap());
static TASK_WORDS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(into|in the|on the|then|and (?:then|press|send|click))\b").unwrap());
static TASK_START: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:up|out|in|a|an|the|this|that|it|me|my|some|something|our|your)\b").unwrap());
static OPEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:open|launch|start|go to) (?:the |my )?(.+?)(?: app| folder| website)?$").unwrap());
static OPEN_TASK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(and|then|with|in|on|to|it|this|that|over|a|an|up)\b").unwrap());
static WEB_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\w-]+(?:\.[\w-]+)+(?:/\S*)?$").unwrap());

fn tidy(text: &str) -> String {
    let t = strip(text).to_lowercase();
    let t = LEAD.replace(&t, "");
    let t = END_MARKS.replace(&t, "");
    let t = END_PLEASE.replace(strip(&t), "");
    SPACES.replace_all(&t, " ").into_owned()
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// "ctrl plus t", "ctrl and t", "ctrl-shift" -> joined with "+". A hyphen joins only when a name of
/// two or more letters follows it, so "press -" still means the minus key.
fn join_keys(said: &str) -> String {
    let c: Vec<char> = said.chars().collect();
    let starts = |at: usize, word: &str| c[at..].iter().take(word.len()).collect::<String>() == word;
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        let mut j = i;
        while j < c.len() && is_space(c[j]) {
            j += 1;
        }
        let joiner = if j >= c.len() {
            0
        } else if c[j] == '+' {
            1
        } else if starts(j, "plus") {
            4
        } else if starts(j, "and") {
            3
        } else if c[j] == '-' && j + 2 < c.len() && is_word(c[j + 1]) && is_word(c[j + 2]) {
            1
        } else {
            0
        };
        if joiner == 0 {
            out.push(c[i]);
            i += 1;
            continue;
        }
        let mut k = j + joiner;
        while k < c.len() && is_space(c[k]) {
            k += 1;
        }
        out.push('+');
        i = k;
    }
    out
}

pub fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

struct LastScroll {
    direction: String,
    n: i64,
    at: f64,
}

/// Matches instant requests and remembers the last scroll, so "again" and "a little more" work.
pub struct Matcher {
    fixed: Vec<(&'static str, &'static str)>,
    last_scroll: Option<LastScroll>,
}

impl Default for Matcher {
    fn default() -> Self {
        Matcher::new(cfg!(target_os = "macos"))
    }
}

impl Matcher {
    pub fn new(mac: bool) -> Matcher {
        Matcher { fixed: fixed(mac), last_scroll: None }
    }

    /// Command lines for an instant request, or None to send it to the model. `now` is seconds on
    /// any steady clock. `click @pointer` means: at the mouse pointer; the agent fills it in.
    pub fn matches(&mut self, text: &str, now: f64) -> Option<Vec<String>> {
        let t = tidy(text);
        if t.is_empty() {
            return None;
        }
        if let Some((_, line)) = self.fixed.iter().find(|(said, _)| *said == t) {
            return Some(vec![line.to_string()]);
        }

        if let Some(m) = SCROLL.captures(&t) {
            let direction = &m[1];
            let n = match m.get(2).map(|g| g.as_str()) {
                None => 5,
                Some("a bit" | "a little") => 2,
                Some("a lot") => 15,
                // digits of other scripts go to the model here; Python reads them as numbers
                Some(amount) if amount.bytes().all(|b| b.is_ascii_digit()) => amount.parse::<i64>().unwrap_or(50).clamp(1, 50),
                Some("one" | "a" | "an") => 1,
                Some("two") => 2,
                Some("three") => 3,
                Some("four") => 4,
                Some("five") => 5,
                Some("ten") => 10,
                Some(_) => return None,
            };
            self.last_scroll = Some(LastScroll { direction: direction.to_string(), n, at: now });
            return Some(vec![format!("scroll {direction} {n}")]);
        }

        if ["again", "more", "a little more", "a bit more", "keep going"].contains(&t.as_str()) {
            let last = self.last_scroll.as_mut()?;
            if now != 0.0 && now - last.at > 15.0 {
                return None;
            }
            let n = if t.contains("little") || t.contains("bit") { (last.n / 2).max(1) } else { last.n };
            last.at = now;
            return Some(vec![format!("scroll {} {n}", last.direction)]);
        }

        if let Some(m) = PRESS.captures(&t) {
            let mut combo = join_keys(&m[1]);
            if !combo.contains('+') && combo.contains(' ') {
                combo = combo.replace(' ', "+");
            }
            return parse_keys(&combo).ok().map(|keys| vec![format!("key {}", keys.join("+"))]);
        }

        // "type ..." keeps the person's own capitals and spacing, so it reads the text as they wrote it
        let said: Vec<char> = strip(text).trim_end_matches('.').chars().collect();
        let is_type = said.len() > 5 && said[..4].iter().collect::<String>().to_lowercase() == "type" && said[4] == ' ';
        let rest: String = said.iter().skip(5).collect();
        if is_type && !rest.is_empty() {
            let mut body = strip(&rest).to_string();
            let chars: Vec<char> = body.chars().collect();
            if chars.len() >= 2 && chars[0] == chars[chars.len() - 1] && (chars[0] == '"' || chars[0] == '\'') {
                body = chars[1..chars.len() - 1].iter().collect();
            } else if TASK_WORDS.is_match(&body) || words(&body).len() > 5 || TASK_START.is_match(&body) {
                return None; // reads like a task ("type up a summary", "type hello into the search box")
            }
            if !body.is_empty() {
                return Some(vec![format!("type {}", quote(&body))]);
            }
        }

        if let Some(m) = OPEN.captures(&t) {
            let mut target = strip(&m[1]).to_string();
            if OPEN_TASK.is_match(&target) {
                return None;
            }
            if WEB_NAME.is_match(&target) {
                target = format!("https://{target}");
            }
            return Some(vec![format!("open {}", quote(&target))]);
        }
        None
    }
}
