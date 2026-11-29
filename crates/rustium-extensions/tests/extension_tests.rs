//! Tests for manifest reading and Tor-mode checks.

use rustium_extensions::{
    is_all_sites_pattern, is_valid_match_pattern, parse_manifest, tor_findings, tor_mode_allows,
    Background, Severity, TorLevel,
};

const V2: &str = r#"{
  "manifest_version": 2, "name": "Demo", "version": "1.0.2",
  "permissions": ["storage", "tabs", "https://example.com/*"],
  "content_scripts": [{"matches": ["*://*.example.org/*"], "js": ["a.js"]}],
  "background": {"scripts": ["bg.js"]},
  "browser_specific_settings": {"gecko": {"id": "demo@example.org"}}
}"#;

#[test]
fn reads_a_manifest_v2() {
    let r = parse_manifest(V2);
    let m = r.manifest.expect("valid");
    assert_eq!(m.manifest_version, 2);
    assert_eq!(m.permissions, ["storage", "tabs"]);
    assert_eq!(m.host_permissions, ["https://example.com/*"]);
    assert_eq!(m.content_script_matches, ["*://*.example.org/*"]);
    assert_eq!(m.background, Background::Scripts(vec!["bg.js".into()]));
    assert_eq!(m.gecko_id.as_deref(), Some("demo@example.org"));
    assert!(!r.runnable);
}

#[test]
fn nothing_is_runnable_even_when_valid() {
    assert!(!parse_manifest(V2).runnable);
}

#[test]
fn reads_a_manifest_v3() {
    let r = parse_manifest(
        r#"{"manifest_version":3,"name":"N","version":"2",
            "host_permissions":["<all_urls>"],"background":{"service_worker":"sw.js"},
            "action":{"default_title":"x"}}"#,
    );
    let m = r.manifest.unwrap();
    assert_eq!(m.background, Background::ServiceWorker("sw.js".into()));
    assert!(r
        .diagnostics
        .iter()
        .any(|d| d.path == "action" && d.severity == Severity::Unsupported));
}

#[test]
fn bad_manifests_report_errors_not_panics() {
    for (src, path) in [
        ("{", ""),
        ("[]", ""),
        (r#"{"name":"a","version":"1"}"#, "manifest_version"),
        (
            r#"{"manifest_version":4,"name":"a","version":"1"}"#,
            "manifest_version",
        ),
        (r#"{"manifest_version":2,"version":"1"}"#, "name"),
        (
            r#"{"manifest_version":2,"name":"a","version":" "}"#,
            "version",
        ),
        (
            r#"{"manifest_version":2,"name":"a","version":"1","permissions":[1]}"#,
            "permissions[0]",
        ),
        (
            r#"{"manifest_version":2,"name":"a","version":"1","content_scripts":[{}]}"#,
            "content_scripts[0].matches",
        ),
        (
            r#"{"manifest_version":2,"name":"a","version":"1","content_scripts":[{"matches":["nope"]}]}"#,
            "content_scripts[0].matches[0]",
        ),
        (
            r#"{"manifest_version":2,"name":"a","version":"1","background":{}}"#,
            "background",
        ),
    ] {
        let r = parse_manifest(src);
        assert!(
            r.diagnostics
                .iter()
                .any(|d| d.severity == Severity::Error && d.path == path),
            "{src}: {:?}",
            r.diagnostics
        );
    }
}

#[test]
fn unknown_keys_are_warned_about() {
    let r = parse_manifest(r#"{"manifest_version":2,"name":"a","version":"1","frobnicate":1}"#);
    assert!(r
        .diagnostics
        .iter()
        .any(|d| d.path == "frobnicate" && d.severity == Severity::Warning));
    assert!(r.manifest.is_some());
}

#[test]
fn match_patterns() {
    for ok in [
        "<all_urls>",
        "*://*/*",
        "https://*.example.com/a/*",
        "http://localhost/",
        "file:///tmp/*",
        "wss://example.com/*",
    ] {
        assert!(is_valid_match_pattern(ok), "{ok}");
    }
    for bad in [
        "",
        "example.com",
        "https://example.com",
        "https://exa*mple.com/",
        "gopher://x/",
        "https:///x",
        "https://*./x",
        "file://host/x",
        "*://a b/",
    ] {
        assert!(!is_valid_match_pattern(bad), "{bad}");
    }
    assert!(is_all_sites_pattern("<all_urls>"));
    assert!(is_all_sites_pattern("*://*/*"));
    assert!(is_all_sites_pattern("https://*/foo"));
    assert!(!is_all_sites_pattern("https://*.example.com/*"));
    assert!(!is_all_sites_pattern("file:///*"));
}

#[test]
fn tor_mode_refuses_traffic_bypassing_permissions() {
    let r = parse_manifest(
        r#"{"manifest_version":2,"name":"a","version":"1","permissions":["proxy","dns"],
            "optional_permissions":["nativeMessaging"]}"#,
    );
    let f = tor_findings(&r.manifest.unwrap());
    assert_eq!(f.iter().filter(|x| x.level == TorLevel::Refuse).count(), 3);
    assert!(!tor_mode_allows(&f));
}

#[test]
fn tor_mode_warns_about_broad_access() {
    let r = parse_manifest(V2);
    let f = tor_findings(&r.manifest.unwrap());
    assert!(tor_mode_allows(&f));
    assert!(f
        .iter()
        .any(|x| x.subject == "tabs" && x.level == TorLevel::Warn));
    assert!(!f.iter().any(|x| x.subject == "storage"));
    let r = parse_manifest(
        r#"{"manifest_version":3,"name":"a","version":"1","host_permissions":["<all_urls>"],
            "content_scripts":[{"matches":["https://*/*"]}]}"#,
    );
    let f = tor_findings(&r.manifest.unwrap());
    assert_eq!(f.len(), 2);
}

#[test]
fn harmless_extension_has_no_findings() {
    let r = parse_manifest(
        r#"{"manifest_version":3,"name":"a","version":"1","permissions":["storage"]}"#,
    );
    assert!(tor_findings(&r.manifest.unwrap()).is_empty());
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
        "\"manifest_version\"",
        "2",
        "\"name\"",
        "\"a\"",
        "\"permissions\"",
        "\"content_scripts\"",
        "\"matches\"",
        "\"background\"",
        "null",
        "3",
    ];
    let mut seed: u64 = 99;
    for _ in 0..4000 {
        let mut s = String::new();
        for _ in 0..(seed % 25) {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            s.push_str(pool[(seed >> 33) as usize % pool.len()]);
        }
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let _ = parse_manifest(&s);
    }
}
