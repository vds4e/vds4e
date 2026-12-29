//! Minimal zero-unsafe async HTTP/1.1 client for the VDS4E control plane.

use std::time::Duration;

use serde_json::Value;
use thiserror::Error;
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::TcpStream,
    time::timeout,
};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(15);

/// Errors returned when communicating with `vds-server`.
#[derive(Debug, Error)]
pub enum HttpError {
    #[error("invalid server URL '{0}': expected http://<host>:<port>")]
    InvalidUrl(String),
    #[error(
        "vds-server is not reachable at {url}; start it with 'vds4e' or use offline authoring tools ({reason})"
    )]
    ServerUnreachable { url: String, reason: String },
    #[error("HTTP {status} ({code}): {message}")]
    Api {
        status: u16,
        code: String,
        message: String,
    },
    #[error("HTTP protocol error: {0}")]
    Protocol(String),
}

impl HttpError {
    /// Machine-readable error code suitable for MCP tool responses.
    #[must_use]
    pub fn code(&self) -> &str {
        match self {
            Self::InvalidUrl(_) => "invalid_server_url",
            Self::ServerUnreachable { .. } => "server_unreachable",
            Self::Api { code, .. } => code,
            Self::Protocol(_) => "http_protocol_error",
        }
    }
}

/// Parsed HTTP endpoint components.
#[derive(Debug, Clone)]
pub struct Endpoint {
    pub base_url: String,
    pub host_header: String,
    pub connect_addr: String,
}

impl Endpoint {
    /// Parses an `http://<host>[:<port>]` server URL.
    ///
    /// # Errors
    /// Returns [`HttpError::InvalidUrl`] when the scheme is not `http://` or the
    /// authority is empty.
    pub fn parse(raw: &str) -> Result<Self, HttpError> {
        let trimmed = raw.trim().trim_end_matches('/');
        let Some(rest) = trimmed.strip_prefix("http://") else {
            return Err(HttpError::InvalidUrl(raw.to_owned()));
        };
        let authority = rest.split('/').next().unwrap_or_default();
        if authority.is_empty() {
            return Err(HttpError::InvalidUrl(raw.to_owned()));
        }
        let connect_addr = if authority.starts_with('[') {
            if authority.contains("]:") {
                authority.to_owned()
            } else {
                format!("{authority}:80")
            }
        } else if authority.contains(':') {
            authority.to_owned()
        } else {
            format!("{authority}:80")
        };
        Ok(Self {
            base_url: format!("http://{authority}"),
            host_header: authority.to_owned(),
            connect_addr,
        })
    }

    /// Builds the WebSocket URL for the VDS4E event stream.
    #[must_use]
    pub fn events_ws_url(&self, stream_id: Option<&str>, after_event_id: Option<u64>) -> String {
        let mut url = format!("ws://{}/api/v1/events", self.host_header);
        let mut params = Vec::new();
        params.push(format!("stream_id={}", stream_id.unwrap_or("")));
        if let Some(id) = after_event_id {
            params.push(format!("after_event_id={id}"));
        }
        if !params.is_empty() {
            url.push('?');
            url.push_str(&params.join("&"));
        }
        url
    }
}

/// Async HTTP/1.1 client targeting a single `vds-server` base URL.
#[derive(Debug, Clone)]
pub struct ControlClient {
    endpoint: Endpoint,
    timeout: Duration,
}

impl ControlClient {
    /// Creates a new control-plane client.
    ///
    /// # Errors
    /// Returns [`HttpError::InvalidUrl`] if `base_url` is malformed.
    pub fn new(base_url: &str) -> Result<Self, HttpError> {
        Ok(Self {
            endpoint: Endpoint::parse(base_url)?,
            timeout: DEFAULT_TIMEOUT,
        })
    }

    #[must_use]
    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// Sends a `GET` request and parses the JSON body.
    ///
    /// # Errors
    /// Returns [`HttpError`] on connection, timeout, protocol, or non-2xx errors.
    pub async fn get(&self, path: &str) -> Result<Value, HttpError> {
        self.request("GET", path, None).await
    }

    /// Sends a `POST` request with an optional JSON body.
    ///
    /// # Errors
    /// Returns [`HttpError`] on connection, timeout, protocol, or non-2xx errors.
    pub async fn post(&self, path: &str, body: Option<&Value>) -> Result<Value, HttpError> {
        self.request("POST", path, body).await
    }

    /// Sends a `PUT` request with an optional JSON body.
    ///
    /// # Errors
    /// Returns [`HttpError`] on connection, timeout, protocol, or non-2xx errors.
    pub async fn put(&self, path: &str, body: Option<&Value>) -> Result<Value, HttpError> {
        self.request("PUT", path, body).await
    }

    /// Sends a `DELETE` request.
    ///
    /// # Errors
    /// Returns [`HttpError`] on connection, timeout, protocol, or non-2xx errors.
    pub async fn delete(&self, path: &str) -> Result<Value, HttpError> {
        self.request("DELETE", path, None).await
    }

