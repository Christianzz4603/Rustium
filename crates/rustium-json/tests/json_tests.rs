//! Tests for the JSON parser.

use rustium_json::{parse, Value, MAX_DEPTH};

fn ok(s: &str) -> Value {
    parse(s).unwrap_or_else(|e| panic!("{s:?}: {e}"))
}

#[test]
fn scalars_and_structures() {
    assert_eq!(ok(" null "), Value::Null);
    assert_eq!(ok("true"), Value::Bool(true));
    assert_eq!(ok("-0.5e2"), Value::Number(-50.0));
    assert_eq!(ok("[1, [2], {}]").as_array().unwrap().len(), 3);
    let v = ok(r#"{"a": {"b": [true]}}"#);
    assert_eq!(
        v.get("a").unwrap().get("b").unwrap().as_array().unwrap()[0].as_bool(),
        Some(true)
    );
}

#[test]
fn string_escapes_and_unicode() {
    assert_eq!(
        ok(r#""a\n\t\"\\\/\u00e9""#).as_str(),
        Some("a\n\t\"\\/\u{e9}")
    );
    assert_eq!(ok(r#""\ud83d\ude00""#).as_str(), Some("\u{1F600}"));
    assert_eq!(
        ok("\"h\u{e9}llo \u{1F600}\"").as_str(),
        Some("h\u{e9}llo \u{1F600}")
    );
}

#[test]
fn duplicate_keys_keep_all_and_get_returns_last() {
    let v = ok(r#"{"a":1,"a":2}"#);
    assert_eq!(v.get("a").unwrap().as_f64(), Some(2.0));
    match v {
        Value::Object(p) => assert_eq!(p.len(), 2),
        _ => panic!(),
    }
}

#[test]
fn rejects_what_the_grammar_forbids() {
    for bad in [
        "",
        " ",
        "[1,]",
        "{\"a\":1,}",
        "[,1]",
        "01",
        "-",
        "+1",
        ".5",
        "5.",
        "1e",
        "1e+",
        "0x10",
        "NaN",
        "Infinity",
        "'a'",
        "\"a",
        "\"\u{1}\"",
        "\"\\x\"",
        "\"\\u12\"",
        "\"\\ud800\"",
        "\"\\udc00\"",
        "\"\\ud800\\u0041\"",
        "{a:1}",
        "{\"a\" 1}",
        "[1 2]",
        "// c\n1",
        "/*c*/1",
        "1 2",
        "nul",
        "tru",
        "\u{feff}1",
        "[",
        "{",
        "{\"a\":}",
        "1e999",
    ] {
        assert!(parse(bad).is_err(), "should reject {bad:?}");
    }
}

#[test]
fn error_offsets_point_at_the_problem() {
    assert_eq!(parse("[1,]").unwrap_err().offset, 3);
    assert_eq!(parse("1 2").unwrap_err().offset, 2);
}

#[test]
fn nesting_is_limited_and_safe() {
    let deep_ok = "[".repeat(MAX_DEPTH) + &"]".repeat(MAX_DEPTH);
    assert!(parse(&deep_ok).is_ok());
    let too_deep = "[".repeat(MAX_DEPTH + 1) + &"]".repeat(MAX_DEPTH + 1);
    assert_eq!(parse(&too_deep).unwrap_err().message, "nesting too deep");
    let huge = "[".repeat(1_000_000);
    assert!(parse(&huge).is_err());
}

#[test]
fn seeded_fuzz_never_panics() {
    let pool = [
        "{",
        "}",
        "[",
        "]",
        ",",
        ":",
        "\"",
        "\\",
        "\\u",
        "d800",
        "1",
        "-",
        "e",
        ".",
        "true",
        "null",
        " ",
        "\u{e9}",
        "\u{1F600}",
        "\n",
    ];
    let mut seed: u64 = 12345;
    for _ in 0..5000 {
        let mut s = String::new();
        for _ in 0..(seed % 20) {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            s.push_str(pool[(seed >> 33) as usize % pool.len()]);
        }
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let _ = parse(&s);
    }
}
