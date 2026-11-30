//! HTTP/1.1 message layer: writing requests, parsing response heads and
//! decoding bodies. It works on bytes only: no sockets, no TLS, no redirects,
//! no cache, no content-encoding (gzip/br), no HTTP/2.
//!
//! Safety rules enforced here:
//! - Header names and values with CR, LF or NUL are refused (no header
//!   injection); request targets and hosts cannot contain spaces or controls.
//! - A response with both `Content-Length` and `Transfer-Encoding`, with
//!   conflicting `Content-Length` values, or with a transfer coding other than
//!   a final `chunked`, is refused (request-smuggling style ambiguity).
//! - Head size, header count, trailer size and body size are all capped.
//! - Obsolete line folding and bare LF line endings are refused.

mod body;
mod head;
mod request;

pub use body::{BodyDecoder, Framing};
pub use head::{parse_response_head, ResponseHead, MAX_HEADERS, MAX_HEAD_BYTES};
pub use request::Request;

/// Why a message was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpError {
    /// The response head is larger than [`MAX_HEAD_BYTES`].
    HeadTooLarge,
    /// More than [`MAX_HEADERS`] header lines.
    TooManyHeaders,
    /// Malformed status line.
    BadStatusLine,
    /// Not HTTP/1.0 or HTTP/1.1.
    UnsupportedVersion,
    /// Malformed header line, name or value.
    BadHeader,
    /// Obsolete line folding (continuation line).
    ObsFold,
    /// `Content-Length` is not a number, or values disagree.
    BadContentLength,
    /// Both `Content-Length` and `Transfer-Encoding` were sent.
    AmbiguousFraming,
    /// A transfer coding other than a final `chunked`.
    UnsupportedTransferEncoding,
    /// Malformed chunked body.
    BadChunk,
    /// The body is larger than the allowed maximum.
    BodyTooLarge,
    /// The connection ended before the body was complete.
    Truncated,
    /// A request part (method, target, host, header) is invalid.
    BadRequest,
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for HttpError {}

/// RFC 9110 `tchar`: allowed in method and header names.
pub(crate) fn is_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}
