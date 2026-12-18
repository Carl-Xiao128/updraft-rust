//! The web socket to the realtime service: one thread reads and writes it in turn.

use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use serde_json::Value;
use tungstenite::client::IntoClientRequest;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Connector, Error, Message, WebSocket};

pub struct Socket(WebSocket<MaybeTlsStream<TcpStream>>);

/// What reading gave.
pub enum Read {
    Message(Value),
    /// Nothing arrived in the short time reading waits.
    Quiet,
    Closed(String),
}

impl Socket {
    /// Connect and check the service's certificate against the certificates this computer trusts.
    /// The key travels in `header`, never in the address.
    pub fn open(url: &str, header: &'static str, value: &str) -> Result<Socket, String> {
        let mut request = url.into_client_request().map_err(|e| format!("bad address: {e}"))?;
        let value = value.parse().map_err(|_| "the key has characters a header cannot carry".to_string())?;
        request.headers_mut().insert(header, value);
        let host = request.uri().host().ok_or("the address has no host")?.to_string();
        let address = (host.as_str(), 443).to_socket_addrs().map_err(|e| format!("{host} was not found: {e}"))?.next().ok_or("no address")?;
        let tcp = TcpStream::connect_timeout(&address, Duration::from_secs(15)).map_err(|e| format!("no connection: {e}"))?;
        tcp.set_read_timeout(Some(Duration::from_secs(15))).ok();
        let tls = native_tls::TlsConnector::new().map_err(|e| format!("TLS is not available: {e}"))?;
        let config = WebSocketConfig::default().max_message_size(Some(32 << 20)).max_frame_size(Some(32 << 20));
        let (socket, _) = tungstenite::client_tls_with_config(request, tcp, Some(config), Some(Connector::NativeTls(tls))).map_err(|e| match e {
            tungstenite::HandshakeError::Failure(Error::Http(response)) => format!("the service answered {}", response.status()),
            other => format!("the connection was refused: {other}"),
        })?;
        if let MaybeTlsStream::NativeTls(stream) = socket.get_ref() {
            stream.get_ref().set_read_timeout(Some(Duration::from_millis(15))).ok(); // so sending gets its turn
        }
        Ok(Socket(socket))
    }

    pub fn send(&mut self, message: &Value) -> Result<(), String> {
        self.0.send(Message::Text(message.to_string().into())).map_err(|e| e.to_string())
    }

    pub fn read(&mut self) -> Read {
        match self.0.read() {
            Ok(Message::Text(text)) => serde_json::from_str(text.as_str()).map_or(Read::Quiet, Read::Message),
            // Google sends its JSON in binary frames
            Ok(Message::Binary(bytes)) => serde_json::from_slice(&bytes).map_or(Read::Quiet, Read::Message),
            Ok(Message::Close(frame)) => Read::Closed(match frame {
                Some(frame) if !frame.reason.is_empty() => format!("the service closed the session: {}", frame.reason.chars().take(200).collect::<String>()),
                _ => "the service closed the session".into(),
            }),
            Ok(_) => Read::Quiet,
            Err(Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => Read::Quiet,
            Err(e) => Read::Closed(e.to_string()),
        }
    }

    pub fn close(&mut self) {
        let _ = self.0.close(None);
        let _ = self.0.flush();
    }
}
