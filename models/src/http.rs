//! One way to make requests and to read a reply that arrives as server-sent events.

use std::io::{BufRead, BufReader, Lines, Read};
use std::sync::Arc;
use std::time::Duration;

pub fn agent() -> ureq::Agent {
    let mut builder = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(10)).timeout_read(Duration::from_secs(120));
    if let Ok(tls) = native_tls::TlsConnector::new() {
        builder = builder.tls_connector(Arc::new(tls));
    }
    builder.build()
}

pub type EventLines = Lines<BufReader<Box<dyn Read + Send + Sync + 'static>>>;

pub fn lines(response: ureq::Response) -> EventLines {
    BufReader::new(response.into_reader()).lines()
}

/// The JSON after `data:` on an event line, or None for any other line.
pub fn data(line: &str) -> Option<&str> {
    line.strip_prefix("data:").map(str::trim)
}

/// What kind of failure kept a request from reaching the server, in a word. Never the address or a key.
pub fn transport_kind(error: &ureq::Transport) -> String {
    format!("{:?}", error.kind())
}
