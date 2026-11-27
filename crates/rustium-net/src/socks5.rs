//! SOCKS5 client (RFC 1928) with username/password auth (RFC 1929), aimed at
//! Tor. Written from memory of the RFCs and of Tor's SOCKS extensions
//! document; it has been tested only against in-memory and loopback fakes, not
//! against a real Tor daemon.
//!
//! Only the CONNECT command is implemented. Tor's RESOLVE extensions are not.

use std::fmt;
use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::time::Duration;

/// Username/password sent to the proxy. Tor keeps streams that use different
/// credentials on different circuits (its default `IsolateSOCKSAuth`), so the
/// embedder chooses them per isolation group, for example per top-level site.
#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    /// Username, 1 to 255 bytes.
    pub username: Vec<u8>,
    /// Password, 0 to 255 bytes.
    pub password: Vec<u8>,
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Never print the isolation key into logs.
        f.write_str("Credentials(..)")
    }
}

impl Credentials {
    /// Credentials that put streams with the same `group` on one circuit and
    /// streams with different groups on different circuits. `session` should
    /// differ between browsing sessions so a "new identity" gets fresh circuits.
    pub fn isolated(session: &str, group: &str) -> Self {
        Credentials {
            username: b"rustium".to_vec(),
            password: format!("{session}:{group}")
                .into_bytes()
                .into_iter()
                .take(255)
                .collect(),
        }
    }
}

/// Where the proxy connected to, as it reports it (usually not meaningful for Tor).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoundAddr {
    /// IPv4 or IPv6 address and port.
    Ip(SocketAddr),
    /// Domain name and port.
    Domain(String, u16),
}

/// Why a SOCKS5 exchange failed.
#[derive(Debug)]
pub enum SocksError {
    /// I/O error, including timeouts and a closed connection.
    Io(io::Error),
    /// The target host name cannot be sent (empty, too long, control characters).
    InvalidHost,
    /// Credentials do not fit RFC 1929 (username 1..=255 bytes, password <= 255).
    InvalidCredentials,
    /// The proxy replied with something that is not SOCKS5.
    Protocol(&'static str),
    /// The proxy accepts none of the offered authentication methods.
    NoAcceptableAuth,
    /// The proxy rejected the credentials.
    AuthFailed,
    /// The proxy refused the CONNECT request.
    Refused(Reply),
    /// Refusing to use a proxy that is not on a loopback address.
    RemoteProxyNotAllowed,
}

impl fmt::Display for SocksError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SocksError::Io(e) => write!(f, "proxy I/O error: {e}"),
            SocksError::InvalidHost => f.write_str("invalid target host name"),
            SocksError::InvalidCredentials => f.write_str("invalid proxy credentials"),
            SocksError::Protocol(m) => write!(f, "SOCKS protocol error: {m}"),
            SocksError::NoAcceptableAuth => f.write_str("proxy accepts no offered auth method"),
            SocksError::AuthFailed => f.write_str("proxy rejected the credentials"),
            SocksError::Refused(r) => write!(f, "proxy refused the connection: {r:?}"),
            SocksError::RemoteProxyNotAllowed => {
                f.write_str("proxy address is not loopback and remote proxies are not allowed")
            }
        }
    }
}

impl std::error::Error for SocksError {}

impl From<io::Error> for SocksError {
    fn from(e: io::Error) -> Self {
        SocksError::Io(e)
    }
}

/// A SOCKS5 reply code (REP field), including Tor's onion-service extensions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reply {
    /// 0x01
    GeneralFailure,
    /// 0x02
    NotAllowed,
    /// 0x03
    NetworkUnreachable,
    /// 0x04
    HostUnreachable,
    /// 0x05
    ConnectionRefused,
    /// 0x06
    TtlExpired,
    /// 0x07
    CommandNotSupported,
    /// 0x08
    AddressTypeNotSupported,
    /// 0xF0 (Tor): onion service descriptor cannot be found.
    OnionDescriptorNotFound,
    /// 0xF1 (Tor): onion service descriptor is invalid.
    OnionDescriptorInvalid,
    /// 0xF2 (Tor): onion service introduction failed.
    OnionIntroductionFailed,
    /// 0xF3 (Tor): onion service rendezvous failed.
    OnionRendezvousFailed,
    /// 0xF4 (Tor): onion service needs client authorization.
    OnionMissingClientAuth,
    /// 0xF5 (Tor): the client authorization is wrong.
    OnionWrongClientAuth,
    /// 0xF6 (Tor): the onion address is invalid.
    OnionInvalidAddress,
    /// 0xF7 (Tor): onion service introduction timed out.
    OnionIntroductionTimedOut,
    /// Any other non-zero code.
    Other(u8),
}

