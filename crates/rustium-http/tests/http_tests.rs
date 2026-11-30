//! Tests for the HTTP/1.1 message layer.

use rustium_http::{
    parse_response_head, BodyDecoder, Framing, HttpError, Request, MAX_HEADERS, MAX_HEAD_BYTES,
};

fn head(s: &str) -> rustium_http::ResponseHead {
    parse_response_head(s.as_bytes()).unwrap().unwrap().0
}

#[test]
fn request_serialization() {
    let r = Request::new("GET", "/a?b=1", "example.org")
        .unwrap()
        .header("Accept", " */* ")
        .unwrap();
    assert_eq!(
        r.serialize(),
        b"GET /a?b=1 HTTP/1.1\r\nHost: example.org\r\nAccept: */*\r\n\r\n"
    );
    let p = Request::new("POST", "/", "h").unwrap().body(b"hi".to_vec());
    assert!(String::from_utf8(p.serialize())
        .unwrap()
        .ends_with("Content-Length: 2\r\n\r\nhi"));
}

#[test]
fn request_injection_is_refused() {
    assert!(Request::new("GE T", "/", "h").is_err());
    assert!(Request::new("GET", "/ HTTP/1.1\r\nX: y", "h").is_err());
    assert!(Request::new("GET", "x", "h").is_err());
    assert!(Request::new("GET", "/", "h\r\nX: y").is_err());
    assert!(Request::new("GET", "/", "a/b").is_err());
    let r = Request::new("GET", "/", "h").unwrap();
    assert!(r.clone().header("X", "a\r\nInjected: 1").is_err());
    assert!(r.clone().header("X", "a\nb").is_err());
    assert!(r.clone().header("X", "a\0b").is_err());
    assert!(r.clone().header("X Y", "v").is_err());
    assert!(r.clone().header("", "v").is_err());
    assert!(r.clone().header("Host", "evil").is_err());
    assert!(r.clone().header("content-length", "5").is_err());
    assert!(r.header("Transfer-Encoding", "chunked").is_err());
}

#[test]
fn parses_a_head_and_reports_consumed_bytes() {
    let raw = b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nX-A:  b \r\nx-a: c\r\n\r\nBODY";
    let (h, used) = parse_response_head(raw).unwrap().unwrap();
    assert_eq!(
        (h.status, h.minor_version, h.reason.as_str()),
        (200, 1, "OK")
    );
    assert_eq!(&raw[used..], b"BODY");
    assert_eq!(h.header("content-TYPE"), Some("text/html"));
    assert_eq!(h.header_all("X-A").collect::<Vec<_>>(), ["b", "c"]);
}

#[test]
fn incomplete_heads_ask_for_more() {
    assert_eq!(
        parse_response_head(b"HTTP/1.1 200 OK\r\nA: b\r\n").unwrap(),
        None
    );
    assert_eq!(parse_response_head(b"").unwrap(), None);
    let huge = vec![b'a'; MAX_HEAD_BYTES + 1];
    assert_eq!(parse_response_head(&huge), Err(HttpError::HeadTooLarge));
}

#[test]
fn bad_heads_are_refused() {
    let cases: [(&str, HttpError); 11] = [
        ("HTTP/2 200 OK\r\n\r\n", HttpError::UnsupportedVersion),
        ("HTTP/1.1 20 OK\r\n\r\n", HttpError::BadStatusLine),
        ("HTTP/1.1 abc OK\r\n\r\n", HttpError::BadStatusLine),
        ("HTTP/1.1 099 x\r\n\r\n", HttpError::BadStatusLine),
        ("HTTP/1.1 200OK\r\n\r\n", HttpError::BadStatusLine),
        (
            "HTTP/1.1 200 OK\r\nBad Name: v\r\n\r\n",
            HttpError::BadHeader,
        ),
        ("HTTP/1.1 200 OK\r\nNoColon\r\n\r\n", HttpError::BadHeader),
        ("HTTP/1.1 200 OK\r\nA: b\n\r\n\r\n", HttpError::BadHeader),
        ("HTTP/1.1 200 OK\r\nA: b\rc\r\n\r\n", HttpError::BadHeader),
        ("HTTP/1.1 200 OK\r\nA: b\r\n c\r\n\r\n", HttpError::ObsFold),
        ("HTTP/1.1 200 OK\r\nA : b\r\n\r\n", HttpError::BadHeader),
    ];
    for (raw, want) in cases {
        assert_eq!(parse_response_head(raw.as_bytes()), Err(want), "{raw:?}");
    }
    let mut many = String::from("HTTP/1.1 200 OK\r\n");
    for i in 0..=MAX_HEADERS {
        many.push_str(&format!("H{i}: v\r\n"));
    }
    many.push_str("\r\n");
    assert_eq!(
        parse_response_head(many.as_bytes()),
        Err(HttpError::TooManyHeaders)
    );
}

