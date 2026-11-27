//! Networking for the Rustium engine.
//!
//! Scope today: a SOCKS5 client ([`socks5`]) meant for talking to a Tor
//! daemon's SOCKS port. There is no HTTP, no TLS, no URL parser and no
//! resolver yet (see docs/ROADMAP.md and docs/PRIVACY.md).
//!
//! Design rules for anything built on this crate:
//! - Names are never resolved locally; they are sent to the proxy (SOCKS5
//!   "domain" address type), so DNS cannot leak around Tor.
//! - If the proxy is unreachable or refuses, the connection fails. There is
//!   no fallback to a direct connection.

pub mod socks5;
