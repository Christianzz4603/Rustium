//! Tests for the extension store.

use rustium_extensions::{Mode, Store, StoreError, TorLevel};

const PLAIN: &str = r#"{"manifest_version":2,"name":"plain","version":"1","permissions":["storage"],
  "optional_permissions":["cookies","proxy"],"browser_specific_settings":{"gecko":{"id":"plain@x"}}}"#;
const NOSY: &str =
    r#"{"manifest_version":2,"name":"nosy","version":"1","permissions":["tabs","<all_urls>"]}"#;
const BAD: &str = r#"{"manifest_version":2,"name":"bad","version":"1","permissions":["proxy"]}"#;

#[test]
fn install_starts_disabled_and_uses_gecko_id_or_name() {
    let mut s = Store::new();
    assert_eq!(s.install(PLAIN).unwrap(), "plain@x");
    assert_eq!(s.install(NOSY).unwrap(), "nosy");
    assert!(!s.is_enabled("plain@x"));
    assert_eq!(s.install("{"), Err(StoreError::InvalidManifest));
    assert_eq!(s.ids(), ["nosy", "plain@x"]);
}

#[test]
fn normal_mode_enables_freely() {
    let mut s = Store::new();
    s.install(BAD).unwrap();
    s.enable("bad", &[]).unwrap();
    assert!(s.is_enabled("bad"));
    assert_eq!(s.enable("nope", &[]), Err(StoreError::Unknown));
}

#[test]
fn tor_mode_refuses_and_requires_acknowledgement() {
    let mut s = Store::new();
    s.install(BAD).unwrap();
    s.install(NOSY).unwrap();
    s.set_mode(Mode::Tor);
    match s.enable("bad", &[]) {
        Err(StoreError::RefusedInTor(f)) => assert!(f.iter().all(|x| x.level == TorLevel::Refuse)),
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        s.enable("nosy", &["tabs"]),
        Err(StoreError::NeedsAcknowledgement(f)) if f.len() == 1 && f[0].subject == "<all_urls>"
    ));
    assert!(!s.is_enabled("nosy"));
    s.enable("nosy", &["tabs", "<all_urls>"]).unwrap();
    assert!(s.is_enabled("nosy"));
}

#[test]
fn entering_tor_mode_turns_everything_off() {
    let mut s = Store::new();
    s.install(PLAIN).unwrap();
    s.enable("plain@x", &[]).unwrap();
    s.grant_optional("plain@x", "cookies").unwrap();
    assert!(s.has_permission("plain@x", "cookies"));
    assert_eq!(s.set_mode(Mode::Tor), 1);
    assert!(!s.is_enabled("plain@x"));
    s.enable("plain@x", &[]).unwrap();
    assert!(!s.has_permission("plain@x", "cookies"));
    assert_eq!(s.set_mode(Mode::Tor), 0);
}

#[test]
fn grants_only_for_optional_permissions() {
    let mut s = Store::new();
    s.install(PLAIN).unwrap();
    assert_eq!(
        s.grant_optional("plain@x", "history"),
        Err(StoreError::NotOptional)
    );
    assert_eq!(
        s.grant_optional("plain@x", "storage"),
        Err(StoreError::NotOptional)
    );
    s.grant_optional("plain@x", "cookies").unwrap();
    assert!(
        !s.has_permission("plain@x", "cookies"),
        "disabled holds nothing"
    );
    s.enable("plain@x", &[]).unwrap();
    assert!(s.has_permission("plain@x", "cookies"));
    assert!(s.has_permission("plain@x", "storage"));
    assert!(!s.has_permission("plain@x", "tabs"));
    s.disable("plain@x").unwrap();
    assert!(!s.has_permission("plain@x", "storage"));
}

#[test]
fn tor_mode_refuses_granting_proxy() {
    let mut s = Store::new();
    s.install(PLAIN).unwrap();
    s.set_mode(Mode::Tor);
    assert!(matches!(
        s.grant_optional("plain@x", "proxy"),
        Err(StoreError::RefusedInTor(_))
    ));
    s.grant_optional("plain@x", "cookies").unwrap();
}

#[test]
fn reinstall_drops_grants_and_uninstall_removes() {
    let mut s = Store::new();
    s.install(PLAIN).unwrap();
    s.grant_optional("plain@x", "cookies").unwrap();
    s.install(PLAIN).unwrap();
    s.enable("plain@x", &[]).unwrap();
    assert!(!s.has_permission("plain@x", "cookies"));
    s.uninstall("plain@x").unwrap();
    assert_eq!(s.uninstall("plain@x"), Err(StoreError::Unknown));
}
