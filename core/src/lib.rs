//! Updraft's core, in Rust: the lines a model writes (`grammar`) and the gate every line passes (`safety`).
//!
//! Each part is a port of the Python module of the same name and is checked against it case by
//! case (`rust/parity.py`). Where the two differ on purpose, the function's comment says so.

pub mod agent;
pub mod config;
pub mod decide;
pub mod desktop;
pub mod frame;
pub mod grammar;
pub mod history;
pub mod instant;
pub mod live;
pub mod mcp;
pub mod providers;
pub mod safety;
pub mod setup;
pub mod wire;

/// Python's `round`: to the nearest whole number, halves to the even one.
pub(crate) fn round_half_even(x: f64) -> i64 {
    let nearest = x.round();
    if (x - x.trunc()).abs() == 0.5 {
        (2.0 * (x / 2.0).round()) as i64
    } else {
        nearest as i64
    }
}

/// Python's idea of white space (`str.strip`, `str.split`, `\s`): Unicode white space plus the four
/// separator controls 0x1C to 0x1F, which Rust's `char::is_whitespace` leaves out.
pub(crate) fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

pub(crate) fn strip(s: &str) -> &str {
    s.trim_matches(is_space)
}

pub(crate) fn words(s: &str) -> Vec<&str> {
    s.split(is_space).filter(|w| !w.is_empty()).collect()
}

/// The first `n` characters (not bytes), as Python's `s[:n]`.
pub(crate) fn first_chars(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// A string the way Python's `repr` shows it, for messages that must read the same in both versions.
pub fn py_repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}
