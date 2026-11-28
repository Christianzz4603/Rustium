//! Tests for the rule and declaration parser.

use rustium_css::{
    parse_declaration_list, parse_one_declaration, parse_one_rule, parse_stylesheet,
    DeclarationItem, ParseError, Rule,
};

#[test]
fn important_is_ascii_case_insensitive_and_removed() {
    let d = parse_one_declaration("color: red ! IMPORTANT").unwrap();
    assert_eq!(d.name, "color");
    assert!(d.important);
    let d = parse_one_declaration("color: red !importan").unwrap();
    assert!(!d.important);
}

#[test]
fn bad_declarations_are_reported_not_dropped() {
    let items = parse_declaration_list("a:b; 3; c d; e:f");
    let ok = items.iter().filter(|i| i.is_ok()).count();
    let bad = items
        .iter()
        .filter(|i| matches!(i, Err(ParseError::Invalid)))
        .count();
    assert_eq!((ok, bad), (2, 2));
}

#[test]
fn at_rules_with_and_without_blocks() {
    let items = parse_declaration_list("@a x; @b { c:d }");
    assert!(matches!(
        &items[0],
        Ok(DeclarationItem::At(r)) if r.name == "a" && r.block.is_none()
    ));
    assert!(matches!(
        &items[1],
        Ok(DeclarationItem::At(r)) if r.name == "b" && r.block.is_some()
    ));
}

#[test]
fn stylesheet_skips_cdo_cdc_between_rules_only() {
    assert_eq!(parse_stylesheet("<!-- --> a{} -->").len(), 1);
    let r = parse_one_rule("<!-- {}").unwrap();
    assert!(matches!(r, Rule::Qualified(q) if q.prelude.len() == 2));
}

#[test]
fn one_rule_errors() {
    assert_eq!(parse_one_rule("  ").unwrap_err(), ParseError::Empty);
    assert_eq!(parse_one_rule("a").unwrap_err(), ParseError::Invalid);
    assert_eq!(
        parse_one_rule("a{} b{}").unwrap_err(),
        ParseError::ExtraInput
    );
}

#[test]
fn deep_nesting_parses_and_drops_without_overflow() {
    let src = "a{".repeat(100_000);
    let rules = parse_stylesheet(&src);
    assert_eq!(rules.len(), 1);
    let decls = parse_declaration_list(&"x:(".repeat(50_000));
    assert_eq!(decls.len(), 1);
}

#[test]
fn seeded_fuzz_never_panics() {
    let pool = [
        "a",
        ":",
        ";",
        "{",
        "}",
        "(",
        ")",
        "[",
        "]",
        "@x",
        "!",
        "important",
        " ",
        "\"s",
        "url(",
        "/*",
        "*/",
        "<!--",
        "-->",
        "\\",
        "1e3",
        "#h",
        ",",
        "f(",
    ];
    let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
    for _ in 0..3000 {
        let mut s = String::new();
        for _ in 0..(seed % 24) {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            s.push_str(pool[(seed >> 33) as usize % pool.len()]);
        }
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let _ = parse_declaration_list(&s);
        let _ = parse_stylesheet(&s);
        let _ = parse_one_declaration(&s);
        let _ = parse_one_rule(&s);
    }
}
