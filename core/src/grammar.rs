//! The command lines a model writes, one action per line.
//!
//! ```text
//! click X Y [left|right|middle] [double]      click #N [right] [double]
//! move X Y                                    drag X1 Y1 X2 Y2
//! scroll X Y up|down|left|right [N]           scroll up|down [N]
//! type "text"                                 type #N "text"
//! key ctrl+s                                  wait MS
//! open "notepad" | open "https://..."         ask "question for the user"
//! say "short reply"                           done "summary"
//! point X Y "label" | point #N "label"        box X Y W H ["label"]
//! arrow X1 Y1 X2 Y2                           clear
//! ```
//!
//! Coordinates are pixels of the screenshot the model was shown. #N is an element from the
//! element list sent with that screenshot.

use std::sync::LazyLock;

use regex::Regex;

use crate::{is_space, py_repr, strip, words};

pub const ACTING: [&str; 7] = ["click", "move", "drag", "scroll", "type", "key", "open"];
pub const GUIDE: [&str; 8] = ["point", "box", "arrow", "clear", "say", "done", "wait", "ask"];
pub const MODIFIERS: [&str; 4] = ["ctrl", "shift", "alt", "win"];
const TEXT_VERBS: [&str; 5] = ["type", "say", "done", "ask", "open"];
const NAMED_KEYS: [&str; 18] = [
    "enter", "esc", "tab", "space", "backspace", "delete", "insert", "home", "end", "pageup", "pagedown", "up",
    "down", "left", "right", "printscreen", "capslock", "apps",
];

pub fn is_verb(word: &str) -> bool {
    ACTING.contains(&word) || GUIDE.contains(&word)
}

fn key_alias(key: &str) -> &str {
    match key {
        "control" | "ctl" => "ctrl",
        "return" => "enter",
        "escape" => "esc",
        "windows" | "super" | "cmd" | "command" => "win",
        "option" => "alt",
        "del" => "delete",
        "ins" => "insert",
        "pgup" => "pageup",
        "pgdn" | "pagedn" => "pagedown",
        "spacebar" => "space",
        "plus" => "+",
        "minus" => "-",
        "equals" => "=",
        "back" => "backspace",
        other => other,
    }
}

fn named_key(key: &str) -> bool {
    if NAMED_KEYS.contains(&key) {
        return true;
    }
    // f1 to f24, written exactly so
    key.strip_prefix('f')
        .filter(|n| !n.starts_with('0') && n.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=24).contains(&n))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError(pub String);

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ParseError {}

fn err<T>(message: String) -> Result<T, ParseError> {
    Err(ParseError(message))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    pub verb: String,
    pub x: Option<i64>,
    pub y: Option<i64>,
    pub x2: Option<i64>,
    pub y2: Option<i64>,
    pub element: Option<u64>,
    pub text: String,
    pub button: String,
    pub double: bool,
    pub direction: String,
    pub amount: i64,
    pub keys: Vec<String>,
    pub ms: i64,
    pub raw: String,
}

impl Action {
    pub fn new(verb: &str, raw: &str) -> Self {
        Action {
            verb: verb.to_string(),
            x: None,
            y: None,
            x2: None,
            y2: None,
            element: None,
            text: String::new(),
            button: "left".to_string(),
            double: false,
            direction: String::new(),
            amount: 3,
            keys: Vec::new(),
            ms: 0,
            raw: raw.to_string(),
        }
    }

    /// Does this line touch the computer (as opposed to explaining, pointing or waiting)?
    pub fn acts(&self) -> bool {
        ACTING.contains(&self.verb.as_str())
    }
}

/// Text of a quoted argument. `\n`, `\t`, `\"` and `\\` are escapes inside double quotes.
fn unquote(s: &str) -> String {
    let s = strip(s);
    let mut chars = s.chars();
    let (Some(first), Some(last)) = (chars.next(), chars.next_back()) else {
        return s.to_string();
    };
    if first != last || (first != '"' && first != '\'') {
        return s.to_string();
    }
    let body = chars.as_str();
    if first == '\'' {
        return body.to_string();
    }
    let mut out = String::with_capacity(body.len());
    let mut it = body.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.peek() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                _ => {
                    out.push(c);
                    continue;
                }
            }
            it.next();
        } else {
            out.push(c);
        }
    }
    out
}

/// A number as the model wrote it ("120", "120.6", "120,"), rounded half to even as Python does.
/// Unlike Python, a value too large for 64 bits is an error rather than a huge integer.
fn int(tok: &str) -> Result<i64, ParseError> {
    let bad = || ParseError(format!("expected a number, got {}", py_repr(tok)));
    let text = tok.trim_end_matches(',');
    let text = if text.contains('_') {
        // Python allows 1_000: single underscores between digits
        let b = text.as_bytes();
        let fine = b.iter().enumerate().all(|(i, &c)| {
            c != b'_' || (i > 0 && i + 1 < b.len() && b[i - 1].is_ascii_digit() && b[i + 1].is_ascii_digit())
        });
        if !fine {
            return Err(bad());
        }
        text.replace('_', "")
    } else {
        text.to_string()
    };
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit() || b"+-.eEinfatyINFATY".contains(&b)) {
        return Err(bad());
    }
    let value: f64 = text.parse().map_err(|_| bad())?;
    if !value.is_finite() || value.abs() >= 9.2e18 {
        return Err(bad());
    }
    Ok(value.round_ties_even() as i64)
}

static ELEMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#([0-9]+)$").unwrap());
static ELEMENT_PREFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#([0-9]+)[\s\x1c-\x1f]*").unwrap());
static BULLET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:[-*•]|\d+[.)])[\s\x1c-\x1f]+").unwrap());
static POSITION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^-?[\d.]+,?$").unwrap());

/// `#12` is element 12. Only ASCII digits count (Python also takes other scripts' digits).
fn element(tok: &str) -> Option<u64> {
    ELEMENT.captures(tok).map(|m| m[1].parse().unwrap_or(u64::MAX))
}

/// 'Ctrl+Shift+T' -> ["ctrl", "shift", "t"]. Modifiers first, one key last.
pub fn parse_keys(combo: &str) -> Result<Vec<String>, ParseError> {
    let combo = strip(combo).to_lowercase();
    if combo.is_empty() {
        return err("empty key".into());
    }
    let mut parts: Vec<String> = Vec::new();
    if combo == "+" {
        parts.push("+".into());
    } else {
        // split at every '+' that has a character after it, so "ctrl++" is ctrl and +
        let chars: Vec<char> = combo.chars().collect();
        let mut current = String::new();
        for (i, &c) in chars.iter().enumerate() {
            if c == '+' && chars.get(i + 1).is_some_and(|&next| next != '\n') {
                parts.push(std::mem::take(&mut current));
            } else {
                current.push(c);
            }
        }
        parts.push(current);
        parts.retain(|p| !p.is_empty());
    }
    let keys: Vec<String> = parts.iter().map(|p| key_alias(strip(p)).to_string()).collect();
    let rest: Vec<&String> = keys.iter().filter(|k| !MODIFIERS.contains(&k.as_str())).collect();
    if rest.len() > 1 {
        return err(format!("more than one non-modifier key in {}", py_repr(&combo)));
    }
    for k in &rest {
        if !named_key(k) && k.chars().count() != 1 {
            return err(format!("unknown key {}", py_repr(k)));
        }
    }
    let mut ordered: Vec<String> =
        MODIFIERS.iter().filter(|m| keys.iter().any(|k| k == *m)).map(|m| m.to_string()).collect();
    ordered.extend(rest.into_iter().cloned());
    if ordered.is_empty() {
        return err("empty key".into());
    }
    Ok(ordered)
}

/// Shell-style words: quotes group, a backslash escapes. The rules of Python's `shlex` in POSIX
/// mode with `whitespace_split`, no comments.
fn split(line: &str) -> Result<Vec<String>, ParseError> {
    #[derive(PartialEq, Clone, Copy)]
    enum State {
        Space,
        Word,
        Quote(char),
        Escape,
    }
    let mut out = Vec::new();
    let mut token: Option<String> = None;
    let mut state = State::Space;
    let mut back = State::Word; // where an escape returns to
    let blank = |c: char| matches!(c, ' ' | '\t' | '\r' | '\n');
    for c in line.chars() {
        match state {
            State::Space | State::Word => {
                if blank(c) {
                    if state == State::Word {
                        out.extend(token.take());
                        state = State::Space;
                    }
                } else if c == '\\' {
                    back = State::Word;
                    state = State::Escape;
                } else if c == '"' || c == '\'' {
                    token.get_or_insert_with(String::new);
                    state = State::Quote(c);
                } else {
                    token.get_or_insert_with(String::new).push(c);
                    state = State::Word;
                }
            }
            State::Quote(q) => {
                if c == q {
                    state = State::Word;
                } else if c == '\\' && q == '"' {
                    back = state;
                    state = State::Escape;
                } else {
                    token.get_or_insert_with(String::new).push(c);
                }
            }
            State::Escape => {
                let t = token.get_or_insert_with(String::new);
                if let State::Quote(q) = back {
                    if c != '\\' && c != q {
                        t.push('\\');
                    }
                }
                t.push(c);
                state = back;
            }
        }
    }
    match state {
        State::Quote(_) => err("bad quoting: No closing quotation".into()),
        State::Escape => err("bad quoting: No escaped character".into()),
        _ => {
            out.extend(token);
            Ok(out)
        }
    }
}

