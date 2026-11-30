//! Parsing response heads.

use crate::{is_token_byte, HttpError};

/// Largest accepted response head (status line plus headers).
pub const MAX_HEAD_BYTES: usize = 64 * 1024;
/// Most header lines accepted.
pub const MAX_HEADERS: usize = 100;

/// A parsed status line and headers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponseHead {
    /// 0 for HTTP/1.0, 1 for HTTP/1.1.
    pub minor_version: u8,
    /// Status code, 100-999.
    pub status: u16,
    /// Reason phrase (may be empty).
    pub reason: String,
    /// Headers in order; names keep their original case.
    pub headers: Vec<(String, String)>,
}

impl ResponseHead {
    /// The first header named `name` (ASCII case-insensitive).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// Every value of the header named `name`, in order.
    pub fn header_all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.headers
            .iter()
            .filter(move |(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

fn find_head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

/// Parses a response head from the start of `buf`.
///
/// Returns `Ok(None)` if the head is not complete yet (read more and call
/// again), or `Ok(Some((head, consumed)))` where `consumed` is the number of
/// bytes of `buf` the head used; the body starts there.
pub fn parse_response_head(buf: &[u8]) -> Result<Option<(ResponseHead, usize)>, HttpError> {
    let Some(end) = find_head_end(buf) else {
        return if buf.len() > MAX_HEAD_BYTES {
            Err(HttpError::HeadTooLarge)
        } else {
            Ok(None)
        };
    };
    if end + 4 > MAX_HEAD_BYTES {
        return Err(HttpError::HeadTooLarge);
    }
    let head = &buf[..end];
    let mut lines = head.split(|&b| b == b'\n');
    // Every line but the last must end with CR (split on LF leaves the CR).
    let mut split: Vec<&[u8]> = Vec::new();
    let all: Vec<&[u8]> = lines.by_ref().collect();
    for (i, l) in all.iter().enumerate() {
        if i + 1 < all.len() {
            match l.strip_suffix(b"\r") {
                Some(x) => split.push(x),
                None => return Err(HttpError::BadHeader), // bare LF
            }
        } else {
            split.push(l);
        }
    }
    if split.iter().any(|l| l.contains(&b'\r') || l.contains(&0)) {
        return Err(HttpError::BadHeader);
    }

    let (status, reason, minor_version) = parse_status_line(split[0])?;
    if split.len() - 1 > MAX_HEADERS {
        return Err(HttpError::TooManyHeaders);
    }
    let mut headers = Vec::with_capacity(split.len() - 1);
    for line in &split[1..] {
        if line.first().is_some_and(|b| *b == b' ' || *b == b'\t') {
            return Err(HttpError::ObsFold);
        }
        let colon = line
            .iter()
            .position(|&b| b == b':')
            .ok_or(HttpError::BadHeader)?;
        let name = &line[..colon];
        if name.is_empty() || !name.iter().copied().all(is_token_byte) {
            return Err(HttpError::BadHeader);
        }
        let value = trim_ows(&line[colon + 1..]);
        if value.iter().any(|&b| b != b'\t' && (b < b' ' || b == 0x7f)) {
            return Err(HttpError::BadHeader);
        }
        headers.push((
            String::from_utf8_lossy(name).into_owned(),
            String::from_utf8_lossy(value).into_owned(),
        ));
    }
    Ok(Some((
        ResponseHead {
            minor_version,
            status,
            reason,
            headers,
        },
        end + 4,
    )))
}

fn trim_ows(mut s: &[u8]) -> &[u8] {
    while let [b' ' | b'\t', rest @ ..] = s {
        s = rest;
    }
    while let [rest @ .., b' ' | b'\t'] = s {
        s = rest;
    }
    s
}

fn parse_status_line(line: &[u8]) -> Result<(u16, String, u8), HttpError> {
    let minor = match line.get(..8) {
        Some(b"HTTP/1.1") => 1,
        Some(b"HTTP/1.0") => 0,
        Some(v) if v.starts_with(b"HTTP/") => return Err(HttpError::UnsupportedVersion),
        _ => return Err(HttpError::BadStatusLine),
    };
    let rest = &line[8..];
    let rest = rest.strip_prefix(b" ").ok_or(HttpError::BadStatusLine)?;
    let code = rest.get(..3).ok_or(HttpError::BadStatusLine)?;
    if !code.iter().all(u8::is_ascii_digit) {
        return Err(HttpError::BadStatusLine);
    }
    let status = u16::from(code[0] - b'0') * 100
        + u16::from(code[1] - b'0') * 10
        + u16::from(code[2] - b'0');
    if status < 100 {
        return Err(HttpError::BadStatusLine);
    }
    let reason = &rest[3..];
    let reason = match reason {
        [] => &[][..],
        [b' ', r @ ..] => r,
        _ => return Err(HttpError::BadStatusLine),
    };
    if reason
        .iter()
        .any(|&b| b != b'\t' && (b < b' ' || b == 0x7f))
    {
        return Err(HttpError::BadStatusLine);
    }
    Ok((status, String::from_utf8_lossy(reason).into_owned(), minor))
}
