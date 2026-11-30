//! WHATWG URL parser (<https://url.spec.whatwg.org/>), parse and serialize.
//!
//! Not implemented: IDNA (domains with non-ASCII characters return
//! [`UrlError::Unsupported`] instead of being guessed), URL setters,
//! and `URLSearchParams`.

mod encode;
mod host;

use encode::{push_encoded, Set};
use host::parse_host;
pub use host::Host;

/// Why parsing failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UrlError {
    /// The input is not a valid URL (a "failure" in the specification).
    Invalid,
    /// The host is invalid.
    InvalidHost,
    /// The input needs a feature this crate lacks (IDNA).
    Unsupported,
}

impl std::fmt::Display for UrlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for UrlError {}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Path {
    Opaque(String),
    List(Vec<String>),
}

/// A parsed URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Url {
    scheme: String,
    username: String,
    password: String,
    host: Option<Host>,
    port: Option<u16>,
    path: Path,
    query: Option<String>,
    fragment: Option<String>,
}

fn default_port(scheme: &str) -> Option<u16> {
    match scheme {
        "http" | "ws" => Some(80),
        "https" | "wss" => Some(443),
        "ftp" => Some(21),
        _ => None,
    }
}

fn is_special(scheme: &str) -> bool {
    matches!(scheme, "ftp" | "file" | "http" | "https" | "ws" | "wss")
}

fn is_drive_letter(s: &[char]) -> bool {
    s.len() == 2 && s[0].is_ascii_alphabetic() && (s[1] == ':' || s[1] == '|')
}

fn is_normalized_drive_letter(s: &str) -> bool {
    let c: Vec<char> = s.chars().collect();
    c.len() == 2 && c[0].is_ascii_alphabetic() && c[1] == ':'
}

fn starts_with_drive_letter(s: &[char]) -> bool {
    s.len() >= 2
        && is_drive_letter(&s[..2])
        && (s.len() == 2 || matches!(s[2], '/' | '\\' | '?' | '#'))
}

fn is_single_dot(s: &str) -> bool {
    s == "." || s.eq_ignore_ascii_case("%2e")
}

