//! Resource loader: fetches `http://` URLs over TCP, either directly or
//! through a Tor SOCKS5 proxy, follows redirects and enforces size limits.
//!
//! **There is no TLS.** `https://` URLs (and redirects to them) fail with
//! [`LoadError::TlsNotImplemented`]; the loader never downgrades them to HTTP.
//! No cookies, cache, compression (it sends `Accept-Encoding: identity`),
//! connection reuse, or HTTP/2.
//!
//! Network-path rules:
//! - In [`NetworkMode::Tor`] every connection goes through the proxy and the
//!   host name is sent to the proxy (no local DNS). If the proxy cannot be
//!   used the load fails; there is never a direct fallback.
//! - In [`NetworkMode::Direct`], `.onion` names are refused (they would leak
//!   to the local resolver and cannot resolve anyway).
//! - Stream isolation: in Tor mode each top-level host gets its own SOCKS
//!   credentials, so Tor uses separate circuits for different sites.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use rustium_http::{parse_response_head, BodyDecoder, Framing, HttpError, Request};
use rustium_net::socks5::{self, Credentials, ProxyConfig, SocksError};
use rustium_url::{Host, Url, UrlError};

/// How connections are made.
#[derive(Debug, Clone)]
pub enum NetworkMode {
    /// Connect directly (local DNS).
    Direct,
    /// Connect through a Tor SOCKS5 proxy. `session` seeds stream isolation.
    Tor {
        /// The proxy to use.
        proxy: ProxyConfig,
        /// An identifier for this browsing session (not shared across sessions).
        session: String,
    },
}

/// Loader settings.
#[derive(Debug, Clone)]
pub struct LoaderConfig {
    /// Direct or Tor.
    pub mode: NetworkMode,
    /// Most redirects followed.
    pub max_redirects: u8,
    /// Largest accepted response body in bytes.
    pub max_body: u64,
    /// Connect, read and write timeout.
    pub timeout: Duration,
}

impl LoaderConfig {
    /// Direct mode, 10 redirects, 32 MiB bodies, 30 s timeouts.
    pub fn direct() -> LoaderConfig {
        LoaderConfig {
            mode: NetworkMode::Direct,
            max_redirects: 10,
            max_body: 32 * 1024 * 1024,
            timeout: Duration::from_secs(30),
        }
    }

    /// The same limits, through a proxy.
    pub fn tor(proxy: ProxyConfig, session: &str) -> LoaderConfig {
        LoaderConfig {
            mode: NetworkMode::Tor {
                proxy,
                session: session.to_string(),
            },
            ..LoaderConfig::direct()
        }
    }
}

/// A completed load.
#[derive(Debug, Clone)]
pub struct Response {
    /// The final URL after redirects.
    pub url: Url,
    /// Status code of the final response.
    pub status: u16,
    /// Headers of the final response.
    pub headers: Vec<(String, String)>,
    /// The decoded body.
    pub body: Vec<u8>,
    /// Every URL requested, in order, ending with `url`.
    pub chain: Vec<Url>,
}

/// Why a load failed.
#[derive(Debug)]
pub enum LoadError {
    /// The URL did not parse.
    BadUrl(UrlError),
    /// A scheme this loader does not handle.
    UnsupportedScheme(String),
    /// `https:` is not implemented (no TLS); nothing was sent.
    TlsNotImplemented,
    /// The URL has no host.
    NoHost,
    /// `.onion` names need Tor mode.
    OnionNeedsTor,
    /// Connecting directly failed.
    Connect(std::io::Error),
    /// The SOCKS proxy failed or refused.
    Proxy(SocksError),
    /// Malformed or refused HTTP message.
    Http(HttpError),
    /// Reading or writing failed.
    Io(std::io::Error),
    /// More redirects than allowed.
    TooManyRedirects,
    /// A redirect without a usable `Location`.
    BadRedirect,
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for LoadError {}

type RawResponse = (u16, Vec<(String, String)>, Vec<u8>);

/// Fetches resources.
#[derive(Debug, Clone)]
pub struct Loader {
    cfg: LoaderConfig,
}

fn connect_host(h: &Host) -> String {
    match h {
        Host::Ipv6(p) => Ipv6Addr::from(*p).to_string(),
        other => other.serialize(),
    }
}

impl Loader {
    /// Creates a loader.
    pub fn new(cfg: LoaderConfig) -> Loader {
        Loader { cfg }
    }