    async fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, HttpError> {
        let payload = match body {
            Some(value) => {
                serde_json::to_vec(value).map_err(|err| HttpError::Protocol(err.to_string()))?
            }
            None => Vec::new(),
        };

        let mut request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nAccept: application/json\r\nConnection: close\r\n",
            self.endpoint.host_header
        );
        if body.is_some() {
            use std::fmt::Write as _;
            request.push_str("Content-Type: application/json\r\n");
            let _ = write!(request, "Content-Length: {}\r\n", payload.len());
        } else if method == "POST" || method == "PUT" {
            request.push_str("Content-Length: 0\r\n");
        }
        request.push_str("\r\n");

        let raw_response = timeout(self.timeout, async {
            let mut stream = TcpStream::connect(&self.endpoint.connect_addr)
                .await
                .map_err(|err| HttpError::ServerUnreachable {
                    url: self.endpoint.base_url.clone(),
                    reason: err.to_string(),
                })?;
            stream
                .write_all(request.as_bytes())
                .await
                .map_err(|err| HttpError::Protocol(err.to_string()))?;
            if !payload.is_empty() {
                stream
                    .write_all(&payload)
                    .await
                    .map_err(|err| HttpError::Protocol(err.to_string()))?;
            }
            let mut buffer = Vec::new();
            stream
                .read_to_end(&mut buffer)
                .await
                .map_err(|err| HttpError::Protocol(err.to_string()))?;
            Ok::<Vec<u8>, HttpError>(buffer)
        })
        .await
        .map_err(|_| HttpError::ServerUnreachable {
            url: self.endpoint.base_url.clone(),
            reason: "request timed out".to_owned(),
        })??;

        parse_response(&raw_response)
    }
}

fn parse_response(raw: &[u8]) -> Result<Value, HttpError> {
    let header_end = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| HttpError::Protocol("missing HTTP header terminator".to_owned()))?;
    let header_text = std::str::from_utf8(&raw[..header_end])
        .map_err(|err| HttpError::Protocol(err.to_string()))?;
    let mut lines = header_text.split("\r\n");
    let status_line = lines
        .next()
        .ok_or_else(|| HttpError::Protocol("empty HTTP response".to_owned()))?;
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .ok_or_else(|| HttpError::Protocol(format!("malformed status line: {status_line}")))?
        .parse()
        .map_err(|_| HttpError::Protocol(format!("invalid status code: {status_line}")))?;

    let is_chunked = lines.any(|line| {
        let lower = line.to_ascii_lowercase();
        lower.starts_with("transfer-encoding:") && lower.contains("chunked")
    });

    let body_slice = &raw[header_end + 4..];
    let body_bytes = if is_chunked {
        decode_chunked(body_slice)?
    } else {
        body_slice.to_vec()
    };

    if (200..300).contains(&status) {
        if status == 204 || body_bytes.iter().all(u8::is_ascii_whitespace) {
            return Ok(Value::Null);
        }
        return serde_json::from_slice(&body_bytes)
            .map_err(|err| HttpError::Protocol(format!("invalid JSON body: {err}")));
    }

    if let Ok(value) = serde_json::from_slice::<Value>(&body_bytes)
        && let (Some(code), Some(message)) = (
            value.get("code").and_then(Value::as_str),
            value.get("message").and_then(Value::as_str),
        )
    {
        return Err(HttpError::Api {
            status,
            code: code.to_owned(),
            message: message.to_owned(),
        });
    }

    let message = String::from_utf8_lossy(&body_bytes).trim().to_owned();
    Err(HttpError::Api {
        status,
        code: format!("http_{status}"),
        message,
    })
}

fn decode_chunked(mut input: &[u8]) -> Result<Vec<u8>, HttpError> {
    let mut output = Vec::new();
    loop {
        let line_end = input
            .windows(2)
            .position(|window| window == b"\r\n")
            .ok_or_else(|| HttpError::Protocol("malformed chunked encoding".to_owned()))?;
        let size_line = std::str::from_utf8(&input[..line_end])
            .map_err(|err| HttpError::Protocol(err.to_string()))?;
        let size_hex = size_line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_hex, 16)
            .map_err(|_| HttpError::Protocol(format!("invalid chunk size: {size_line}")))?;
        input = &input[line_end + 2..];
        if size == 0 {
            break;
        }
        if input.len() < size + 2 {
            return Err(HttpError::Protocol("truncated chunk body".to_owned()));
        }
        output.extend_from_slice(&input[..size]);
        input = &input[size + 2..];
    }
    Ok(output)
}

/// Percent-encodes a single URL path segment or query value.
#[must_use]
pub fn encode_component(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            use std::fmt::Write as _;
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_parse_and_ws_url() {
        let ep = Endpoint::parse("http://127.0.0.1:8080/").unwrap();
        assert_eq!(ep.connect_addr, "127.0.0.1:8080");
        assert_eq!(
            ep.events_ws_url(None, None),
            "ws://127.0.0.1:8080/api/v1/events?stream_id="
        );
        assert_eq!(
            ep.events_ws_url(Some("abc"), Some(42)),
            "ws://127.0.0.1:8080/api/v1/events?stream_id=abc&after_event_id=42"
        );
    }

    #[test]
    fn chunked_body_decodes_cleanly() {
        let raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n7\r\n{\"ok\":1\r\n1\r\n}\r\n0\r\n\r\n";
        let value = parse_response(raw).unwrap();
        assert_eq!(value["ok"], 1);
    }
}
