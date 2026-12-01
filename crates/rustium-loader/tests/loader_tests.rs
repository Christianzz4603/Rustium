//! Loader tests against real loopback sockets: a tiny HTTP server and a fake
//! SOCKS5 proxy. No test touches the internet.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use rustium_http::HttpError;
use rustium_loader::{LoadError, Loader, LoaderConfig};
use rustium_net::socks5::{ProxyConfig, SocksError};

fn read_request(s: &mut TcpStream) -> String {
    let mut buf = Vec::new();
    let mut b = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        if s.read(&mut b).unwrap_or(0) == 0 {
            break;
        }
        buf.push(b[0]);
    }
    String::from_utf8_lossy(&buf).into_owned()
}

/// Serves each canned response to one connection, in order; reports the
/// request text of each.
fn http_server(responses: Vec<Vec<u8>>) -> (SocketAddr, mpsc::Receiver<String>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for r in responses {
            let (mut s, _) = l.accept().unwrap();
            tx.send(read_request(&mut s)).unwrap();
            s.write_all(&r).unwrap();
        }
    });
    (addr, rx)
}

fn fast(mut c: LoaderConfig) -> LoaderConfig {
    c.timeout = Duration::from_secs(5);
    c
}

#[test]
fn fetches_a_body_and_sends_a_safe_request() {
    let (addr, rx) = http_server(vec![
        b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Type: text/plain\r\n\r\nhello".to_vec(),
    ]);
    let l = Loader::new(fast(LoaderConfig::direct()));
    let r = l.fetch(&format!("http://{addr}/a/b?x=1")).unwrap();
    assert_eq!((r.status, r.body.as_slice()), (200, &b"hello"[..]));
    let req = rx.recv().unwrap();
    assert!(req.starts_with("GET /a/b?x=1 HTTP/1.1\r\n"));
    assert!(req.contains(&format!("Host: {addr}\r\n")));
    assert!(req.contains("Accept-Encoding: identity\r\n"));
    assert!(req.contains("Connection: close\r\n"));
}

#[test]
fn decodes_chunked_and_close_delimited_bodies() {
    let (addr, _rx) = http_server(vec![
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n"
            .to_vec(),
        b"HTTP/1.0 200 OK\r\n\r\nuntil close".to_vec(),
    ]);
    let l = Loader::new(fast(LoaderConfig::direct()));
    assert_eq!(l.fetch(&format!("http://{addr}/")).unwrap().body, b"abcde");
    assert_eq!(
        l.fetch(&format!("http://{addr}/")).unwrap().body,
        b"until close"
    );
}

#[test]
fn follows_redirects_and_records_the_chain() {
    let (addr, rx) = http_server(vec![
        b"HTTP/1.1 302 Found\r\nLocation: /two\r\nContent-Length: 0\r\n\r\n".to_vec(),
        b"HTTP/1.1 301 Moved\r\nLocation: three?q=1\r\nContent-Length: 0\r\n\r\n".to_vec(),
        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec(),
    ]);
    let l = Loader::new(fast(LoaderConfig::direct()));
    let r = l.fetch(&format!("http://{addr}/one")).unwrap();
    assert_eq!(r.body, b"ok");
    assert_eq!(r.chain.len(), 3);
    assert_eq!(r.url.path(), "/three");
    assert_eq!(r.url.query(), Some("q=1"));
    let reqs: Vec<String> = rx.try_iter().collect();
    assert!(reqs[1].starts_with("GET /two "));
}

#[test]
fn redirect_loops_stop() {
    let one = b"HTTP/1.1 302 Found\r\nLocation: /\r\nContent-Length: 0\r\n\r\n".to_vec();
    let (addr, _rx) = http_server(vec![one; 4]);
    let mut c = fast(LoaderConfig::direct());
    c.max_redirects = 3;
    let e = Loader::new(c)
        .fetch(&format!("http://{addr}/"))
        .unwrap_err();
    assert!(matches!(e, LoadError::TooManyRedirects), "{e:?}");
}

#[test]
fn redirect_without_location_or_to_unsupported_scheme_fails() {
    let (addr, _rx) = http_server(vec![
        b"HTTP/1.1 302 Found\r\nContent-Length: 0\r\n\r\n".to_vec(),
        b"HTTP/1.1 302 Found\r\nLocation: ftp://x/\r\nContent-Length: 0\r\n\r\n".to_vec(),
    ]);
    let l = Loader::new(fast(LoaderConfig::direct()));
    assert!(matches!(
        l.fetch(&format!("http://{addr}/")),
        Err(LoadError::BadRedirect)
    ));
    assert!(matches!(
        l.fetch(&format!("http://{addr}/")),
        Err(LoadError::UnsupportedScheme(_))
    ));
}

#[test]
fn https_is_refused_and_never_downgraded() {
    let l = Loader::new(fast(LoaderConfig::direct()));
    assert!(matches!(
        l.fetch("https://example.test/"),
        Err(LoadError::TlsNotImplemented)
    ));
    // A redirect to https stops there too, and never requests plain http.
    let (addr, rx) = http_server(vec![
        b"HTTP/1.1 302 Found\r\nLocation: https://example.test/x\r\nContent-Length: 0\r\n\r\n"
            .to_vec(),
    ]);
    assert!(matches!(
        l.fetch(&format!("http://{addr}/")),
        Err(LoadError::TlsNotImplemented)
    ));
    assert_eq!(rx.try_iter().count(), 1);
}

