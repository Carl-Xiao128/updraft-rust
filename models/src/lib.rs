//! Planner models that reach a real service. Ports of the providers in `updraft/providers.py`.

mod anthropic;
mod claude_cli;
mod compatible;
mod http;

pub use anthropic::Anthropic;
pub use claude_cli::{cli_signed_in, ClaudeCli};
pub use compatible::Compatible;

use updraft_core::config::{self, Settings};
use updraft_core::providers::{Demo, Provider, ProviderError};
use updraft_core::py_repr;

/// The OpenAI planner "auto" picks first.
pub const OPENAI_PLANNER: &str = "openai:gpt-6.3-astra";

/// What "auto" means on this machine: OpenAI's planner when there is an OpenAI key, else an
/// Anthropic key, else a signed-in Claude Code, else the demo.
pub fn resolve_auto() -> String {
    if !config::get_key("openai").is_empty() {
        OPENAI_PLANNER.into()
    } else if !config::get_key("anthropic").is_empty() {
        "anthropic:claude-opus-5-5".into()
    } else if cli_signed_in() {
        "claude-cli:opus".into()
    } else {
        "demo".into()
    }
}

/// Can a Claude planner be used here: an Anthropic key, or a signed-in Claude Code?
pub fn claude_ready() -> bool {
    !config::get_key("anthropic").is_empty() || cli_signed_in()
}

/// The provider for a spec such as `auto`, `demo`, `claude-cli:opus` or `openai:<model>`.
pub fn make(spec: &str, cfg: &Settings) -> Result<Box<dyn Provider>, ProviderError> {
    let spec = match spec.trim() {
        "" | "auto" => resolve_auto(),
        named => named.to_string(),
    };
    let (vendor, model) = spec.split_once(':').unwrap_or((&spec, ""));
    let vendor = vendor.to_lowercase();
    Ok(match vendor.as_str() {
        "demo" => Box::new(Demo),
        "anthropic" => Box::new(Anthropic::new(model, cfg.text("effort"))),
        "claude-cli" => Box::new(ClaudeCli::new(model)),
        "openai" | "openrouter" | "ollama" | "compatible" => {
            let base = if vendor == "compatible" {
                cfg.text("base_url").to_string()
            } else {
                std::env::var(format!("UPDRAFT_{}_BASE_URL", vendor.to_uppercase())).unwrap_or_default()
            };
            Box::new(Compatible::new(&vendor, model, &base)?)
        }
        _ => return Err(ProviderError(format!("unknown provider {}", py_repr(&spec)))),
    })
}

/// Ask a key's own service whether the key is good: ("ok" | "refused" | "unreachable", why).
pub fn check_key(vendor: &str, key: &str) -> (&'static str, String) {
    use updraft_core::setup;
    let key = key.trim();
    let service = if vendor == "gemini" { "Google" } else { "OpenAI" };
    let Some((address, header, value)) = setup::check_request(vendor, key) else {
        return ("refused", "unknown service".into());
    };
    if !setup::looks_like_key(key) {
        return ("refused", "that does not look like a key".into());
    }
    match http::agent().get(address).set(header, &value).timeout(std::time::Duration::from_secs(12)).call() {
        Ok(response) => setup::verdict(service, response.status()),
        Err(ureq::Error::Status(status, _)) => setup::verdict(service, status),
        Err(ureq::Error::Transport(error)) => ("unreachable", http::transport_kind(&error)),
    }
}
