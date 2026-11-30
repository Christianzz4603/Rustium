//! Runs web-platform-tests `url/resources/urltestdata.json` against
//! `rustium-url`. The vectors are not vendored.
//!
//! ```text
//! cargo run -p url-runner -- <path-to-urltestdata.json> [-v]
//! ```
//!
//! Use the debug profile (release is `panic = "abort"`).
//!
//! Reporting rules (nothing is hidden): a differing result or a panic is a
//! **failure**. A vector for which `rustium-url` returns `Unsupported`
//! (non-ASCII domains need IDNA, which does not exist yet) is **skipped** and
//! counted. Compared fields: href, protocol, username, password, host,
//! hostname, port, pathname, search, hash and origin.

use std::panic::{catch_unwind, AssertUnwindSafe};

use rustium_json::{parse, Value};
use rustium_url::{Url, UrlError};

fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

fn fields(u: &Url) -> Vec<(&'static str, String)> {
    let hostname = u.host().map(|h| h.serialize()).unwrap_or_default();
    vec![
        ("href", u.href()),
        ("protocol", format!("{}:", u.scheme())),
        ("username", u.username().to_string()),
        ("password", u.password().to_string()),
        ("host", u.host_with_port()),
        ("hostname", hostname),
        ("port", u.port().map(|p| p.to_string()).unwrap_or_default()),
        ("pathname", u.path()),
        (
            "search",
            match u.query() {
                Some(q) if !q.is_empty() => format!("?{q}"),
                _ => String::new(),
            },
        ),
        (
            "hash",
            match u.fragment() {
                Some(f) if !f.is_empty() => format!("#{f}"),
                _ => String::new(),
            },
        ),
        ("origin", u.origin()),
    ]
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let verbose = args.iter().any(|a| a == "-v");
    let Some(path) = args.iter().find(|a| !a.starts_with('-')) else {
        eprintln!("usage: url-runner <urltestdata.json> [-v]");
        std::process::exit(2);
    };
    let text = std::fs::read_to_string(path).expect("read file");
    let root = parse(&text).expect("valid JSON");
    let tests = root.as_array().expect("array");
    let (mut pass, mut fail, mut skip) = (0, 0, 0);
    for t in tests {
        let Value::Object(_) = t else { continue }; // comment strings
        let input = s(t, "input").unwrap_or("");
        let base = s(t, "base");
        let expect_fail = t.get("failure").and_then(Value::as_bool).unwrap_or(false);
        let result = catch_unwind(AssertUnwindSafe(
            || -> Result<Result<Url, UrlError>, UrlError> {
                let base_url = match base {
                    Some(b) => Some(Url::parse(b, None)?),
                    None => None,
                };
                Ok(Url::parse(input, base_url.as_ref()))
            },
        ));
        let outcome: Result<(), String> = match result {
            Err(_) => Err("PANIC".into()),
            Ok(Err(UrlError::Unsupported)) | Ok(Ok(Err(UrlError::Unsupported))) => {
                skip += 1;
                if verbose {
                    println!("SKIP input={input:?} base={base:?}");
                }
                continue;
            }
            Ok(Err(_)) => {
                if expect_fail {
                    Ok(())
                } else {
                    Err("base failed to parse".into())
                }
            }
            Ok(Ok(Err(_))) => {
                if expect_fail {
                    Ok(())
                } else {
                    Err("unexpected failure".into())
                }
            }
            Ok(Ok(Ok(u))) => {
                if expect_fail {
                    Err(format!("expected failure, got {}", u.href()))
                } else {
                    let mut bad = Vec::new();
                    for (name, got) in fields(&u) {
                        if let Some(want) = s(t, name) {
                            if want != got {
                                bad.push(format!("{name}: want {want:?} got {got:?}"));
                            }
                        }
                    }
                    if bad.is_empty() {
                        Ok(())
                    } else {
                        Err(bad.join("; "))
                    }
                }
            }
        };
        match outcome {
            Ok(()) => pass += 1,
            Err(msg) => {
                fail += 1;
                if verbose {
                    println!("FAIL input={input:?} base={base:?}: {msg}");
                }
            }
        }
    }
    let run = pass + fail;
    println!(
        "urltestdata: {pass}/{run} run pass ({:.1}%), {skip} skipped (IDNA unsupported)",
        100.0 * pass as f64 / run.max(1) as f64
    );
    if fail > 0 {
        std::process::exit(1);
    }
}
