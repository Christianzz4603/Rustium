//! `manifest.json` reading.

use rustium_json::{parse, Value};

use crate::match_pattern::is_valid_match_pattern;

/// Why [`Report::runnable`] is false.
pub const NO_RUNTIME_REASON: &str =
    "Rustium has no extension runtime (no JavaScript engine, no browser.* APIs, no content-script injector)";

/// How serious a diagnostic is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// The manifest is invalid.
    Error,
    /// Suspicious but accepted.
    Warning,
    /// A recognized feature Rustium does not implement.
    Unsupported,
}

/// One finding about a manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    /// How serious it is.
    pub severity: Severity,
    /// Where in the manifest, like `content_scripts[0].matches`.
    pub path: String,
    /// What is wrong or unsupported.
    pub message: String,
}

/// How the extension's background code is declared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Background {
    /// No background section.
    None,
    /// `background.scripts`.
    Scripts(Vec<String>),
    /// `background.page`.
    Page(String),
    /// `background.service_worker`.
    ServiceWorker(String),
}

/// The parts of a manifest this crate understands.
#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    /// 2 or 3.
    pub manifest_version: u8,
    /// Extension name.
    pub name: String,
    /// Extension version string (not format-checked).
    pub version: String,
    /// API permissions (host patterns found in MV2 `permissions` are moved to `host_permissions`).
    pub permissions: Vec<String>,
    /// Optional API permissions.
    pub optional_permissions: Vec<String>,
    /// Host match patterns (`host_permissions`, plus hosts listed in MV2 `permissions`).
    pub host_permissions: Vec<String>,
    /// Every `matches` pattern of every content script.
    pub content_script_matches: Vec<String>,
    /// Background declaration.
    pub background: Background,
    /// `browser_specific_settings.gecko.id` (or legacy `applications.gecko.id`).
    pub gecko_id: Option<String>,
}

/// The result of reading a manifest.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    /// The manifest, if it was valid enough to read.
    pub manifest: Option<Manifest>,
    /// Everything found, in manifest order.
    pub diagnostics: Vec<Diagnostic>,
    /// Always false for now; see [`NO_RUNTIME_REASON`].
    pub runnable: bool,
}

/// Keys that are read into [`Manifest`].
const READ_KEYS: &[&str] = &[
    "manifest_version",
    "name",
    "version",
    "description",
    "permissions",
    "optional_permissions",
    "host_permissions",
    "content_scripts",
    "background",
    "browser_specific_settings",
    "applications",
    "icons",
    "default_locale",
    "author",
    "homepage_url",
];

/// Recognized WebExtensions keys that Rustium does not implement.
const KNOWN_UNSUPPORTED: &[&str] = &[
    "action",
    "browser_action",
    "page_action",
    "sidebar_action",
    "options_ui",
    "options_page",
    "web_accessible_resources",
    "content_security_policy",
    "commands",
    "chrome_url_overrides",
    "devtools_page",
    "omnibox",
    "theme",
    "user_scripts",
    "protocol_handlers",
    "declarative_net_request",
    "storage",
    "incognito",
    "optional_host_permissions",
    "externally_connectable",
    "developer",
    "short_name",
    "version_name",
    "minimum_chrome_version",
    "update_url",
    "key",
];

struct Ctx {
    diags: Vec<Diagnostic>,
}

impl Ctx {
    fn add(&mut self, severity: Severity, path: impl Into<String>, message: impl Into<String>) {
        self.diags.push(Diagnostic {
            severity,
            path: path.into(),
            message: message.into(),
        });
    }

    fn string_list(&mut self, v: &Value, path: &str) -> Vec<String> {
        let Some(items) = v.as_array() else {
            self.add(Severity::Error, path, "must be an array of strings");
            return Vec::new();
        };
        let mut out = Vec::new();
        for (i, item) in items.iter().enumerate() {
            match item.as_str() {
                Some(s) => out.push(s.to_string()),
                None => self.add(Severity::Error, format!("{path}[{i}]"), "must be a string"),
            }
        }
        out
    }

    fn patterns(&mut self, v: &Value, path: &str) -> Vec<String> {
        let list = self.string_list(v, path);
        for (i, p) in list.iter().enumerate() {
            if !is_valid_match_pattern(p) {
                self.add(
                    Severity::Error,
                    format!("{path}[{i}]"),
                    format!("invalid match pattern {p:?}"),
                );
            }
        }
        list
    }
}

fn looks_like_host_pattern(p: &str) -> bool {
    p == "<all_urls>" || p.contains("://")
}

