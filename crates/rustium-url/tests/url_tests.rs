//! Hand-written tests for the URL parser (the WPT vectors run in tools/url-runner).

use rustium_url::{Host, Url, UrlError};

fn p(s: &str) -> Url {
    Url::parse(s, None).unwrap_or_else(|e| panic!("{s}: {e}"))
}

#[test]
fn basics_and_serialization() {
    let u = p("HTTP://User:Pa%20ss@EXAMPLE.com:8080/a/./b/../c?x=1 2#frag ment");
    assert_eq!(u.scheme(), "http");
    assert_eq!(u.username(), "User");
    assert_eq!(u.password(), "Pa%20ss");
    assert_eq!(u.host(), Some(&Host::Domain("example.com".into())));
    assert_eq!(u.port(), Some(8080));
    assert_eq!(
        u.href(),
        "http://User:Pa%20ss@example.com:8080/a/c?x=1%202#frag%20ment"
    );
    assert_eq!(p("http://example.com:80/").port(), None);
    assert_eq!(p("https://example.com").href(), "https://example.com/");
}

#[test]
fn relative_resolution() {
    let base = p("http://example.org/a/b/c?q#f");
    let r = |s: &str| Url::parse(s, Some(&base)).unwrap().href();
    assert_eq!(r("d"), "http://example.org/a/b/d");
    assert_eq!(r("../d"), "http://example.org/a/d");
    assert_eq!(r("/d"), "http://example.org/d");
    assert_eq!(r("//other.net/x"), "http://other.net/x");
    assert_eq!(r("?z"), "http://example.org/a/b/c?z");
    assert_eq!(r("#h"), "http://example.org/a/b/c?q#h");
    assert_eq!(r(""), "http://example.org/a/b/c?q");
}

#[test]
fn hosts() {
    assert_eq!(p("http://0x7f.1/").host(), Some(&Host::Ipv4(0x7f00_0001)));
    assert_eq!(p("http://[::1]/").href(), "http://[::1]/");
    assert_eq!(
        p("http://[2001:db8:0:0:1:0:0:1]/").href(),
        "http://[2001:db8::1:0:0:1]/"
    );
    assert_eq!(
        p("http://[::ffff:1.2.3.4]/").href(),
        "http://[::ffff:102:304]/"
    );
    assert!(Url::parse("http://256.1.1.1/", None).is_err());
    assert!(Url::parse("http://a b/", None).is_err());
    assert!(Url::parse("http://[::1/", None).is_err());
    assert!(Url::parse("http://a:99999/", None).is_err());
}

#[test]
fn no_idna_is_reported_not_guessed() {
    assert_eq!(
        Url::parse("http://münchen.de/", None),
        Err(UrlError::Unsupported)
    );
}

#[test]
fn opaque_and_file_urls() {
    assert_eq!(p("mailto:a@b.c?subject=x").path(), "a@b.c");
    assert_eq!(
        p("data:text/plain,hi there").href(),
        "data:text/plain,hi there"
    );
    assert_eq!(p("file:///C:/a/../b").href(), "file:///C:/b");
    assert_eq!(p("file://localhost/x").href(), "file:///x");
    assert_eq!(p("javascript:alert(1)").origin(), "null");
    assert_eq!(
        p("https://example.com:444/x").origin(),
        "https://example.com:444"
    );
}

#[test]
fn whitespace_and_controls_are_stripped() {
    assert_eq!(
        p("  \thttp://exa\nmple.com/\r\n ").href(),
        "http://example.com/"
    );
}

#[test]
fn deep_paths_and_seeded_fuzz_never_panic() {
    let long = format!("http://h/{}", "a/../".repeat(100_000));
    assert_eq!(p(&long).href(), "http://h/");
    let pool = [
        "http", "file", ":", "/", "//", "\\", "@", "[", "]", "::", "1", ".", "..", "%", "%2e", "?",
        "#", "a", " ", "\u{e9}", "0x", "999999",
    ];
    let base = p("http://example.org/a/b");
    let mut seed: u64 = 31;
    for _ in 0..20_000 {
        let mut s = String::new();
        for _ in 0..(seed % 14) {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            s.push_str(pool[(seed >> 33) as usize % pool.len()]);
        }
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let _ = Url::parse(&s, None);
        if let Ok(u) = Url::parse(&s, Some(&base)) {
            // Re-parsing a serialization must be stable.
            let h = u.href();
            assert_eq!(
                Url::parse(&h, None).map(|x| x.href()),
                Ok(h.clone()),
                "{s:?}"
            );
        }
    }
}