#[test]
fn limits_and_bad_messages() {
    let (addr, _rx) = http_server(vec![
        b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nxx".to_vec(),
        b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec(),
        b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nshort".to_vec(),
    ]);
    let mut c = fast(LoaderConfig::direct());
    c.max_body = 10;
    let l = Loader::new(c);
    let url = format!("http://{addr}/");
    assert!(matches!(
        l.fetch(&url),
        Err(LoadError::Http(HttpError::BodyTooLarge))
    ));
    assert!(matches!(
        l.fetch(&url),
        Err(LoadError::Http(HttpError::AmbiguousFraming))
    ));
    assert!(matches!(
        l.fetch(&url),
        Err(LoadError::Http(HttpError::Truncated))
    ));
}

#[test]
fn onion_names_are_refused_without_tor() {
    let l = Loader::new(fast(LoaderConfig::direct()));
    assert!(matches!(
        l.fetch("http://abcdefghijklmnop.onion/"),
        Err(LoadError::OnionNeedsTor)
    ));
}

/// A fake SOCKS5 proxy: accepts user/password auth, records the CONNECT
/// target and credentials, then answers one HTTP request itself.
fn socks_server(connections: usize) -> (SocketAddr, mpsc::Receiver<(String, u16, Vec<u8>)>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for _ in 0..connections {
            let (mut s, _) = l.accept().unwrap();
            let mut hdr = [0u8; 2];
            s.read_exact(&mut hdr).unwrap();
            let mut methods = vec![0u8; hdr[1] as usize];
            s.read_exact(&mut methods).unwrap();
            assert!(methods.contains(&2), "must offer user/password auth");
            s.write_all(&[5, 2]).unwrap();
            let mut v = [0u8; 2];
            s.read_exact(&mut v).unwrap();
            let mut user = vec![0u8; v[1] as usize];
            s.read_exact(&mut user).unwrap();
            let mut pl = [0u8; 1];
            s.read_exact(&mut pl).unwrap();
            let mut pass = vec![0u8; pl[0] as usize];
            s.read_exact(&mut pass).unwrap();
            s.write_all(&[1, 0]).unwrap();
            let mut req = [0u8; 4];
            s.read_exact(&mut req).unwrap();
            assert_eq!(req[3], 3, "host must be sent as a domain name");
            let mut len = [0u8; 1];
            s.read_exact(&mut len).unwrap();
            let mut name = vec![0u8; len[0] as usize];
            s.read_exact(&mut name).unwrap();
            let mut port = [0u8; 2];
            s.read_exact(&mut port).unwrap();
            s.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap();
            let http = read_request(&mut s);
            assert!(http.starts_with("GET / HTTP/1.1\r\n"));
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                .unwrap();
            tx.send((
                String::from_utf8(name).unwrap(),
                u16::from_be_bytes(port),
                [user, pass].concat(),
            ))
            .unwrap();
        }
    });
    (addr, rx)
}

#[test]
fn tor_mode_sends_the_name_to_the_proxy_and_isolates_by_site() {
    let (proxy_addr, rx) = socks_server(3);
    let proxy = ProxyConfig {
        addr: proxy_addr,
        allow_remote_proxy: false,
        timeout: Duration::from_secs(5),
    };
    let l = Loader::new(LoaderConfig::tor(proxy, "session-1"));
    // These names do not exist: reaching them proves no local DNS was used.
    assert_eq!(l.fetch("http://one.invalid/").unwrap().body, b"ok");
    assert_eq!(l.fetch("http://two.invalid:8080/").unwrap().body, b"ok");
    assert_eq!(l.fetch("http://one.invalid/").unwrap().body, b"ok");
    let a = rx.recv().unwrap();
    let b = rx.recv().unwrap();
    let c = rx.recv().unwrap();
    assert_eq!((a.0.as_str(), a.1), ("one.invalid", 80));
    assert_eq!((b.0.as_str(), b.1), ("two.invalid", 8080));
    assert!(!a.2.is_empty());
    assert_ne!(
        a.2, b.2,
        "different sites must not share a circuit identity"
    );
    assert_eq!(a.2, c.2, "the same site keeps one identity");
}

#[test]
fn tor_mode_fails_closed_with_no_direct_fallback() {
    // A real server the loader could reach directly.
    let target = TcpListener::bind("127.0.0.1:0").unwrap();
    target.set_nonblocking(true).unwrap();
    let url = format!("http://{}/", target.local_addr().unwrap());
    // Proxy port that nothing listens on.
    let dead = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap()
    };
    let mk = |addr, remote| ProxyConfig {
        addr,
        allow_remote_proxy: remote,
        timeout: Duration::from_secs(2),
    };
    let l = Loader::new(LoaderConfig::tor(mk(dead, false), "s"));
    assert!(matches!(l.fetch(&url), Err(LoadError::Proxy(_))));
    // A non-loopback proxy is refused outright.
    let remote: SocketAddr = "192.0.2.1:9050".parse().unwrap();
    let l = Loader::new(LoaderConfig::tor(mk(remote, false), "s"));
    assert!(matches!(
        l.fetch(&url),
        Err(LoadError::Proxy(SocksError::RemoteProxyNotAllowed))
    ));
    // Neither attempt reached the target directly.
    assert!(target.accept().is_err(), "target must see no connection");
}