/// Reads and checks a `manifest.json`.
pub fn parse_manifest(src: &str) -> Report {
    let mut cx = Ctx { diags: Vec::new() };
    let root = match parse(src) {
        Ok(v) => v,
        Err(e) => {
            cx.add(Severity::Error, "", e.to_string());
            return finish(None, cx);
        }
    };
    let Value::Object(entries) = &root else {
        cx.add(Severity::Error, "", "the manifest must be a JSON object");
        return finish(None, cx);
    };
    for (k, _) in entries {
        if KNOWN_UNSUPPORTED.contains(&k.as_str()) {
            cx.add(
                Severity::Unsupported,
                k.as_str(),
                "recognized, but not implemented by Rustium",
            );
        } else if !READ_KEYS.contains(&k.as_str()) {
            cx.add(Severity::Warning, k.as_str(), "unknown manifest key");
        }
    }

    let version_ok = match root.get("manifest_version").and_then(Value::as_f64) {
        Some(n) if n == 2.0 || n == 3.0 => Some(n as u8),
        Some(_) => {
            cx.add(Severity::Error, "manifest_version", "must be 2 or 3");
            None
        }
        None => {
            cx.add(
                Severity::Error,
                "manifest_version",
                "required, and must be the number 2 or 3",
            );
            None
        }
    };
    let req_string = |key: &str, cx: &mut Ctx| -> Option<String> {
        match root.get(key).and_then(Value::as_str) {
            Some(s) if !s.trim().is_empty() => Some(s.to_string()),
            _ => {
                cx.add(
                    Severity::Error,
                    key,
                    "required, and must be a non-empty string",
                );
                None
            }
        }
    };
    let name = req_string("name", &mut cx);
    let version = req_string("version", &mut cx);

    let mut permissions = Vec::new();
    let mut host_permissions = Vec::new();
    if let Some(v) = root.get("permissions") {
        for (i, p) in cx.string_list(v, "permissions").into_iter().enumerate() {
            if looks_like_host_pattern(&p) {
                if !is_valid_match_pattern(&p) {
                    cx.add(
                        Severity::Error,
                        format!("permissions[{i}]"),
                        format!("invalid match pattern {p:?}"),
                    );
                }
                host_permissions.push(p);
            } else {
                permissions.push(p);
            }
        }
    }
    if let Some(v) = root.get("host_permissions") {
        host_permissions.extend(cx.patterns(v, "host_permissions"));
    }
    let optional_permissions = match root.get("optional_permissions") {
        Some(v) => cx.string_list(v, "optional_permissions"),
        None => Vec::new(),
    };

    let mut content_script_matches = Vec::new();
    if let Some(v) = root.get("content_scripts") {
        match v.as_array() {
            None => cx.add(Severity::Error, "content_scripts", "must be an array"),
            Some(list) => {
                for (i, cs) in list.iter().enumerate() {
                    let path = format!("content_scripts[{i}].matches");
                    match cs.get("matches") {
                        Some(m) => content_script_matches.extend(cx.patterns(m, &path)),
                        None => cx.add(Severity::Error, path, "required"),
                    }
                }
            }
        }
    }

    let background = match root.get("background") {
        None => Background::None,
        Some(b) if matches!(b, Value::Object(_)) => {
            if let Some(w) = b.get("service_worker").and_then(Value::as_str) {
                Background::ServiceWorker(w.to_string())
            } else if let Some(p) = b.get("page").and_then(Value::as_str) {
                Background::Page(p.to_string())
            } else if let Some(s) = b.get("scripts") {
                Background::Scripts(cx.string_list(s, "background.scripts"))
            } else {
                cx.add(
                    Severity::Error,
                    "background",
                    "needs one of scripts, page or service_worker",
                );
                Background::None
            }
        }
        Some(_) => {
            cx.add(Severity::Error, "background", "must be an object");
            Background::None
        }
    };

    let gecko_id = ["browser_specific_settings", "applications"]
        .iter()
        .find_map(|k| root.get(k)?.get("gecko")?.get("id")?.as_str())
        .map(str::to_string);

    let manifest = match (version_ok, name, version) {
        (Some(manifest_version), Some(name), Some(version)) => Some(Manifest {
            manifest_version,
            name,
            version,
            permissions,
            optional_permissions,
            host_permissions,
            content_script_matches,
            background,
            gecko_id,
        }),
        _ => None,
    };
    finish(manifest, cx)
}

fn finish(manifest: Option<Manifest>, cx: Ctx) -> Report {
    Report {
        manifest,
        diagnostics: cx.diags,
        runnable: false,
    }
}