impl Reply {
    /// Maps a non-zero REP byte.
    pub fn from_code(code: u8) -> Reply {
        match code {
            1 => Reply::GeneralFailure,
            2 => Reply::NotAllowed,
            3 => Reply::NetworkUnreachable,
            4 => Reply::HostUnreachable,
            5 => Reply::ConnectionRefused,
            6 => Reply::TtlExpired,
            7 => Reply::CommandNotSupported,
            8 => Reply::AddressTypeNotSupported,
            0xF0 => Reply::OnionDescriptorNotFound,
            0xF1 => Reply::OnionDescriptorInvalid,
            0xF2 => Reply::OnionIntroductionFailed,
            0xF3 => Reply::OnionRendezvousFailed,
            0xF4 => Reply::OnionMissingClientAuth,
            0xF5 => Reply::OnionWrongClientAuth,
            0xF6 => Reply::OnionInvalidAddress,
            0xF7 => Reply::OnionIntroductionTimedOut,
            c => Reply::Other(c),
        }
    }
}

/// True for names under the `.onion` special-use TLD (case-insensitive, with or
/// without a trailing dot). Such names must only ever be sent to Tor.
pub fn is_onion_host(host: &str) -> bool {
    let h = host.strip_suffix('.').unwrap_or(host);
    h.len() >= 6 && h[h.len() - 6..].eq_ignore_ascii_case(".onion")
}

fn valid_host(host: &str) -> bool {
    !host.is_empty() && host.len() <= 255 && !host.bytes().any(|b| b <= 0x20 || b == 0x7f)
}

/// Runs the SOCKS5 greeting, optional auth and CONNECT over `stream`.
/// `host` is sent as a name (never resolved here) unless it is an IP literal.
pub fn handshake<S: Read + Write>(
    stream: &mut S,
    host: &str,
    port: u16,
    creds: Option<&Credentials>,
) -> Result<BoundAddr, SocksError> {
    if !valid_host(host) {
        return Err(SocksError::InvalidHost);
    }
    if let Some(c) = creds {
        if c.username.is_empty() || c.username.len() > 255 || c.password.len() > 255 {
            return Err(SocksError::InvalidCredentials);
        }
    }
    // Greeting: offer only the method we can actually use.
    let method = if creds.is_some() { 0x02 } else { 0x00 };
    stream.write_all(&[5, 1, method])?;
    let mut rep = [0u8; 2];
    stream.read_exact(&mut rep)?;
    if rep[0] != 5 {
        return Err(SocksError::Protocol("bad version in method reply"));
    }
    if rep[1] == 0xFF {
        return Err(SocksError::NoAcceptableAuth);
    }
    if rep[1] != method {
        return Err(SocksError::Protocol(
            "proxy chose a method we did not offer",
        ));
    }
    if let Some(c) = creds {
        let mut m = vec![1, c.username.len() as u8];
        m.extend_from_slice(&c.username);
        m.push(c.password.len() as u8);
        m.extend_from_slice(&c.password);
        stream.write_all(&m)?;
        let mut a = [0u8; 2];
        stream.read_exact(&mut a)?;
        if a[0] != 1 {
            return Err(SocksError::Protocol("bad version in auth reply"));
        }
        if a[1] != 0 {
            return Err(SocksError::AuthFailed);
        }
    }
    // CONNECT request.
    let mut req = vec![5, 1, 0];
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(a)) => {
            req.push(1);
            req.extend_from_slice(&a.octets());
        }
        Ok(IpAddr::V6(a)) => {
            req.push(4);
            req.extend_from_slice(&a.octets());
        }
        Err(_) => {
            req.push(3);
            req.push(host.len() as u8);
            req.extend_from_slice(host.as_bytes());
        }
    }
    req.extend_from_slice(&port.to_be_bytes());
    stream.write_all(&req)?;
    let mut h = [0u8; 4];
    stream.read_exact(&mut h)?;
    if h[0] != 5 {
        return Err(SocksError::Protocol("bad version in connect reply"));
    }
    if h[1] != 0 {
        return Err(SocksError::Refused(Reply::from_code(h[1])));
    }
    let bound = match h[3] {
        1 => {
            let mut b = [0u8; 6];
            stream.read_exact(&mut b)?;
            let ip = IpAddr::from([b[0], b[1], b[2], b[3]]);
            BoundAddr::Ip(SocketAddr::new(ip, u16::from_be_bytes([b[4], b[5]])))
        }
        4 => {
            let mut b = [0u8; 18];
            stream.read_exact(&mut b)?;
            let mut o = [0u8; 16];
            o.copy_from_slice(&b[..16]);
            BoundAddr::Ip(SocketAddr::new(
                IpAddr::from(o),
                u16::from_be_bytes([b[16], b[17]]),
            ))
        }
        3 => {
            let mut n = [0u8; 1];
            stream.read_exact(&mut n)?;
            let mut b = vec![0u8; n[0] as usize + 2];
            stream.read_exact(&mut b)?;
            let port = u16::from_be_bytes([b[b.len() - 2], b[b.len() - 1]]);
            b.truncate(b.len() - 2);
            BoundAddr::Domain(String::from_utf8_lossy(&b).into_owned(), port)
        }
        _ => return Err(SocksError::Protocol("unknown address type in reply")),
    };
    Ok(bound)
}

