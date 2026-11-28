//! Runs `css-parsing-tests` (<https://github.com/SimonSapin/css-parsing-tests>)
//! vectors against `rustium-css`. The vectors are not vendored.
//!
//! ```text
//! cargo run -p css-runner -- <dir-with-json> [-v] [--file NAME]
//! ```
//!
//! Use the debug profile (release is `panic = "abort"`).
//!
//! Supported files: `component_value_list.json`, `one_component_value.json`,
//! `declaration_list.json`, `one_declaration.json`, `rule_list.json`,
//! `stylesheet.json`, `one_rule.json`.
//!
//! Reporting rules (nothing is hidden):
//! - A differing result, or a panic, is a **failure**.
//! - A vector this implementation cannot match by design is **skipped** and
//!   counted, with the reason: `unicode-range` tokens (an older spec revision
//!   had a `U+` token; the current tokenizer has none), the `~=`-style match
//!   tokens (also removed from the spec), and vectors expecting `["error", ")"]`
//!   style entries for mismatched closers (not produced by this layer).
//! - Numbers are compared by value and integer/number type only: the tokenizer
//!   does not keep the source text ("repr") of a number. Percentages are
//!   compared by value only (the token keeps no integer/number type).
//! - Of the parse errors, only `eof-in-string` and `eof-in-url` are compared
//!   (as counts); the vectors list no others except `bad-string` / `bad-url`,
//!   which are tokens here.

use std::collections::BTreeMap;
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;

#[path = "../../shared/json.rs"]
mod json;
use json::{Json, JsonParser};

use rustium_css::{
    parse_component_value_list, parse_declaration_list, parse_one_component_value,
    parse_one_declaration, parse_one_rule, parse_rule_list, parse_stylesheet, AtRule, BlockKind,
    ComponentValue, Declaration, DeclarationItem, NumericKind, ParseError, QualifiedRule, Rule,
    Token,
};

fn s(x: &str) -> Json {
    Json::Str(x.to_string())
}

fn kind(k: NumericKind) -> Json {
    s(match k {
        NumericKind::Integer => "integer",
        NumericKind::Number => "number",
    })
}

fn token(t: &Token) -> Json {
    let arr = |v: Vec<Json>| Json::Arr(v);
    match t {
        Token::Ident(v) => arr(vec![s("ident"), s(v)]),
        Token::AtKeyword(v) => arr(vec![s("at-keyword"), s(v)]),
        Token::Hash { value, is_id } => arr(vec![
            s("hash"),
            s(value),
            s(if *is_id { "id" } else { "unrestricted" }),
        ]),
        Token::String(v) => arr(vec![s("string"), s(v)]),
        Token::BadString(_) => arr(vec![s("error"), s("bad-string")]),
        Token::Url(v) => arr(vec![s("url"), s(v)]),
        Token::BadUrl => arr(vec![s("error"), s("bad-url")]),
        Token::Delim(c) => s(&c.to_string()),
        Token::Number { value, kind: k, .. } => {
            arr(vec![s("number"), s(""), Json::Num(*value), kind(*k)])
        }
        Token::Percentage { value, .. } => {
            arr(vec![s("percentage"), s(""), Json::Num(*value), s("")])
        }
        Token::Dimension {
            value,
            kind: k,
            unit,
            ..
        } => arr(vec![
            s("dimension"),
            s(""),
            Json::Num(*value),
            kind(*k),
            s(unit),
        ]),
        Token::Whitespace => s(" "),
        Token::Cdo => s("<!--"),
        Token::Cdc => s("-->"),
        Token::Colon => s(":"),
        Token::Semicolon => s(";"),
        Token::Comma => s(","),
        // Bracket tokens are consumed by the component-value layer.
        other => s(&format!("?{other:?}")),
    }
}

fn value(v: &ComponentValue) -> Json {
    let group = |head: &str, inner: &[ComponentValue]| {
        let mut a = vec![s(head)];
        a.extend(inner.iter().map(value));
        Json::Arr(a)
    };
    match v {
        ComponentValue::Token(t) => token(t),
        ComponentValue::Block { kind: k, values } => group(
            match k {
                BlockKind::Paren => "()",
                BlockKind::Square => "[]",
                BlockKind::Curly => "{}",
            },
            values,
        ),
        ComponentValue::Function { name, values } => group(name, values).with_head("function"),
    }
}