#[test]
fn framing_rules() {
    let f = |s: &str, head_req: bool| Framing::of(&head(s), head_req);
    assert_eq!(
        f("HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n", false),
        Ok(Framing::Length(5))
    );
    assert_eq!(
        f("HTTP/1.1 200 OK\r\nContent-Length: 5, 5\r\n\r\n", false),
        Ok(Framing::Length(5))
    );
    assert_eq!(
        f(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: Chunked\r\n\r\n",
            false
        ),
        Ok(Framing::Chunked)
    );
    assert_eq!(f("HTTP/1.1 200 OK\r\n\r\n", false), Ok(Framing::UntilClose));
    assert_eq!(
        f("HTTP/1.1 204 No Content\r\n\r\n", false),
        Ok(Framing::None)
    );
    assert_eq!(
        f("HTTP/1.1 304 x\r\nContent-Length: 9\r\n\r\n", false),
        Ok(Framing::None)
    );
    assert_eq!(
        f("HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\n", true),
        Ok(Framing::None)
    );
    for (raw, want) in [
        (
            "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Length: 6\r\n\r\n",
            HttpError::BadContentLength,
        ),
        (
            "HTTP/1.1 200 OK\r\nContent-Length: +5\r\n\r\n",
            HttpError::BadContentLength,
        ),
        (
            "HTTP/1.1 200 OK\r\nContent-Length: -1\r\n\r\n",
            HttpError::BadContentLength,
        ),
        (
            "HTTP/1.1 200 OK\r\nContent-Length: 99999999999999999999999\r\n\r\n",
            HttpError::BadContentLength,
        ),
        (
            "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nTransfer-Encoding: chunked\r\n\r\n",
            HttpError::AmbiguousFraming,
        ),
        (
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip, chunked\r\n\r\n",
            HttpError::UnsupportedTransferEncoding,
        ),
        (
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked, gzip\r\n\r\n",
            HttpError::UnsupportedTransferEncoding,
        ),
        (
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: identity\r\n\r\n",
            HttpError::UnsupportedTransferEncoding,
        ),
    ] {
        assert_eq!(f(raw, false), Err(want), "{raw:?}");
    }
}

fn decode(framing: Framing, pieces: &[&[u8]], max: u64) -> Result<(Vec<u8>, usize), HttpError> {
    let mut d = BodyDecoder::new(framing, max);
    let mut out = Vec::new();
    let mut used = 0;
    for p in pieces {
        used += d.feed(p, &mut out)?;
    }
    d.finish()?;
    Ok((out, used))
}

#[test]
fn length_body_stops_at_its_end() {
    let (out, used) = decode(Framing::Length(3), &[b"ab", b"cdef"], 100).unwrap();
    assert_eq!((out.as_slice(), used), (&b"abc"[..], 3));
    assert_eq!(
        decode(Framing::Length(5), &[b"ab"], 100),
        Err(HttpError::Truncated)
    );
    assert_eq!(
        decode(Framing::Length(50), &[b"ab"], 10),
        Err(HttpError::BodyTooLarge)
    );
    assert_eq!(decode(Framing::Length(0), &[], 0).unwrap().0, b"");
}

#[test]
fn chunked_bodies_decode_however_they_are_split() {
    let raw =
        b"4\r\nWiki\r\n5;ext=1\r\npedia\r\nE\r\n in\r\n\r\nchunks.\r\n0\r\nTrailer: x\r\n\r\nNEXT";
    let want = b"Wikipedia in\r\n\r\nchunks.";
    let (out, used) = decode(Framing::Chunked, &[raw], 1000).unwrap();
    assert_eq!(out, want);
    assert_eq!(&raw[used..], b"NEXT");
    // One byte at a time gives the same result.
    let mut d = BodyDecoder::new(Framing::Chunked, 1000);
    let mut out = Vec::new();
    for b in raw.iter() {
        if d.is_done() {
            break;
        }
        d.feed(std::slice::from_ref(b), &mut out).unwrap();
    }
    assert!(d.is_done());
    assert_eq!(out, want);
}

#[test]
fn bad_chunked_bodies_are_refused() {
    for raw in [
        &b"zz\r\n"[..],
        b"\r\n",
        b"4\n",
        b"4\r\nWikiXX",
        b"4\r\nWiki\n",
        b"-1\r\n",
        b"11111111111111111\r\n",
        b"0\r\nA\nB\r\n\r\n",
    ] {
        assert_eq!(
            decode(Framing::Chunked, &[raw], 1000),
            Err(HttpError::BadChunk),
            "{raw:?}"
        );
    }
    assert_eq!(
        decode(Framing::Chunked, &[b"4\r\nWiki\r\n"], 1000),
        Err(HttpError::Truncated)
    );
}

#[test]
fn until_close_and_none() {
    assert_eq!(
        decode(Framing::UntilClose, &[b"ab", b"c"], 10).unwrap().0,
        b"abc"
    );
    assert_eq!(
        decode(Framing::UntilClose, &[b"abcdef"], 3),
        Err(HttpError::BodyTooLarge)
    );
    assert_eq!(decode(Framing::None, &[b"junk"], 10).unwrap(), (vec![], 0));
}

#[test]
fn seeded_fuzz_never_panics() {
    let mut seed: u64 = 7;
    let mut next = || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize
    };
    let pool: [&[u8]; 14] = [
        b"HTTP/1.1 ",
        b"200 OK",
        b"\r\n",
        b"\n",
        b"\r",
        b"A: b",
        b" ",
        b":",
        b"0",
        b"5",
        b"\r\n\r\n",
        b"chunked",
        b"Content-Length: ",
        b"Transfer-Encoding: ",
    ];
    for _ in 0..5000 {
        let mut buf = Vec::new();
        for _ in 0..(next() % 20) {
            buf.extend_from_slice(pool[next() % pool.len()]);
        }
        if let Ok(Some((h, used))) = parse_response_head(&buf) {
            assert!(used <= buf.len());
            if let Ok(fr) = Framing::of(&h, false) {
                let mut d = BodyDecoder::new(fr, 1 << 20);
                let _ = d.feed(&buf[used..], &mut Vec::new());
            }
        }
        let mut d = BodyDecoder::new(Framing::Chunked, 1 << 20);
        let _ = d.feed(&buf, &mut Vec::new());
    }
}
