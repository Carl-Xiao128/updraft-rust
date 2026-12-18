//! Claude through the Anthropic API. Rust has no official Anthropic SDK, so this is the Messages
//! API over HTTP, with the same request the Python version makes through the SDK.
//! Not yet run against the real service: no API key was available when it was written.

use std::process::Command;

use serde_json::{json, Value};
use updraft_core::config;
use updraft_core::providers::{Chunks, Provider, ProviderError};
use updraft_core::safety::scrub;

use crate::http;

pub struct Anthropic {
    model: String,
    effort: String,
}

impl Anthropic {
    pub fn new(model: &str, effort: &str) -> Anthropic {
        Anthropic {
            model: if model.is_empty() { "claude-opus-5-5" } else { model }.to_string(),
            effort: if effort.is_empty() { "low" } else { effort }.to_string(),
        }
    }
}

/// A short-lived token from `ant auth login`, when there is no API key. Never logged or stored.
fn signed_in_token() -> Option<String> {
    let out = Command::new("ant").args(["auth", "print-credentials", "--access-token"]).output().ok()?;
    let token = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !token.is_empty()).then_some(token)
}

fn err(message: &str) -> ProviderError {
    ProviderError(scrub(message))
}

impl Provider for Anthropic {
    fn name(&self) -> String {
        format!("anthropic:{}", self.model)
    }

    fn recipient(&self) -> Option<String> {
        Some("Anthropic".into())
    }

    fn tier(&self) -> &str {
        "high"
    }

    fn stream(&mut self, system: &str, text: &str, image_b64: Option<&str>) -> Result<Chunks, ProviderError> {
        let mut content = Vec::new();
        if let Some(image) = image_b64.filter(|i| !i.is_empty()) {
            content.push(json!({"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": image}}));
        }
        content.push(json!({"type": "text", "text": text}));
        let body = json!({
            "model": self.model,
            "max_tokens": 4000,
            "stream": true,
            "system": [{"type": "text", "text": system, "cache_control": {"type": "ephemeral"}}],
            "messages": [{"role": "user", "content": content}],
            "output_config": {"effort": self.effort},
            // If a safety classifier declines, the API retries on a fallback model.
            "fallbacks": "default",
        });
        let mut request = http::agent()
            .post("https://api.anthropic.com/v1/messages")
            .set("anthropic-version", "2023-06-01")
            .set("anthropic-beta", "server-side-fallback-2026-07-01");
        let key = config::get_key("anthropic");
        request = if !key.is_empty() {
            request.set("x-api-key", &key)
        } else if let Some(token) = signed_in_token() {
            request.set("Authorization", &format!("Bearer {token}"))
        } else {
            return Err(err("No Anthropic credentials. Run `ant auth login`, or set ANTHROPIC_API_KEY in ~/.updraft/.env."));
        };
        let response = match request.send_json(body) {
            Ok(response) => response,
            Err(ureq::Error::Status(401, _)) => {
                return Err(err("Anthropic rejected the credentials. Run `ant auth login`, or set ANTHROPIC_API_KEY in ~/.updraft/.env."))
            }
            Err(ureq::Error::Status(429, _)) => return Err(err("Anthropic rate limit reached. Try again in a moment.")),
            Err(ureq::Error::Status(code, response)) => {
                let detail = response.into_json::<Value>().ok().and_then(|v| v["error"]["message"].as_str().map(str::to_string)).unwrap_or_default();
                return Err(err(&format!("Anthropic error {code}: {detail}")));
            }
            Err(ureq::Error::Transport(_)) => return Err(err("Could not reach Anthropic. Check the network.")),
        };
        let mut lines = http::lines(response);
        let mut over = false;
        Ok(Box::new(std::iter::from_fn(move || {
            while !over {
                let line = match lines.next() {
                    None => break,
                    Some(Err(_)) => {
                        over = true;
                        return Some(Err(err("Could not reach Anthropic. Check the network.")));
                    }
                    Some(Ok(line)) => line,
                };
                let Some(event) = http::data(&line).and_then(|d| serde_json::from_str::<Value>(d).ok()) else {
                    continue;
                };
                match event["type"].as_str().unwrap_or("") {
                    "content_block_delta" if event["delta"]["type"] == "text_delta" => {
                        if let Some(piece) = event["delta"]["text"].as_str().filter(|t| !t.is_empty()) {
                            return Some(Ok(piece.to_string()));
                        }
                    }
                    "message_delta" if event["delta"]["stop_reason"] == "refusal" => {
                        over = true;
                        return Some(Err(err("the model declined this request")));
                    }
                    "error" => {
                        over = true;
                        return Some(Err(err(&format!("Anthropic error: {}", event["error"]["message"].as_str().unwrap_or("")))));
                    }
                    "message_stop" => break,
                    _ => {}
                }
            }
            over = true;
            None
        })))
    }
}
