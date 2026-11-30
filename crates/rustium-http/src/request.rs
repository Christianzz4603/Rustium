//! Writing requests.

use crate::{is_token_byte, HttpError};

/// A request to serialize. `Host`, `Content-Length` and `Transfer-Encoding`
/// are managed by the writer and cannot be set as headers.
#[derive(Debug, Clone)]
pub struct Request {
    method: String,
    target: String,
    host: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    /// Creates a request. `target` is the origin-form path and query
    /// (`/a?b=c`); `host` is the authority for the `Host` header.
    pub fn new(method: &str, target: &str, host: &str) -> Result<Request, HttpError> {
        let ok_method = !method.is_empty() && method.bytes().all(is_token_byte);
        let ok_target = target.starts_with('/') && target.bytes().all(|b| b > b' ' && b != 0x7f);
        let ok_host = !host.is_empty()
            && host
                .bytes()
                .all(|b| b > b' ' && b != 0x7f && !matches!(b, b'/' | b'@' | b'\\' | b'?' | b'#'));
        if ok_method && ok_target && ok_host {
            Ok(Request {
                method: method.to_string(),
                target: target.to_string(),
                host: host.to_string(),
                headers: Vec::new(),
                body: Vec::new(),
            })
        } else {
            Err(HttpError::BadRequest)
        }
    }

    /// Adds a header. Names must be tokens; values may not contain CR, LF or
    /// NUL or other control characters (tab is allowed).
    pub fn header(mut self, name: &str, value: &str) -> Result<Request, HttpError> {
        let lower = name.to_ascii_lowercase();
        let managed = matches!(
            lower.as_str(),
            "host" | "content-length" | "transfer-encoding"
        );
        let ok_value = value
            .bytes()
            .all(|b| b == b'\t' || (b >= b' ' && b != 0x7f));
        if name.is_empty() || !name.bytes().all(is_token_byte) || managed || !ok_value {
            return Err(HttpError::BadRequest);
        }
        self.headers
            .push((name.to_string(), value.trim().to_string()));
        Ok(self)
    }

    /// Sets the body; `Content-Length` is written automatically.
    pub fn body(mut self, body: Vec<u8>) -> Request {
        self.body = body;
        self
    }

    /// The exact bytes to send.
    pub fn serialize(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(128 + self.body.len());
        out.extend_from_slice(
            format!(
                "{} {} HTTP/1.1\r\nHost: {}\r\n",
                self.method, self.target, self.host
            )
            .as_bytes(),
        );
        for (n, v) in &self.headers {
            out.extend_from_slice(format!("{n}: {v}\r\n").as_bytes());
        }
        if !self.body.is_empty() || matches!(self.method.as_str(), "POST" | "PUT" | "PATCH") {
            out.extend_from_slice(format!("Content-Length: {}\r\n", self.body.len()).as_bytes());
        }
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(&self.body);
        out
    }
}