/// Parse one line. `Ok(None)` for blank lines, prose and code fences.
pub fn parse_line(line: &str) -> Result<Option<Action>, ParseError> {
    let raw = strip(line);
    let raw = BULLET.replace(raw, "");
    let raw = strip(strip(&raw).trim_matches('`'));
    if raw.is_empty() {
        return Ok(None);
    }
    let first = raw.split(is_space).next().unwrap_or("");
    let head = first.to_lowercase();
    if !is_verb(&head) {
        return Ok(None);
    }
    let head = head.as_str();
    let mut a = Action::new(head, raw);

    // `type` and `say` keep their text verbatim when it is quoted
    if TEXT_VERBS.contains(&head) {
        let mut rest = strip(&raw[first.len()..]);
        if head == "type" {
            if let Some(m) = ELEMENT_PREFIX.captures(rest) {
                a.element = Some(m[1].parse().unwrap_or(u64::MAX));
                rest = &rest[m[0].len()..];
            }
        }
        let quoted = {
            let mut c = rest.chars();
            match (c.next(), c.next_back()) {
                (Some(f), Some(l)) => f == l && (f == '"' || f == '\''),
                _ => false,
            }
        };
        let needs_quotes = matches!(head, "type" | "open" | "ask");
        if needs_quotes && !quoted {
            // unquoted text after these verbs is prose ("Open the file menu"), not a command
            return err(format!("{head}: put the text in double quotes"));
        }
        a.text = unquote(rest);
        if a.text.is_empty() && needs_quotes {
            return err(format!("{head}: empty text"));
        }
        return Ok(Some(a));
    }

    let toks: Vec<String> = match split(raw) {
        Ok(t) => t,
        Err(_) => words(raw).into_iter().map(String::from).collect(),
    };
    let args: Vec<&str> = toks.iter().skip(1).map(String::as_str).collect();
    let need = |n: usize| -> Result<(), ParseError> {
        if args.len() < n {
            return err(format!("{head}: expected at least {n} argument(s)"));
        }
        Ok(())
    };

    match head {
        "click" => {
            need(1)?;
            let rest = if let Some(el) = element(args[0]) {
                a.element = Some(el);
                &args[1..]
            } else {
                need(2)?;
                a.x = Some(int(args[0])?);
                a.y = Some(int(args[1])?);
                &args[2..]
            };
            for r in rest {
                let r = r.to_lowercase();
                match r.as_str() {
                    "left" | "right" | "middle" => a.button = r,
                    "double" | "x2" => a.double = true,
                    _ => return err(format!("click: unknown option {}", py_repr(&r))),
                }
            }
        }
        "move" => {
            need(2)?;
            a.x = Some(int(args[0])?);
            a.y = Some(int(args[1])?);
        }
        "drag" | "arrow" => {
            need(4)?;
            a.x = Some(int(args[0])?);
            a.y = Some(int(args[1])?);
            a.x2 = Some(int(args[2])?);
            a.y2 = Some(int(args[3])?);
        }
        "scroll" => {
            need(1)?;
            let mut rest = &args[..];
            if args.len() >= 3 && POSITION.is_match(args[0]) {
                a.x = Some(int(args[0])?);
                a.y = Some(int(args[1])?);
                rest = &args[2..];
            }
            let direction = rest.first().map(|d| d.to_lowercase()).unwrap_or_default();
            if !matches!(direction.as_str(), "up" | "down" | "left" | "right") {
                return err("scroll: direction must be up, down, left or right".into());
            }
            a.direction = direction;
            if rest.len() > 1 {
                a.amount = int(rest[1])?.clamp(1, 50);
            }
        }
        "key" => {
            need(1)?;
            a.keys = if args.len() > 1 { parse_keys(&args.join("+"))? } else { parse_keys(args[0])? };
        }
        "wait" => {
            need(1)?;
            a.ms = int(args[0])?.clamp(0, 10000);
        }
        "point" => {
            need(1)?;
            if let Some(el) = element(args[0]) {
                a.element = Some(el);
                a.text = args[1..].join(" ");
            } else {
                need(2)?;
                a.x = Some(int(args[0])?);
                a.y = Some(int(args[1])?);
                a.text = args[2..].join(" ");
            }
        }
        "box" => {
            need(4)?;
            a.x = Some(int(args[0])?);
            a.y = Some(int(args[1])?);
            a.x2 = Some(int(args[2])?); // x2, y2 hold W, H
            a.y2 = Some(int(args[3])?);
            a.text = args[4..].join(" ");
        }
        _ => {} // clear
    }
    Ok(Some(a))
}

/// Turns streamed text chunks into complete lines.
#[derive(Default)]
pub struct LineSplitter {
    buf: String,
}

impl LineSplitter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn feed(&mut self, chunk: &str) -> Vec<String> {
        self.buf.push_str(chunk);
        let mut lines: Vec<String> = self.buf.split('\n').map(String::from).collect();
        self.buf = lines.pop().unwrap_or_default();
        lines
    }

    pub fn flush(&mut self) -> Vec<String> {
        let rest = std::mem::take(&mut self.buf);
        if strip(&rest).is_empty() {
            Vec::new()
        } else {
            vec![rest]
        }
    }
}