fn is_double_dot(s: &str) -> bool {
    matches!(
        s.to_ascii_lowercase().as_str(),
        ".." | ".%2e" | "%2e." | "%2e%2e"
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    SchemeStart,
    Scheme,
    NoScheme,
    SpecialRelativeOrAuthority,
    PathOrAuthority,
    Relative,
    RelativeSlash,
    SpecialAuthoritySlashes,
    SpecialAuthorityIgnoreSlashes,
    Authority,
    Host,
    Port,
    File,
    FileSlash,
    FileHost,
    PathStart,
    Path,
    OpaquePath,
    Query,
    Fragment,
}

impl Url {
    /// Parses `input`, resolving against `base` when it is relative.
    pub fn parse(input: &str, base: Option<&Url>) -> Result<Url, UrlError> {
        let trimmed = input.trim_matches(|c: char| c <= ' ');
        let chars: Vec<char> = trimmed
            .chars()
            .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
            .collect();
        let mut url = Url {
            scheme: String::new(),
            username: String::new(),
            password: String::new(),
            host: None,
            port: None,
            path: Path::List(Vec::new()),
            query: None,
            fragment: None,
        };
        let mut state = State::SchemeStart;
        let mut buf = String::new();
        let (mut at_seen, mut inside_brackets, mut password_seen) = (false, false, false);
        let mut p: isize = 0;
        loop {
            let c: Option<char> = if p >= 0 {
                chars.get(p as usize).copied()
            } else {
                None
            };
            let rest = |n: isize| -> &[char] {
                let s = (p + n).max(0) as usize;
                if s <= chars.len() {
                    &chars[s..]
                } else {
                    &[]
                }
            };
            let special = is_special(&url.scheme);
            match state {
                State::SchemeStart => match c {
                    Some(ch) if ch.is_ascii_alphabetic() => {
                        buf.push(ch.to_ascii_lowercase());
                        state = State::Scheme;
                    }
                    _ => {
                        state = State::NoScheme;
                        p -= 1;
                    }
                },
                State::Scheme => match c {
                    Some(ch) if ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.') => {
                        buf.push(ch.to_ascii_lowercase());
                    }
                    Some(':') => {
                        url.scheme = std::mem::take(&mut buf);
                        let sp = is_special(&url.scheme);
                        if url.scheme == "file" {
                            state = State::File;
                        } else if sp && base.is_some_and(|b| b.scheme == url.scheme) {
                            state = State::SpecialRelativeOrAuthority;
                        } else if sp {
                            state = State::SpecialAuthoritySlashes;
                        } else if rest(1).first() == Some(&'/') {
                            state = State::PathOrAuthority;
                            p += 1;
                        } else {
                            url.path = Path::Opaque(String::new());
                            state = State::OpaquePath;
                        }
                    }
                    _ => {
                        buf.clear();
                        state = State::NoScheme;
                        p = -1;
                    }
                },
                State::NoScheme => {
                    let Some(b) = base else {
                        return Err(UrlError::Invalid);
                    };
                    if matches!(b.path, Path::Opaque(_)) {
                        if c != Some('#') {
                            return Err(UrlError::Invalid);
                        }
                        url.scheme = b.scheme.clone();
                        url.path = b.path.clone();
                        url.query = b.query.clone();
                        url.fragment = Some(String::new());
                        state = State::Fragment;
                    } else if b.scheme != "file" {
                        state = State::Relative;
                        p -= 1;
                    } else {
                        state = State::File;
                        p -= 1;
                    }
                }
                State::SpecialRelativeOrAuthority => {
                    if c == Some('/') && rest(1).first() == Some(&'/') {
                        state = State::SpecialAuthorityIgnoreSlashes;
                        p += 1;
                    } else {
                        state = State::Relative;
                        p -= 1;
                    }
                }
                State::PathOrAuthority => {
                    if c == Some('/') {
                        state = State::Authority;
                    } else {
                        state = State::Path;
                        p -= 1;
                    }
                }
                State::Relative => {
                    let b = base.ok_or(UrlError::Invalid)?;
                    url.scheme = b.scheme.clone();
                    let special = is_special(&url.scheme);
                    if c == Some('/') || (special && c == Some('\\')) {
                        state = State::RelativeSlash;
                    } else {
                        url.username = b.username.clone();
                        url.password = b.password.clone();
                        url.host = b.host.clone();
                        url.port = b.port;
                        url.path = b.path.clone();
                        url.query = b.query.clone();
                        if c == Some('?') {
                            url.query = Some(String::new());
                            state = State::Query;
                        } else if c == Some('#') {
                            url.fragment = Some(String::new());
                            state = State::Fragment;
                        } else if c.is_some() {
                            url.query = None;
                            url.shorten_path();
                            state = State::Path;
                            p -= 1;
                        }
                    }
                }
                State::RelativeSlash => {
                    if special && (c == Some('/') || c == Some('\\')) {
                        state = State::SpecialAuthorityIgnoreSlashes;
                    } else if c == Some('/') {
                        state = State::Authority;
                    } else {
                        let b = base.ok_or(UrlError::Invalid)?;
                        url.username = b.username.clone();
                        url.password = b.password.clone();
                        url.host = b.host.clone();
                        url.port = b.port;
                        state = State::Path;
                        p -= 1;
                    }
                }
                State::SpecialAuthoritySlashes => {
                    if c == Some('/') && rest(1).first() == Some(&'/') {
                        p += 1;
                    } else {
                        p -= 1;
                    }
                    state = State::SpecialAuthorityIgnoreSlashes;
                }
                State::SpecialAuthorityIgnoreSlashes => {
                    if c != Some('/') && c != Some('\\') {
                        state = State::Authority;
                        p -= 1;
                    }
                }
                State::Authority => {
                    if c == Some('@') {
                        if at_seen {
                            buf.insert_str(0, "%40");
                        }
                        at_seen = true;
                        for ch in buf.chars() {
                            if ch == ':' && !password_seen {
                                password_seen = true;
                                continue;
                            }
                            let target = if password_seen {
                                &mut url.password
                            } else {
                                &mut url.username
                            };
                            push_encoded(target, ch, Set::Userinfo);
                        }
                        buf.clear();
                    } else if c.is_none()
                        || matches!(c, Some('/' | '?' | '#'))
                        || (special && c == Some('\\'))
                    {
                        if at_seen && buf.is_empty() {
                            return Err(UrlError::Invalid);
                        }
                        p -= buf.chars().count() as isize + 1;
                        buf.clear();
                        state = State::Host;
                    } else if let Some(ch) = c {
                        buf.push(ch);
                    }
                }
                State::Host => {
                    if c == Some(':') && !inside_brackets {
                        if buf.is_empty() {
                            return Err(UrlError::InvalidHost);
                        }
                        url.host = Some(parse_host(&buf, !special)?);
                        buf.clear();
                        state = State::Port;
                    } else if c.is_none()
                        || matches!(c, Some('/' | '?' | '#'))
                        || (special && c == Some('\\'))
                    {
                        p -= 1;
                        if special && buf.is_empty() {
                            return Err(UrlError::InvalidHost);
                        }
                        url.host = Some(parse_host(&buf, !special)?);
                        buf.clear();
                        state = State::PathStart;
                    } else if let Some(ch) = c {
                        if ch == '[' {
                            inside_brackets = true;
                        }
                        if ch == ']' {
                            inside_brackets = false;
                        }
                        buf.push(ch);
                    }
                }
                State::Port => match c {
                    Some(ch) if ch.is_ascii_digit() => buf.push(ch),
                    _ if c.is_none()
                        || matches!(c, Some('/' | '?' | '#'))
                        || (special && c == Some('\\')) =>
                    {
                        if !buf.is_empty() {
                            let n: u32 = buf.parse().unwrap_or(u32::MAX);
                            if n > 65535 {
                                return Err(UrlError::Invalid);
                            }
                            url.port = if default_port(&url.scheme) == Some(n as u16) {
                                None
                            } else {
                                Some(n as u16)
                            };
                            buf.clear();
                        }
                        state = State::PathStart;
                        p -= 1;
                    }
                    _ => return Err(UrlError::Invalid),
                },
                State::File => {
                    url.scheme = "file".into();
                    url.host = Some(Host::Empty);
                    if c == Some('/') || c == Some('\\') {
                        state = State::FileSlash;
                    } else if let Some(b) = base.filter(|b| b.scheme == "file") {
                        url.host = b.host.clone();
                        url.path = b.path.clone();
                        url.query = b.query.clone();
                        if c == Some('?') {
                            url.query = Some(String::new());
                            state = State::Query;
                        } else if c == Some('#') {
                            url.fragment = Some(String::new());
                            state = State::Fragment;
                        } else if c.is_some() {
                            url.query = None;
                            if !starts_with_drive_letter(rest(0)) {
                                url.shorten_path();
                            } else {
                                url.path = Path::List(Vec::new());
                            }
                            state = State::Path;
                            p -= 1;
                        }
                    } else {
                        state = State::Path;
                        p -= 1;
                    }
                }
                State::FileSlash => {
                    if c == Some('/') || c == Some('\\') {
                        state = State::FileHost;
                    } else {
                        if let Some(b) = base.filter(|b| b.scheme == "file") {
                            url.host = b.host.clone();
                            if !starts_with_drive_letter(rest(0)) {
                                if let Path::List(l) = &b.path {
                                    if l.first().is_some_and(|s| is_normalized_drive_letter(s)) {
                                        url.path = Path::List(vec![l[0].clone()]);
                                    }
                                }
                            }
                        }
                        state = State::Path;
                        p -= 1;
                    }
                }
                State::FileHost => {
                    if c.is_none() || matches!(c, Some('/' | '\\' | '?' | '#')) {
                        p -= 1;
                        let bchars: Vec<char> = buf.chars().collect();
                        if is_drive_letter(&bchars) {
                            state = State::Path;
                        } else if buf.is_empty() {
                            url.host = Some(Host::Empty);
                            state = State::PathStart;
                        } else {
                            let mut h = parse_host(&buf, !special)?;
                            if h == Host::Domain("localhost".into()) {
                                h = Host::Empty;
                            }
                            url.host = Some(h);
                            buf.clear();
                            state = State::PathStart;
                        }
                    } else if let Some(ch) = c {
                        buf.push(ch);
                    }
                }
                State::PathStart => {
                    if special {
                        state = State::Path;
                        if c != Some('/') && c != Some('\\') {
                            p -= 1;
                        }
                    } else if c == Some('?') {
                        url.query = Some(String::new());
                        state = State::Query;
                    } else if c == Some('#') {
                        url.fragment = Some(String::new());
                        state = State::Fragment;
                    } else if c.is_some() {
                        state = State::Path;
                        if c != Some('/') {
                            p -= 1;
                        }
                    }
                }
                State::Path => {
                    let end = c.is_none()
                        || c == Some('/')
                        || (special && c == Some('\\'))
                        || matches!(c, Some('?' | '#'));
                    if end {
                        let slash = c == Some('/') || (special && c == Some('\\'));
                        if is_double_dot(&buf) {
                            url.shorten_path();
                            if !slash {
                                url.push_segment(String::new());
                            }
                        } else if is_single_dot(&buf) && !slash {
                            url.push_segment(String::new());
                        } else if !is_single_dot(&buf) {
                            let bchars: Vec<char> = buf.chars().collect();
                            let empty_path = matches!(&url.path, Path::List(l) if l.is_empty());
                            if url.scheme == "file" && empty_path && is_drive_letter(&bchars) {
                                buf = format!("{}:", bchars[0]);
                            }
                            url.push_segment(std::mem::take(&mut buf));
                        }
                        buf.clear();
                        if c == Some('?') {
                            url.query = Some(String::new());
                            state = State::Query;
                        }
                        if c == Some('#') {
                            url.fragment = Some(String::new());
                            state = State::Fragment;
                        }
                    } else if let Some(ch) = c {
                        push_encoded(&mut buf, ch, Set::Path);
                    }
                }
                State::OpaquePath => match c {
                    Some('?') => {
                        url.query = Some(String::new());
                        state = State::Query;
                    }
                    Some('#') => {
                        url.fragment = Some(String::new());
                        state = State::Fragment;
                    }
                    Some(' ') => {
                        let next = rest(1).first().copied();
                        if let Path::Opaque(s) = &mut url.path {
                            s.push_str(if matches!(next, Some('?' | '#')) {
                                "%20"
                            } else {
                                " "
                            });
                        }
                    }
                    Some(ch) => {
                        if let Path::Opaque(s) = &mut url.path {
                            push_encoded(s, ch, Set::C0);
                        }
                    }
                    None => {}
                },
                State::Query => match c {
                    Some('#') => {
                        url.fragment = Some(String::new());
                        state = State::Fragment;
                    }
                    Some(ch) => {
                        let set = if special {
                            Set::SpecialQuery
                        } else {
                            Set::Query
                        };
                        if let Some(q) = &mut url.query {
                            push_encoded(q, ch, set);
                        }
                    }
                    None => {}
                },
                State::Fragment => {
                    if let (Some(ch), Some(f)) = (c, &mut url.fragment) {
                        push_encoded(f, ch, Set::Fragment);
                    }
                }
            }
            if p >= chars.len() as isize {
                break;
            }
            p += 1;
        }
        Ok(url)
    }

    fn push_segment(&mut self, s: String) {
        if let Path::List(l) = &mut self.path {
            l.push(s);
        }
    }

    fn shorten_path(&mut self) {
        let file = self.scheme == "file";
        if let Path::List(l) = &mut self.path {
            if file && l.len() == 1 && is_normalized_drive_letter(&l[0]) {
                return;
            }
            l.pop();
        }
    }

    /// The scheme, lowercase, without the colon.
    pub fn scheme(&self) -> &str {
        &self.scheme
    }
    /// The username (percent-encoded).
    pub fn username(&self) -> &str {
        &self.username
    }
    /// The password (percent-encoded).
    pub fn password(&self) -> &str {
        &self.password
    }
    /// The host, if any.
    pub fn host(&self) -> Option<&Host> {
        self.host.as_ref()
    }
    /// The port if it is not the scheme's default.
    pub fn port(&self) -> Option<u16> {
        self.port
    }
    /// The query without `?`.
    pub fn query(&self) -> Option<&str> {
        self.query.as_deref()
    }
    /// The fragment without `#`.
    pub fn fragment(&self) -> Option<&str> {
        self.fragment.as_deref()
    }
    /// The serialized path.
    pub fn path(&self) -> String {
        match &self.path {
            Path::Opaque(s) => s.clone(),
            Path::List(l) => l.iter().map(|s| format!("/{s}")).collect(),
        }
    }

    /// `host` or `host:port`, as in `URL.host`.
    pub fn host_with_port(&self) -> String {
        match (&self.host, self.port) {
            (None, _) => String::new(),
            (Some(h), None) => h.serialize(),
            (Some(h), Some(p)) => format!("{}:{p}", h.serialize()),
        }
    }

    /// The origin serialization (`"null"` for opaque origins).
    pub fn origin(&self) -> String {
        match self.scheme.as_str() {
            "http" | "https" | "ws" | "wss" | "ftp" => {
                format!("{}://{}", self.scheme, self.host_with_port())
            }
            "blob" => match Url::parse(&self.path(), None) {
                Ok(inner) if matches!(inner.scheme(), "http" | "https") => inner.origin(),
                _ => "null".to_string(),
            },
            _ => "null".to_string(),
        }
    }

    /// The full serialization.
    pub fn href(&self) -> String {
        let mut out = format!("{}:", self.scheme);
        if let Some(h) = &self.host {
            out.push_str("//");
            if !self.username.is_empty() || !self.password.is_empty() {
                out.push_str(&self.username);
                if !self.password.is_empty() {
                    out.push(':');
                    out.push_str(&self.password);
                }
                out.push('@');
            }
            out.push_str(&h.serialize());
            if let Some(p) = self.port {
                out.push_str(&format!(":{p}"));
            }
        } else if let Path::List(l) = &self.path {
            if l.len() > 1 && l[0].is_empty() {
                out.push_str("/.");
            }
        }
        out.push_str(&self.path());
        if let Some(q) = &self.query {
            out.push('?');
            out.push_str(q);
        }
        if let Some(f) = &self.fragment {
            out.push('#');
            out.push_str(f);
        }
        out
    }
}
