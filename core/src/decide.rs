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
