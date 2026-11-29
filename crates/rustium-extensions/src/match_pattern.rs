//! Match patterns (`<scheme>://<host><path>`) as used in `permissions`,
//! `host_permissions` and content-script `matches`.

/// Whether `p` is a well-formed match pattern: `<all_urls>`, or a scheme
/// (`*`, `http`, `https`, `ws`, `wss`, `ftp`, `file`, `data`), `://`, a host
/// (`*`, `*.name`, or a name without wildcards; empty only for `file`), and a
/// path starting with `/` (which may contain `*`).
pub fn is_valid_match_pattern(p: &str) -> bool {
    if p == "<all_urls>" {
        return true;
    }
    let Some((scheme, rest)) = p.split_once("://") else {
        return false;
    };
    if !matches!(
        scheme,
        "*" | "http" | "https" | "ws" | "wss" | "ftp" | "file" | "data"
    ) {
        return false;
    }
    let Some(slash) = rest.find('/') else {
        return false;
    };
    let (host, _path) = rest.split_at(slash);
    if host.is_empty() {
        return scheme == "file";
    }
    if scheme == "file" {
        return false;
    }
    let name = host.strip_prefix("*.").unwrap_or(host);
    host == "*"
        || (!name.is_empty()
            && !name.contains('*')
            && !name.contains(['\0', ' ', '\t', '\n', '\r', '/', '@', '#', '?']))
}

/// Whether the pattern covers (essentially) every web page: `<all_urls>`, or a
/// web scheme (`*`, `http`, `https`) with host `*`.
pub fn is_all_sites_pattern(p: &str) -> bool {
    if p == "<all_urls>" {
        return true;
    }
    match p.split_once("://") {
        Some((scheme, rest)) => {
            matches!(scheme, "*" | "http" | "https") && rest.split('/').next() == Some("*")
        }
        None => false,
    }
}
