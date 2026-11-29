//! Tor-mode policy checks for extensions (the rules in docs/PRIVACY.md).

use crate::manifest::Manifest;
use crate::match_pattern::is_all_sites_pattern;

/// Always shown with the findings: even a harmless extension is detectable.
pub const TOR_MODE_NOTE: &str = "Installed extensions can be detected by websites and make your browser stand out, so enabling any extension reduces the anonymity Tor mode gives you.";

/// How a finding affects Tor mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TorLevel {
    /// The extension must not run in Tor mode: it can send traffic or resolve
    /// names outside the single Tor-pinned network path.
    Refuse,
    /// The user must be warned before enabling it.
    Warn,
}

/// One reason an extension is risky in Tor mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TorFinding {
    /// Refuse or warn.
    pub level: TorLevel,
    /// The permission or pattern concerned.
    pub subject: String,
    /// Why.
    pub reason: &'static str,
}

/// Permissions that can bypass the pinned network path.
const REFUSE: &[(&str, &str)] = &[
    (
        "proxy",
        "can redirect the browser's traffic around the Tor proxy",
    ),
    ("dns", "can resolve names outside Tor"),
    (
        "nativeMessaging",
        "can talk to programs outside the browser that may use the network directly",
    ),
];

/// Permissions that expose browsing data or traffic.
const WARN: &[(&str, &str)] = &[
    ("webRequest", "can observe every request the browser makes"),
    ("webRequestBlocking", "can observe and change every request"),
    ("tabs", "can see the address and title of every tab"),
    ("cookies", "can read and write cookies"),
    ("history", "can read your browsing history"),
    ("downloads", "can start downloads and read their history"),
    ("privacy", "can change the browser's privacy settings"),
    ("geolocation", "can ask for your location"),
    ("clipboardRead", "can read the clipboard"),
];

/// Lists every Tor-mode concern in `m`, including optional permissions.
pub fn tor_findings(m: &Manifest) -> Vec<TorFinding> {
    let mut out = Vec::new();
    for perm in m.permissions.iter().chain(&m.optional_permissions) {
        let found = REFUSE
            .iter()
            .map(|(n, r)| (n, r, TorLevel::Refuse))
            .chain(WARN.iter().map(|(n, r)| (n, r, TorLevel::Warn)))
            .find(|(n, _, _)| **n == perm.as_str());
        if let Some((_, reason, level)) = found {
            out.push(TorFinding {
                level,
                subject: perm.clone(),
                reason,
            });
        }
    }
    for p in m.host_permissions.iter().chain(&m.content_script_matches) {
        if is_all_sites_pattern(p) {
            out.push(TorFinding {
                level: TorLevel::Warn,
                subject: p.clone(),
                reason: "can read and change every web page you visit",
            });
        }
    }
    out
}

/// True if no finding forbids running the extension in Tor mode.
pub fn tor_mode_allows(findings: &[TorFinding]) -> bool {
    findings.iter().all(|f| f.level != TorLevel::Refuse)
}