/// How to reach the proxy.
#[derive(Debug, Clone)]
pub struct ProxyConfig {
    /// The proxy's address. Tor's default SOCKS port is 127.0.0.1:9050
    /// (Tor Browser's bundled tor uses 9150).
    pub addr: SocketAddr,
    /// Allow a proxy that is not on a loopback address. Off by default: a
    /// remote proxy sees all your traffic and is not what "use Tor" means.
    pub allow_remote_proxy: bool,
    /// Timeout for connecting to the proxy and for each read and write.
    pub timeout: Duration,
}

impl ProxyConfig {
    /// Defaults for a local Tor daemon on `127.0.0.1:9050`, 30 s timeout.
    pub fn local_tor() -> Self {
        ProxyConfig {
            addr: SocketAddr::from(([127, 0, 0, 1], 9050)),
            allow_remote_proxy: false,
            timeout: Duration::from_secs(30),
        }
    }
}

/// Connects to `host:port` through the proxy and returns the tunnelled stream.
/// Fails closed: any error means no connection, never a direct one.
pub fn connect(
    cfg: &ProxyConfig,
    host: &str,
    port: u16,
    creds: Option<&Credentials>,
) -> Result<TcpStream, SocksError> {
    if !cfg.addr.ip().is_loopback() && !cfg.allow_remote_proxy {
        return Err(SocksError::RemoteProxyNotAllowed);
    }
    let mut s = TcpStream::connect_timeout(&cfg.addr, cfg.timeout)?;
    s.set_read_timeout(Some(cfg.timeout))?;
    s.set_write_timeout(Some(cfg.timeout))?;
    s.set_nodelay(true)?;
    handshake(&mut s, host, port, creds)?;
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::net::TcpListener;

    /// Replays canned proxy bytes and records what the client wrote.
    struct Mock {
        input: Cursor<Vec<u8>>,
        out: Vec<u8>,
    }
    impl Read for Mock {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
            self.input.read(b)
        }
    }
    impl Write for Mock {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.out.extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    fn mock(reply: &[u8]) -> Mock {
        Mock {
            input: Cursor::new(reply.to_vec()),
            out: Vec::new(),
        }
    }

    #[test]
    fn sends_hostname_not_an_address() {
        let mut m = mock(&[5, 0, 5, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
        let b = handshake(&mut m, "example.com", 443, None).unwrap();
        assert_eq!(b, BoundAddr::Ip(SocketAddr::from(([0, 0, 0, 0], 0))));
        let mut want = vec![5, 1, 0, 5, 1, 0, 3, 11];
        want.extend_from_slice(b"example.com");
        want.extend_from_slice(&443u16.to_be_bytes());
        assert_eq!(m.out, want);
    }

    #[test]
    fn onion_names_are_sent_as_names() {
        let mut m = mock(&[5, 0, 5, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
        handshake(&mut m, "abcdefghijklmnop.onion", 80, None).unwrap();
        assert_eq!(m.out[6], 3);
        assert!(is_onion_host("A.ONION."));
        assert!(!is_onion_host("onion"));
        assert!(!is_onion_host("example.com"));
    }

    #[test]
    fn ip_literals_use_address_types() {
        let mut m = mock(&[5, 0, 5, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
        handshake(&mut m, "10.1.2.3", 80, None).unwrap();
        assert_eq!(&m.out[3..], &[5, 1, 0, 1, 10, 1, 2, 3, 0, 80]);
        let mut m = mock(&[5, 0, 5, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
        handshake(&mut m, "::1", 80, None).unwrap();
        assert_eq!(m.out[6], 4);
    }

    #[test]
    fn username_password_auth_is_sent() {
        let c = Credentials::isolated("s1", "example.com");
        let mut m = mock(&[5, 2, 1, 0, 5, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
        handshake(&mut m, "a.example", 80, Some(&c)).unwrap();
        assert_eq!(&m.out[..3], &[5, 1, 2]);
        assert_eq!(m.out[3], 1);
        assert_eq!(m.out[4] as usize, c.username.len());
        assert_eq!(format!("{c:?}"), "Credentials(..)");
    }

    #[test]
    fn different_groups_get_different_credentials() {
        let a = Credentials::isolated("s", "a.com");
        let b = Credentials::isolated("s", "b.com");
        let c = Credentials::isolated("t", "a.com");
        assert!(a != b && a != c);
        assert_eq!(a, Credentials::isolated("s", "a.com"));
    }

    #[test]
    fn auth_failure_and_no_method() {
        let c = Credentials::isolated("s", "g");
        let mut m = mock(&[5, 2, 1, 1]);
        assert!(matches!(
            handshake(&mut m, "a.b", 1, Some(&c)),
            Err(SocksError::AuthFailed)
        ));
        let mut m = mock(&[5, 0xFF]);
        assert!(matches!(
            handshake(&mut m, "a.b", 1, None),
            Err(SocksError::NoAcceptableAuth)
        ));
    }

    #[test]
    fn refusal_codes_including_tor_extensions() {
        for (code, want) in [
            (5u8, Reply::ConnectionRefused),
            (0xF0, Reply::OnionDescriptorNotFound),
            (0xF6, Reply::OnionInvalidAddress),
            (0x99, Reply::Other(0x99)),
        ] {
            let mut m = mock(&[5, 0, 5, code, 0, 1, 0, 0, 0, 0, 0, 0]);
            match handshake(&mut m, "a.b", 1, None) {
                Err(SocksError::Refused(r)) => assert_eq!(r, want),
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn bad_input_is_rejected_before_anything_is_sent() {
        for host in ["", "a b", "a\0b", &"x".repeat(256)] {
            let mut m = mock(&[]);
            assert!(matches!(
                handshake(&mut m, host, 1, None),
                Err(SocksError::InvalidHost)
            ));
            assert!(m.out.is_empty());
        }
        let bad = Credentials {
            username: vec![],
            password: vec![],
        };
        let mut m = mock(&[]);
        assert!(matches!(
            handshake(&mut m, "a.b", 1, Some(&bad)),
            Err(SocksError::InvalidCredentials)
        ));
        assert!(m.out.is_empty());
    }

    #[test]
    fn truncated_and_wrong_version_replies_fail() {
        let mut m = mock(&[5, 0, 5, 0, 0, 3, 9, b'a']);
        assert!(matches!(
            handshake(&mut m, "a.b", 1, None),
            Err(SocksError::Io(_))
        ));
        let mut m = mock(&[4, 0]);
        assert!(matches!(
            handshake(&mut m, "a.b", 1, None),
            Err(SocksError::Protocol(_))
        ));
    }

    #[test]
    fn domain_bound_address_is_parsed() {
        let mut m = mock(&[5, 0, 5, 0, 0, 3, 3, b'a', b'.', b'b', 1, 187]);
        assert_eq!(
            handshake(&mut m, "x.y", 1, None).unwrap(),
            BoundAddr::Domain("a.b".into(), 443)
        );
    }

    #[test]
    fn remote_proxy_is_refused_by_default() {
        let mut cfg = ProxyConfig::local_tor();
        cfg.addr = SocketAddr::from(([203, 0, 113, 5], 9050));
        assert!(matches!(
            connect(&cfg, "a.b", 80, None),
            Err(SocksError::RemoteProxyNotAllowed)
        ));
    }

    #[test]
    fn unreachable_proxy_fails_instead_of_going_direct() {
        // Bind then drop to get a loopback port nothing listens on.
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let mut cfg = ProxyConfig::local_tor();
        cfg.addr = SocketAddr::from(([127, 0, 0, 1], port));
        cfg.timeout = Duration::from_secs(2);
        assert!(matches!(
            connect(&cfg, "a.b", 80, None),
            Err(SocksError::Io(_))
        ));
    }

    #[test]
    fn connect_talks_to_a_loopback_fake_proxy() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut g = [0u8; 3];
            s.read_exact(&mut g).unwrap();
            assert_eq!(g, [5, 1, 0]);
            s.write_all(&[5, 0]).unwrap();
            let mut r = [0u8; 4 + 1 + 9 + 2];
            s.read_exact(&mut r).unwrap();
            assert_eq!(&r[..5], &[5, 1, 0, 3, 9]);
            assert_eq!(&r[5..14], b"test.test");
            s.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap();
            s.write_all(b"hi").unwrap();
        });
        let mut cfg = ProxyConfig::local_tor();
        cfg.addr = addr;
        let mut s = connect(&cfg, "test.test", 80, None).unwrap();
        let mut buf = [0u8; 2];
        s.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"hi");
        t.join().unwrap();
    }
}
