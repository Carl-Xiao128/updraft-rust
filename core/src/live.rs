//! Live mode, the parts that are pure: what is said to the realtime model, what its messages mean,
//! and which spoken sentences mean "stop" or "turn Live off". The session itself is in the
//! `updraft-live` crate.
//!
//! The model never touches the computer itself. `act` hands over the same command lines the
//! planner writes, and each line goes through the safety gate in the same mode as everything else.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Map, Value};

use crate::config::Settings;
use crate::desktop::{describe, Desktop, Element};
use crate::frame::Frame;
use crate::grammar::parse_line;
use crate::{safety, words};

/// What the service speaks and hears: 16-bit mono.
pub const RATE: u32 = 24_000;
pub const MODEL: &str = "gpt-realtime-2.1";
pub const RECIPIENT: &str = "OpenAI";
pub const MAX_LINES: usize = 12;
/// Every picture left in the conversation is paid for again on each reply.
pub const KEEP_IMAGES: usize = 2;
pub const ELEMENT_CHARS: usize = 6000;
/// Seconds the microphone stays open after the talk key comes up.
pub const KEY_TAIL: f64 = 0.25;
/// A fresh look when the person starts talking, at most this often (seconds).
pub const GLANCE_EVERY: f64 = 1.0;
pub const SILENCE_MS: i64 = 300;

pub fn address(model: &str) -> String {
    format!("wss://api.openai.com/v1/realtime?model={model}")
}

/// The instructions for the realtime model.
pub fn prompt(mac: bool, cfg: &Settings) -> String {
    let note = if mac { format!("\n{}", include_str!("system_note_macos.txt").trim_end_matches('\n')) } else { String::new() };
    include_str!("live_prompt.txt")
        .replace("{system}", if mac { "Mac" } else { "Windows PC" })
        .replace("{key}", if mac { "cmd" } else { "ctrl" })
        .replace("{note}", &note)
        + &words_note(cfg)
}

pub fn tools() -> Value {
    json!([
        {"type": "function", "name": "look",
         "description": "See the screen now: window in front, pointer, numbered controls, and a picture.",
         "parameters": {"type": "object", "properties": {}}},
        {"type": "function", "name": "act",
         "description": format!("Run Updraft command lines in order, at most {MAX_LINES}. Returns what each did and a fresh look."),
         "parameters": {"type": "object", "required": ["lines"],
                        "properties": {"lines": {"type": "array", "items": {"type": "string"}, "description": "One command per item."}}}},
        {"type": "function", "name": "check",
         "description": "Ask a fast verifier a yes/no question about the current screen.",
         "parameters": {"type": "object", "required": ["question"], "properties": {"question": {"type": "string"}}}},
        {"type": "function", "name": "task",
         "description": "Hand a long, many-step job to the planner, which works in the background.",
         "parameters": {"type": "object", "required": ["text"], "properties": {"text": {"type": "string"}}}},
    ])
}

// A whole utterance that means stop. "stop the timer" is a request, not this.
const STOP: [&str; 21] = [
    "stop", "stop it", "stop now", "stop that", "stop stop", "cancel", "cancel that", "cancel it", "abort", "halt", "never mind",
    "nevermind", "freeze", "停", "停止", "停下", "停下来", "别动", "取消", "算了", "住手",
];

static NOT_WORDS_KEEP_QUOTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\w\s']").unwrap());
static NOT_WORDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\w\s]").unwrap());
static POLITE_ENDS: LazyLock<Regex> = LazyLock::new(|| {
    let polite = r"(?:hey|ok|okay|please|updraft|请|麻烦)";
    Regex::new(&format!(r"^(?:{polite}\s*)+|(?:\s*{polite})+$")).unwrap()
});
static OFF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)^(?:(?:please|ok|okay|hey|updraft|now|请|麻烦|帮我|把|现在)\s*)*",
        r"(?:(?:turn|switch|shut)\s+(?:off|down)|exit|quit|end|leave|close|stop|关闭|关掉|关了|退出|停掉|结束|停止)\s*",
        r"(?:the\s+|this\s+|这个|那个)?\s*(?:live|实时)\s*(?:mode|模式)?\s*(?:off|吧|掉|了)?$"
    ))
    .unwrap()
});
static OFF_ZH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)^(?:(?:请|麻烦|帮我|现在)\s*)*把?\s*(?:这个|那个)?\s*(?:live|实时)\s*(?:mode|模式)?\s*",
        r"(?:给我)?\s*(?:关闭|关掉|关了|退出|停掉|结束|停止)\s*(?:吧|掉|了)?$"
    ))
    .unwrap()
});

fn squeezed(pattern: &Regex, text: &str) -> String {
    words(&pattern.replace_all(&text.to_lowercase(), " ")).join(" ")
}

