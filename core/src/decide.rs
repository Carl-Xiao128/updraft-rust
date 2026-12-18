//! Reading the answer of a small, fast yes/no model. It answers with a probability, never with
//! text, so nothing it reads from the screen can come back as an instruction.

use serde_json::Value;

pub const MODEL: &str = "gpt-6-luna";
pub const URL: &str = "https://api.openai.com/v1/decisions";

pub const FOR_ME: &str = "Is this transcript a request, question or instruction addressed to the computer assistant \
(as opposed to background talk, a phone call, a video playing, or the speaker talking to someone else)?";

/// The one probability in a decisions reply; None for anything malformed or out of range.
pub fn probability(reply: &Value) -> Option<f64> {
    let answers = reply.get("answers")?.as_array()?;
    let [answer] = answers.as_slice() else {
        return None;
    };
    let p = answer.as_object()?.get("probability")?.as_f64()?;
    (0.0..=1.0).contains(&p).then_some(p)
}

pub fn verdict(p: Option<f64>) -> &'static str {
    match p {
        None => "unknown",
        Some(p) if p >= 0.7 => "yes",
        Some(p) if p <= 0.3 => "no",
        Some(_) => "unsure",
    }
}

/// What to send: the question, the text it is about, and a picture when there is one.
pub fn request(model: &str, question: &str, text: &str, image_b64: Option<&str>) -> Value {
    let mut parts = vec![serde_json::json!({"type": "input_text", "text": if text.is_empty() { "(nothing)" } else { text }})];
    if let Some(image) = image_b64 {
        parts.push(serde_json::json!({"type": "input_image", "image_url": format!("data:image/jpeg;base64,{image}")}));
    }
    serde_json::json!({"model": model, "input": [{"role": "user", "content": parts}],
                       "questions": [{"name": "q", "type": "predicate", "instructions": question}]})
}

pub const GEMINI_MODEL: &str = "gemini-decision-2";
pub const GEMINI_URL: &str = "https://generativelanguage.googleapis.com/v1beta/decisions";

/// The same question put to Google's decision model. Its yes/no answer type is called "noul".
pub fn gemini_request(model: &str, question: &str, text: &str, image_b64: Option<&str>) -> Value {
    let mut blocks = vec![serde_json::json!({"type": "text", "text": format!("{}\n", if text.is_empty() { "(nothing)" } else { text })})];
    if let Some(image) = image_b64 {
        blocks.push(serde_json::json!({"type": "image", "data": image, "mime_type": "image/jpeg"}));
    }
    serde_json::json!({"model": model, "input": blocks, "questions": {"q": {"type": "noul", "instructions": question}}})
}

/// The probability in a Gemini decisions reply; None when it is blocked, malformed or out of range.
pub fn gemini_probability(reply: &Value) -> Option<f64> {
    let feedback = reply.get("prompt_feedback").or_else(|| reply.get("promptFeedback"));
    let blocked = |name: &str| feedback.and_then(|f| f.get(name)).is_some_and(|reason| !reason.is_null() && reason.as_str() != Some(""));
    if blocked("block_reason") || blocked("blockReason") {
        return None;
    }
    let answer = reply.get("answers")?.get("q")?;
    if answer.get("type")?.as_str()? != "noul" {
        return None;
    }
    let p = answer.get("noul")?.as_f64()?;
    (0.0..=1.0).contains(&p).then_some(p)
}

/// Which company answers the checks: `decide_provider` (openai | gemini), or with "auto" the one
/// Live talks to when its key is there, so one conversation goes to one place. None: no key for any.
pub fn choose(decide_provider: &str, live_provider: &str, has_key: impl Fn(&str) -> bool) -> Option<&'static str> {
    let order: &[&'static str] = match decide_provider.to_lowercase().as_str() {
        "openai" => &["openai"],
        "gemini" => &["gemini"],
        _ if live_provider.eq_ignore_ascii_case("gemini") => &["gemini", "openai"],
        _ => &["openai", "gemini"],
    };
    order.iter().copied().find(|name| has_key(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn gemini_answers_and_who_is_asked() {
        assert_eq!(gemini_probability(&json!({"answers": {"q": {"type": "noul", "noul": 0.9}}})), Some(0.9));
        assert_eq!(gemini_probability(&json!({"answers": {"q": {"type": "text", "noul": 0.9}}})), None);
        assert_eq!(gemini_probability(&json!({"answers": {"q": {"type": "noul", "noul": 1.5}}})), None);
        assert_eq!(gemini_probability(&json!({"promptFeedback": {"blockReason": "SAFETY"}, "answers": {"q": {"type": "noul", "noul": 0.9}}})), None);
        assert_eq!(gemini_probability(&json!("no")), None);
        let body = gemini_request("m", "Is it open?", "", Some("QUJD"));
        assert_eq!(body["questions"]["q"]["type"], "noul");
        assert_eq!(body["input"][0]["text"], "(nothing)\n");
        assert_eq!(body["input"][1]["mime_type"], "image/jpeg");
        assert_eq!(choose("auto", "gemini", |_| true), Some("gemini"));
        assert_eq!(choose("auto", "openai", |name| name == "gemini"), Some("gemini"));
        assert_eq!(choose("openai", "gemini", |name| name == "gemini"), None);
        assert_eq!(choose("", "openai", |_| false), None);
    }
}