trait WithHead {
    fn with_head(self, head: &str) -> Json;
}
impl WithHead for Json {
    /// `["name", ...]` becomes `["function", "name", ...]`.
    fn with_head(self, head: &str) -> Json {
        match self {
            Json::Arr(mut a) => {
                a.insert(0, s(head));
                Json::Arr(a)
            }
            o => o,
        }
    }
}

/// Drops number reprs and the positional `eof-in-*` error entries from an
/// expected value (returning how many were dropped, by name).
fn clean(j: &Json, errs: &mut BTreeMap<String, usize>) -> Option<Json> {
    match j {
        Json::Arr(a) => {
            let head = a.first().and_then(Json::as_str);
            if head == Some("error") {
                let name = a.get(1).and_then(Json::as_str).unwrap_or("?");
                if name.starts_with("eof-in-") {
                    *errs.entry(name.to_string()).or_default() += 1;
                    return None;
                }
                return Some(j.clone());
            }
            let mut out = Vec::new();
            for (i, x) in a.iter().enumerate() {
                if i == 1 && matches!(head, Some("number" | "percentage" | "dimension")) {
                    continue; // repr string
                }
                if i == 3 && head == Some("percentage") {
                    continue; // the percentage token keeps no integer/number type
                }
                if let Some(c) = clean(x, errs) {
                    out.push(c);
                }
            }
            Some(Json::Arr(out))
        }
        _ => Some(j.clone()),
    }
}

/// Why a vector cannot be compared, if so.
fn skip_reason(j: &Json) -> Option<&'static str> {
    match j {
        Json::Str(x) if matches!(x.as_str(), "~=" | "|=" | "^=" | "$=" | "*=" | "||") => {
            Some("match tokens (removed from the spec)")
        }
        Json::Arr(a) => {
            if let (Some("unicode-range"), 1..) = (a.first().and_then(Json::as_str), a.len()) {
                return Some("unicode-range token (removed from the spec)");
            }
            if a.first().and_then(Json::as_str) == Some("error")
                && matches!(a.get(1).and_then(Json::as_str), Some(")" | "]" | "}"))
            {
                return Some("mismatched-closer error entries");
            }
            a.iter().find_map(skip_reason)
        }
        _ => None,
    }
}

fn values(v: &[ComponentValue]) -> Json {
    Json::Arr(v.iter().map(value).collect())
}

fn error(e: ParseError) -> Json {
    Json::Arr(vec![
        s("error"),
        s(match e {
            ParseError::Empty => "empty",
            ParseError::Invalid => "invalid",
            ParseError::ExtraInput => "extra-input",
        }),
    ])
}

fn declaration(d: &Declaration) -> Json {
    Json::Arr(vec![
        s("declaration"),
        s(&d.name),
        values(&d.value),
        Json::Bool(d.important),
    ])
}

fn at_rule(r: &AtRule) -> Json {
    Json::Arr(vec![
        s("at-rule"),
        s(&r.name),
        values(&r.prelude),
        r.block.as_deref().map_or(Json::Null, values),
    ])
}

fn qualified(r: &QualifiedRule) -> Json {
    Json::Arr(vec![
        s("qualified rule"),
        values(&r.prelude),
        values(&r.block),
    ])
}

fn rule(r: &Rule) -> Json {
    match r {
        Rule::At(a) => at_rule(a),
        Rule::Qualified(q) => qualified(q),
    }
}