pub fn is_stop(text: &str) -> bool {
    let s = squeezed(&NOT_WORDS_KEEP_QUOTE, text);
    let s = POLITE_ENDS.replace_all(&s, "");
    let s = crate::strip(&s);
    if STOP.contains(&s) {
        return true;
    }
    let parts = words(s);
    (2..=3).contains(&parts.len()) && parts.iter().all(|p| *p == parts[0]) && STOP.contains(&parts[0])
}

/// A whole utterance asking to end Live: "turn off Live", "关闭 live 模式", "把 live 关掉".
pub fn is_off(text: &str) -> bool {
    let s = squeezed(&NOT_WORDS, text);
    OFF.is_match(&s) || OFF_ZH.is_match(&s)
}

/// Names and terms the person says often (`live_words`, separated by commas), so they are heard right.
pub fn spoken_words(cfg: &Settings) -> Vec<String> {
    let raw = cfg.text("live_words").replace(['，', '、'], ",");
    raw.split(',').map(|w| words(w).join(" ").chars().take(40).collect::<String>()).filter(|w| !w.is_empty()).take(40).collect()
}

pub fn words_note(cfg: &Settings) -> String {
    let words = spoken_words(cfg);
    if words.is_empty() {
        return String::new();
    }
    format!("\n\nNames and terms this person often says; when what you hear sounds like one of them, it is that one: {}.", words.join(", "))
}

/// What to tell the transcriber about the speaker, so short sentences are not heard as another language.
pub fn hearing_hint(cfg: &Settings) -> Value {
    let chinese = cfg.text("language") == "zh";
    let model = match cfg.text("live_transcribe") {
        "" => "gpt-4o-transcribe",
        model => model,
    };
    let mut hint = Map::new();
    hint.insert("model".into(), json!(model));
    let language = crate::strip(cfg.text("stt_language"));
    let mut said = String::new();
    if !language.is_empty() {
        hint.insert("language".into(), json!(language));
    } else if chinese {
        said = "说话的人讲普通话和英语，经常混着说。请用简体中文和英文原样写下。".into();
    } else {
        said = "The speaker talks to a computer assistant in English.".into();
    }
    let words = spoken_words(cfg);
    if !words.is_empty() {
        said = format!("{said} {}{}", if chinese { "常出现的词：" } else { "Words that come up: " }, words.join(", "));
        said = crate::strip(&said).to_string();
    }
    if !said.is_empty() {
        hint.insert("prompt".into(), json!(said));
    }
    Value::Object(hint)
}

/// How long the quiet after speech must last before the turn counts as finished.
pub fn silence_ms(cfg: &Settings) -> i64 {
    match cfg.number("live_silence_ms") {
        0 => SILENCE_MS,
        ms => ms.clamp(150, 2000),
    }
}

/// The one message that sets a session up. `respond` false: the service waits for us to ask for
/// each reply, which is how the "was that for me?" check gets its say first.
pub fn session_update(instructions: &str, speak: bool, voice: &str, silence_ms: i64, respond: bool, hearing: Value, close_mic: bool) -> Value {
    // A laptop's own microphone hears the room: filter it, and ask for a clearer voice before a
    // sound counts as speech, or every cough and keystroke becomes a "request".
    let mut audio = json!({"input": {
        "format": {"type": "audio/pcm", "rate": RATE},
        "noise_reduction": {"type": if close_mic { "near_field" } else { "far_field" }},
        "turn_detection": {"type": "server_vad", "threshold": 0.65, "prefix_padding_ms": 300, "silence_duration_ms": silence_ms,
                           "create_response": respond, "interrupt_response": true},
        "transcription": hearing}});
    if speak {
        audio["output"] = json!({"format": {"type": "audio/pcm", "rate": RATE}, "voice": voice});
    }
    json!({"type": "session.update",
           "session": {"type": "realtime", "instructions": instructions, "output_modalities": [if speak { "audio" } else { "text" }],
                       "audio": audio, "tools": tools(), "tool_choice": "auto"}})
}

/// What a message from the service means to us.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The person started (true) or stopped talking.
    Speech(bool),
    /// What they said, written down; empty when it could not be.
    Heard(String),
    /// A piece of the model's reply, and whether the reply is complete.
    Reply(String, bool),
    /// Sound to play, still base64.
    Audio(String),
    /// A tool call: id, name, arguments (None when they were not a JSON object).
    Call(String, String, Option<Map<String, Value>>),
    /// A reply ended: status, tokens in, tokens out.
    Done(String, i64, i64),
    /// code, message
    Error(String, String),
}

fn text_of(value: Option<&Value>) -> String {
    value.and_then(Value::as_str).unwrap_or_default().to_string()
}