    /// GETs `url`, following redirects.
    pub fn fetch(&self, url: &str) -> Result<Response, LoadError> {
        let first = Url::parse(url, None).map_err(LoadError::BadUrl)?;
        let group = first.host().map(Host::serialize).unwrap_or_default();
        let mut current = first;
        let mut chain = vec![current.clone()];
        for _ in 0..=self.cfg.max_redirects {
            let (status, headers, body) = self.get_once(&current, &group)?;
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                let loc = headers
                    .iter()
                    .find(|(n, _)| n.eq_ignore_ascii_case("location"))
                    .map(|(_, v)| v.as_str())
                    .ok_or(LoadError::BadRedirect)?;
                current = Url::parse(loc, Some(&current)).map_err(|_| LoadError::BadRedirect)?;
                chain.push(current.clone());
                continue;
            }
            return Ok(Response {
                url: current,
                status,
                headers,
                body,
                chain,
            });
        }
        Err(LoadError::TooManyRedirects)
    }

    fn get_once(&self, url: &Url, group: &str) -> Result<RawResponse, LoadError> {
        match url.scheme() {
            "http" => {}
            "https" => return Err(LoadError::TlsNotImplemented),
            other => return Err(LoadError::UnsupportedScheme(other.to_string())),
        }
        let host = url.host().ok_or(LoadError::NoHost)?;
        let port = url.port().unwrap_or(80);
        let name = connect_host(host);
        if matches!(self.cfg.mode, NetworkMode::Direct) && socks5::is_onion_host(&name) {
            return Err(LoadError::OnionNeedsTor);
        }
        let mut stream = self.open(&name, port, group)?;
        let mut target = url.path();
        if target.is_empty() {
            target.push('/');
        }
        if let Some(q) = url.query() {
            target.push('?');
            target.push_str(q);
        }
        let req = Request::new("GET", &target, &url.host_with_port())
            .and_then(|r| r.header("Accept", "*/*"))
            .and_then(|r| r.header("Accept-Encoding", "identity"))
            .and_then(|r| r.header("Connection", "close"))
            .and_then(|r| r.header("User-Agent", "Rustium"))
            .map_err(LoadError::Http)?;
        stream.write_all(&req.serialize()).map_err(LoadError::Io)?;
        stream.flush().map_err(LoadError::Io)?;
        self.read_response(&mut stream)
    }

    fn open(&self, host: &str, port: u16, group: &str) -> Result<TcpStream, LoadError> {
        match &self.cfg.mode {
            NetworkMode::Tor { proxy, session } => {
                let creds = Credentials::isolated(session, group);
                socks5::connect(proxy, host, port, Some(&creds)).map_err(LoadError::Proxy)
            }
            NetworkMode::Direct => {
                let addrs: Vec<SocketAddr> = match host.parse::<IpAddr>() {
                    Ok(ip) => vec![SocketAddr::new(ip, port)],
                    Err(_) => (host, port)
                        .to_socket_addrs()
                        .map_err(LoadError::Connect)?
                        .collect(),
                };
                let mut last = None;
                for a in addrs {
                    match TcpStream::connect_timeout(&a, self.cfg.timeout) {
                        Ok(s) => {
                            s.set_read_timeout(Some(self.cfg.timeout))
                                .map_err(LoadError::Io)?;
                            s.set_write_timeout(Some(self.cfg.timeout))
                                .map_err(LoadError::Io)?;
                            return Ok(s);
                        }
                        Err(e) => last = Some(e),
                    }
                }
                Err(LoadError::Connect(last.unwrap_or_else(|| {
                    std::io::Error::new(std::io::ErrorKind::NotFound, "no addresses")
                })))
            }
        }
    }

    fn read_response(&self, stream: &mut TcpStream) -> Result<RawResponse, LoadError> {
        let mut buf: Vec<u8> = Vec::new();
        let mut chunk = [0u8; 8192];
        let (head, used) = loop {
            if let Some(parsed) = parse_response_head(&buf).map_err(LoadError::Http)? {
                break parsed;
            }
            let n = stream.read(&mut chunk).map_err(LoadError::Io)?;
            if n == 0 {
                return Err(LoadError::Http(HttpError::Truncated));
            }
            buf.extend_from_slice(&chunk[..n]);
        };
        let framing = Framing::of(&head, false).map_err(LoadError::Http)?;
        let mut dec = BodyDecoder::new(framing, self.cfg.max_body);
        let mut body = Vec::new();
        dec.feed(&buf[used..], &mut body).map_err(LoadError::Http)?;
        while !dec.is_done() {
            let n = stream.read(&mut chunk).map_err(LoadError::Io)?;
            if n == 0 {
                break;
            }
            dec.feed(&chunk[..n], &mut body).map_err(LoadError::Http)?;
        }
        dec.finish().map_err(LoadError::Http)?;
        Ok((head.status, head.headers, body))
    }
}
