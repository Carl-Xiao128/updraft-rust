//! Quick yes/no judgments from a small, fast model (OpenAI's decisions endpoint). Live uses it for
//! "has this happened on screen?" and "was that sentence meant for the assistant?".

use std::sync::Arc;
use std::time::Duration;

use updraft_core::decide;

pub struct Decider {
    key: String,
    model: String,
    /// Google's decision model, not OpenAI's.
    google: bool,
    http: ureq::Agent,
}

impl Decider {
    pub fn new(key: &str, model: &str) -> Decider {
        let mut builder = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(10)).timeout(Duration::from_secs(15));
        if let Ok(tls) = native_tls::TlsConnector::new() {
            builder = builder.tls_connector(Arc::new(tls));
        }
        // one warm connection for every question
        Decider { key: key.to_string(), model: if model.is_empty() { decide::MODEL } else { model }.to_string(), google: false, http: builder.build() }
    }

    /// The checker the settings ask for, with whichever key is there; None when there is no key.
    pub fn for_settings(cfg: &updraft_core::config::Settings) -> Option<Decider> {
        use updraft_core::config::get_key;
        let vendor = decide::choose(cfg.text("decide_provider"), cfg.text("live_provider"), |name| !get_key(name).is_empty())?;
        let mut decider = Decider::new(&get_key(vendor), cfg.text("decide_model"));
        if vendor == "gemini" {
            decider.google = true;
            if cfg.text("decide_model").is_empty() {
                decider.model = decide::GEMINI_MODEL.to_string();
            }
        }
        Some(decider)
    }

    /// Who the question, and the picture with it, is sent to.
    pub fn recipient(&self) -> &'static str {
        if self.google { "Google" } else { "OpenAI" }
    }

    /// The probability, 0 to 1, that the answer to `question` is yes; None when no usable answer came.
    pub fn ask(&self, question: &str, text: &str, image_b64: Option<&str>) -> Option<f64> {
        if self.google {
            let body = decide::gemini_request(&self.model, question, text, image_b64);
            let reply = self.http.post(decide::GEMINI_URL).set("x-goog-api-key", &self.key).send_json(body).ok()?;
            return decide::gemini_probability(&reply.into_json().ok()?);
        }
        let body = decide::request(&self.model, question, text, image_b64);
        let reply = self.http.post(decide::URL).set("Authorization", &format!("Bearer {}", self.key)).send_json(body).ok()?;
        decide::probability(&reply.into_json().ok()?)
    }
}