/// What a message from the service means to us, or None for the many that mean nothing here.
pub fn read_event(ev: &Value) -> Option<Event> {
    match ev.get("type").and_then(Value::as_str).unwrap_or_default() {
        "input_audio_buffer.speech_started" => Some(Event::Speech(true)),
        "input_audio_buffer.speech_stopped" => Some(Event::Speech(false)),
        "conversation.item.input_audio_transcription.completed" => Some(Event::Heard(crate::strip(&text_of(ev.get("transcript"))).to_string())),
        "conversation.item.input_audio_transcription.failed" => Some(Event::Heard(String::new())),
        "response.output_text.delta" | "response.output_audio_transcript.delta" => Some(Event::Reply(text_of(ev.get("delta")), false)),
        "response.output_text.done" | "response.output_audio_transcript.done" => Some(Event::Reply(String::new(), true)),
        "response.output_audio.delta" => Some(Event::Audio(text_of(ev.get("delta")))),
        "response.output_item.done" => {
            let item = ev.get("item")?;
            if item.get("type").and_then(Value::as_str) != Some("function_call") || item.get("status").and_then(Value::as_str) != Some("completed") {
                return None; // a call cut short by the person talking is not run
            }
            let arguments = match item.get("arguments").and_then(Value::as_str) {
                None | Some("") => Some(Map::new()),
                Some(text) => serde_json::from_str::<Value>(text).ok().and_then(|v| v.as_object().cloned()),
            };
            Some(Event::Call(text_of(item.get("call_id")), text_of(item.get("name")), arguments))
        }
        "response.done" => {
            let response = ev.get("response");
            let usage = response.and_then(|r| r.get("usage"));
            let count = |name: &str| usage.and_then(|u| u.get(name)).and_then(Value::as_i64).unwrap_or(0);
            Some(Event::Done(text_of(response.and_then(|r| r.get("status"))), count("input_tokens"), count("output_tokens")))
        }
        "error" => {
            let e = ev.get("error");
            let part = |name: &str| e.and_then(|e| e.get(name)).and_then(Value::as_str).filter(|s| !s.is_empty());
            let code = part("code").or(part("type")).unwrap_or("error").to_string();
            Some(Event::Error(code, part("message").unwrap_or_default().chars().take(200).collect()))
        }
        _ => None,
    }
}

/// Whether a line points at a control number or a position, which only mean something in a look.
pub fn needs_look(line: &str) -> bool {
    matches!(parse_line(line), Ok(Some(a)) if a.element.is_some() || a.x.is_some())
}

/// A look, as text: the mode, the window in front, the pointer and the numbered controls.
pub fn state_text(desktop: &mut dyn Desktop, frame: &Frame, elements: &[Element], mode: &str) -> String {
    let front = desktop.foreground();
    let (sx, sy) = desktop.pointer();
    let (px, py) = frame.to_image(sx, sy);
    let (w, h) = frame.size();
    let mut listing = describe(elements, frame);
    if listing.is_empty() {
        listing = "(none found; use positions in the picture)".into();
    }
    if listing.chars().count() > ELEMENT_CHARS {
        let cut: String = listing.chars().take(ELEMENT_CHARS).collect();
        listing = format!("{}\n(more controls not listed)", cut.rsplit_once('\n').map_or(cut.as_str(), |(head, _)| head));
    }
    format!(
        "MODE: {mode}\nPICTURE: {w}x{h} pixels\nWINDOW IN FRONT: {} ({})\nPOINTER: {px},{py}\nCONTROLS:\n{listing}",
        safety::clean(&front.title, 120),
        front.process
    )
}

// The messages sent to the service, besides the set-up.

pub fn audio_message(pcm_b64: &str) -> Value {
    json!({"type": "input_audio_buffer.append", "audio": pcm_b64})
}

pub fn cancel_message() -> Value {
    json!({"type": "response.cancel"})
}

pub fn respond_message() -> Value {
    json!({"type": "response.create"})
}

pub fn text_message(text: &str) -> Value {
    json!({"type": "conversation.item.create", "item": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": text}]}})
}

pub fn tool_result_message(call_id: &str, result: &Value) -> Value {
    json!({"type": "conversation.item.create", "item": {"type": "function_call_output", "call_id": call_id, "output": result.to_string()}})
}

pub fn image_message(item: &str, jpeg_b64: &str, text: Option<&str>) -> Value {
    let mut content = vec![json!({"type": "input_image", "image_url": format!("data:image/jpeg;base64,{jpeg_b64}")})];
    if let Some(text) = text {
        content.insert(0, json!({"type": "input_text", "text": text}));
    }
    json!({"type": "conversation.item.create", "item": {"id": item, "type": "message", "role": "user", "content": content}})
}

pub fn forget_message(item: &str) -> Value {
    json!({"type": "conversation.item.delete", "item_id": item})
}
