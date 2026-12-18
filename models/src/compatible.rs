//! Any server that speaks OpenAI chat completions: OpenAI, OpenRouter, Ollama, LM Studio, vLLM.

use serde_json::{json, Value};
use updraft_core::config;
use updraft_core::providers::{Chunks, Provider, ProviderError};
use updraft_core::safety::scrub;

use crate::http;

fn base_of(vendor: &str) -> (&'static str, Option<&'static str>) {
    match vendor {
        "openai" => ("https://api.openai.com/v1", Some("OpenAI")),
        "openrouter" => ("https://openrouter.ai/api/v1", Some("OpenRouter")),
        "ollama" => ("http://127.0.0.1:11434/v1", None),
        _ => ("", None),
    }
}

/// The host name in a web address, without user, port or brackets.
fn host(address: &str) -> &str {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let rest = rest.split(['/', '?', '#']).next().unwrap_or("");
    let rest = rest.rsplit_once('@').map_or(rest, |(_, host)| host);
    match rest.strip_prefix('[') {
        Some(bracketed) => bracketed.split(']').next().unwrap_or(""),
        None => rest.split(':').next().unwrap_or(""),
    }
}

pub struct Compatible {
    vendor: String,
    model: String,
    base: String,
    recipient: Option<String>,
}

impl Compatible {
    pub fn new(vendor: &str, model: &str, base_url: &str) -> Result<Compatible, ProviderError> {
        if model.is_empty() {
            return Err(ProviderError(format!("{vendor}: needs a model name, e.g. {vendor}:<model>")));
        }
        let (default_base, who) = base_of(vendor);
        let base = if base_url.is_empty() { default_base } else { base_url }.trim_end_matches('/').to_string();
        if base.is_empty() {
            return Err(ProviderError("compatible: set base_url in the config".into()));
        }
        let local = ["127.0.0.1", "localhost", "::1"].contains(&host(&base).to_lowercase().as_str());
        if !local && !base.starts_with("https://") {
            return Err(ProviderError("a model server on another machine must use https".into()));
        }
        let recipient = if local { None } else { Some(who.map_or_else(|| base.clone(), str::to_string)) };
        Ok(Compatible { vendor: vendor.to_string(), model: model.to_string(), base, recipient })
    }
}

impl Provider for Compatible {
    fn name(&self) -> String {
        format!("{}:{}", self.vendor, self.model)
    }

    fn recipient(&self) -> Option<String> {
        self.recipient.clone()
    }

    fn stream(&mut self, system: &str, text: &str, image_b64: Option<&str>) -> Result<Chunks, ProviderError> {
        let mut content = vec![json!({"type": "text", "text": text})];
        if let Some(image) = image_b64.filter(|i| !i.is_empty()) {
            content.insert(0, json!({"type": "image_url", "image_url": {"url": format!("data:image/jpeg;base64,{image}")}}));
        }
        let body = json!({"model": self.model, "stream": true,
                          "messages": [{"role": "system", "content": system}, {"role": "user", "content": content}]});
        let mut request = http::agent().post(&format!("{}/chat/completions", self.base));
        let key = config::get_key(&self.vendor);
        if !key.is_empty() {
            request = request.set("Authorization", &format!("Bearer {key}"));
        }
        let unreachable = |kind: String| ProviderError(scrub(&format!("Could not reach {}: {kind}", self.base)));
        let response = match request.send_json(body) {
            Ok(response) => response,
            Err(ureq::Error::Status(code, response)) => {
                let detail: String = response.into_string().unwrap_or_default().chars().take(300).collect();
                return Err(ProviderError(scrub(&format!("{} answered {code}: {detail}", self.name()))));
            }
            Err(ureq::Error::Transport(t)) => return Err(unreachable(http::transport_kind(&t))),
        };
        let mut lines = http::lines(response);
        let lost = unreachable("the connection broke".into());
        let mut over = false;
        Ok(Box::new(std::iter::from_fn(move || {
            while !over {
                let line = match lines.next() {
                    None => break,
                    Some(Err(_)) => {
                        over = true;
                        return Some(Err(lost.clone()));
                    }
                    Some(Ok(line)) => line,
                };
                let Some(data) = http::data(&line) else {
                    continue;
                };
                if data == "[DONE]" {
                    break;
                }
                let delta = serde_json::from_str::<Value>(data).ok().and_then(|v| v["choices"][0]["delta"]["content"].as_str().map(str::to_string));
                if let Some(delta) = delta.filter(|d| !d.is_empty()) {
                    return Some(Ok(delta));
                }
            }
            over = true;
            None
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_far_server_must_use_https_and_a_local_one_receives_nothing_to_consent_to() {
        assert!(Compatible::new("compatible", "m", "http://models.example.com/v1").is_err());
        assert!(Compatible::new("compatible", "m", "").is_err());
        assert!(Compatible::new("openai", "", "").is_err());
        assert_eq!(Compatible::new("ollama", "m", "").unwrap().recipient(), None);
        assert_eq!(Compatible::new("compatible", "m", "http://localhost:8000/v1/").unwrap().recipient(), None);
        assert_eq!(Compatible::new("compatible", "m", "http://[::1]:8000/v1").unwrap().recipient(), None);
        assert_eq!(Compatible::new("openai", "m", "").unwrap().recipient().as_deref(), Some("OpenAI"));
        assert_eq!(Compatible::new("compatible", "m", "https://models.example.com/v1").unwrap().recipient().as_deref(), Some("https://models.example.com/v1"));
        // a name that only looks local is not local
        assert!(Compatible::new("compatible", "m", "http://localhost.example.com/v1").is_err());
        assert!(Compatible::new("compatible", "m", "http://127.0.0.1@example.com/v1").is_err());
    }
}
