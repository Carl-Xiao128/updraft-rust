//! Quick yes/no judgments from a small, fast model (OpenAI's decisions endpoint). Live uses it for
//! "has this happened on screen?" and "was that sentence meant for the assistant?".

use std::sync::Arc;
use std::time::Duration;

use updraft_core::decide;

pub struct Decider {
    key: String,
    model: String,
    http: ureq::Agent,
}

impl Decider {
    pub fn new(key: &str, model: &str) -> Decider {
        let mut builder = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(10)).timeout(Duration::from_secs(15));
        if let Ok(tls) = native_tls::TlsConnector::new() {
            builder = builder.tls_connector(Arc::new(tls));
        }
        // one warm connection for every question
        Decider { key: key.to_string(), model: if model.is_empty() { decide::MODEL } else { model }.to_string(), http: builder.build() }
    }

    /// The probability, 0 to 1, that the answer to `question` is yes; None when no usable answer came.
    pub fn ask(&self, question: &str, text: &str, image_b64: Option<&str>) -> Option<f64> {
        let body = decide::request(&self.model, question, text, image_b64);
        let reply = self.http.post(decide::URL).set("Authorization", &format!("Bearer {}", self.key)).send_json(body).ok()?;
        decide::probability(&reply.into_json().ok()?)
    }
}