fn or_error<T>(r: Result<T, ParseError>, f: impl Fn(&T) -> Json) -> Json {
    match r {
        Ok(x) => f(&x),
        Err(e) => error(e),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    ComponentList,
    OneComponent,
    DeclarationList,
    OneDeclaration,
    RuleList,
    Stylesheet,
    OneRule,
}

const FILES: [(&str, Mode); 7] = [
    ("component_value_list.json", Mode::ComponentList),
    ("one_component_value.json", Mode::OneComponent),
    ("declaration_list.json", Mode::DeclarationList),
    ("one_declaration.json", Mode::OneDeclaration),
    ("rule_list.json", Mode::RuleList),
    ("stylesheet.json", Mode::Stylesheet),
    ("one_rule.json", Mode::OneRule),
];

/// The result for `input`, in the shape of the vectors' expected JSON, plus
/// the counted `eof-in-string` / `eof-in-url` errors (component lists only).
fn actual(mode: Mode, input: &str) -> (Json, BTreeMap<String, usize>) {
    let mut errs = BTreeMap::new();
    let j = match mode {
        Mode::ComponentList => {
            let p = parse_component_value_list(input);
            for e in &p.errors {
                if e.starts_with("eof-in-string") || e.starts_with("eof-in-url") {
                    *errs.entry(e.to_string()).or_default() += 1;
                }
            }
            values(&p.values)
        }
        Mode::OneComponent => or_error(parse_one_component_value(input), value),
        Mode::DeclarationList => Json::Arr(
            parse_declaration_list(input)
                .iter()
                .map(|i| match i {
                    Ok(DeclarationItem::Declaration(d)) => declaration(d),
                    Ok(DeclarationItem::At(a)) => at_rule(a),
                    Err(e) => error(*e),
                })
                .collect(),
        ),
        Mode::OneDeclaration => or_error(parse_one_declaration(input), declaration),
        Mode::RuleList | Mode::Stylesheet => {
            let l = if mode == Mode::RuleList {
                parse_rule_list(input)
            } else {
                parse_stylesheet(input)
            };
            Json::Arr(l.iter().map(|r| or_error(r.clone(), rule)).collect())
        }
        Mode::OneRule => or_error(parse_one_rule(input), rule),
    };
    (j, errs)
}

#[derive(Default)]
struct Tally {
    run: usize,
    pass: usize,
    skipped: BTreeMap<&'static str, usize>,
}

fn main() {
    let mut dir = None;
    let mut verbose = false;
    let mut only: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "-v" => verbose = true,
            "--file" => only = args.next(),
            _ => dir = Some(PathBuf::from(a)),
        }
    }
    let Some(dir) = dir else {
        eprintln!("usage: css-runner <dir-with-json> [-v] [--file NAME]");
        std::process::exit(2);
    };
    std::panic::set_hook(Box::new(|_| {}));
    let mut total = Tally::default();
    for (name, mode) in FILES {
        if only.as_deref().is_some_and(|o| o != name) {
            continue;
        }
        let path = dir.join(name);
        let src = match fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("cannot read {}: {e}", path.display());
                std::process::exit(2);
            }
        };
        let doc = match (JsonParser { b: &src, i: 0 }).value() {
            Ok(d) => d,
            Err(e) => {
                eprintln!("{name}: {e}");
                std::process::exit(2);
            }
        };
        let mut t = Tally::default();
        for (n, pair) in doc.as_arr().unwrap_or(&[]).chunks(2).enumerate() {
            let [input, expected] = pair else { continue };
            let Some(input) = input.as_str() else {
                continue;
            };
            if let Some(why) = skip_reason(expected) {
                *t.skipped.entry(why).or_default() += 1;
                continue;
            }
            t.run += 1;
            let mut want_errs = BTreeMap::new();
            let want = clean(expected, &mut want_errs).unwrap_or(Json::Null);
            let got = catch_unwind(AssertUnwindSafe(|| {
                let (j, errs) = actual(mode, input);
                (clean(&j, &mut BTreeMap::new()).unwrap_or(Json::Null), errs)
            }));
            let ok = matches!(&got, Ok((v, e)) if *v == want && *e == want_errs);
            if ok {
                t.pass += 1;
            } else if verbose {
                println!("FAIL {name} #{n}: {input:?}");
                println!("  want {want:?} {want_errs:?}");
                match got {
                    Ok((v, e)) => println!("  got  {v:?} {e:?}"),
                    Err(_) => println!("  got  PANIC"),
                }
            }
        }
        println!(
            "{name}: run {}, pass {}, skipped {}",
            t.run,
            t.pass,
            t.skipped.values().sum::<usize>()
        );
        total.run += t.run;
        total.pass += t.pass;
        for (k, v) in t.skipped {
            *total.skipped.entry(k).or_default() += v;
        }
    }
    for (why, n) in &total.skipped {
        println!("skipped {n}: {why}");
    }
    let fail = total.run - total.pass;
    println!(
        "TOTAL run {}: pass {}, fail {}; skipped {}",
        total.run,
        total.pass,
        fail,
        total.skipped.values().sum::<usize>()
    );
    if total.run > 0 {
        println!(
            "pass rate {:.1}%",
            100.0 * total.pass as f64 / total.run as f64
        );
    }
}
