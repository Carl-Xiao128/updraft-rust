//! Planner models, as the agent sees them. A provider takes the instructions, the turn's text and
//! the screenshot, and gives the reply back in pieces so lines can run as they are written.
//! The ones that reach a real service are in the `updraft-models` crate.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, PartialEq)]
pub struct ProviderError(pub String);

impl std::fmt::Display for ProviderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ProviderError {}

/// A reply, piece by piece. Dropping it ends the request.
pub type Chunks = Box<dyn Iterator<Item = Result<String, ProviderError>> + Send>;

pub trait Provider: Send {
    fn name(&self) -> String;
    /// The hosted service that receives the screen, if any.
    fn recipient(&self) -> Option<String> {
        None
    }
    /// Which picture size this model takes: "high" or "standard".
    fn tier(&self) -> &str {
        "standard"
    }
    fn stream(&mut self, system: &str, text: &str, image_b64: Option<&str>) -> Result<Chunks, ProviderError>;
    /// A request is likely within the minute: get ready for it. Must not wait for anything.
    fn prepare(&mut self, _system: &str) {}
}

/// The instructions every planner model gets. The text is the Python version's, word for word.
pub fn system_prompt(mac: bool) -> String {
    let text = include_str!("system_prompt.txt").replace("{system}", if mac { "Mac" } else { "Windows PC" });
    if mac {
        format!("{text}\n{}\n", include_str!("system_note_macos.txt"))
    } else {
        text
    }
}

fn pieces(text: String) -> Chunks {
    Box::new(std::iter::once(Ok(text)))
}

/// A scripted model: no key, no network. Shows the loop end to end.
pub struct Demo;

impl Provider for Demo {
    fn name(&self) -> String {
        "demo".into()
    }

    fn stream(&mut self, _system: &str, text: &str, _image_b64: Option<&str>) -> Result<Chunks, ProviderError> {
        let after = |mark: &str| text.split_once(mark).map_or(text, |(_, rest)| rest);
        let request = crate::strip(after("REQUEST:").split('\n').next().unwrap_or("")).to_lowercase();
        let did = text.contains("LOG:\n") && !text.contains("(nothing yet)");
        let (mut w, mut h) = (1280i64, 720i64);
        for line in text.lines().filter(|l| l.starts_with("SCREENSHOT:")) {
            let size = crate::words(line).get(1).and_then(|s| s.split_once('x')).and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)));
            if let Some(size) = size {
                (w, h) = size;
            }
        }
        let reply = if did {
            "done \"Demo finished. Pick a real model to do real work.\"\n".to_string()
        } else if request.contains("note") {
            "open \"notepad\"\n".to_string()
        } else if crate::first_chars(after("MODE:"), 12).contains("guide") {
            format!(
                "box {} {} 400 200 \"This is where a real model would point\"\nsay \"This is the demo model. It only shows how pointing looks.\"\ndone \"Demo guide shown\"\n",
                w.div_euclid(2) - 200,
                h.div_euclid(2) - 100
            )
        } else {
            format!("move {} {}\nsay \"This is the demo model. I moved to the middle of your screen.\"\n", w.div_euclid(2), h.div_euclid(2))
        };
        Ok(pieces(reply))
    }
}

/// A model that replies with fixed text, one reply per turn, a few characters at a time. For tests.
pub struct Script {
    replies: VecDeque<String>,
    recipient: Option<String>,
    /// Every prompt it was sent; keep a clone of this to read them after the agent has the script.
    pub prompts: Arc<Mutex<Vec<String>>>,
}

impl Script {
    pub fn new(replies: &[&str]) -> Script {
        Script { replies: replies.iter().map(|r| r.to_string()).collect(), recipient: None, prompts: Arc::default() }
    }

    pub fn sent_to(mut self, recipient: &str) -> Script {
        self.recipient = Some(recipient.to_string());
        self
    }
}

impl Provider for Script {
    fn name(&self) -> String {
        "script".into()
    }

    fn recipient(&self) -> Option<String> {
        self.recipient.clone()
    }

    fn stream(&mut self, _system: &str, text: &str, _image_b64: Option<&str>) -> Result<Chunks, ProviderError> {
        self.prompts.lock().unwrap().push(text.to_string());
        let reply: Vec<char> = self.replies.pop_front().unwrap_or_else(|| "done \"out of script\"".to_string()).chars().collect();
        let chunks: Vec<_> = reply.chunks(7).map(|c| Ok(c.iter().collect::<String>())).collect();
        Ok(Box::new(chunks.into_iter()))
    }
}
