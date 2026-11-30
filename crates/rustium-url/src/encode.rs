//! Percent-encode sets.

#[derive(Clone, Copy)]
pub(crate) enum Set {
    C0,
    Fragment,
    Query,
    SpecialQuery,
    Path,
    Userinfo,
}

fn in_set(c: char, set: Set) -> bool {
    let c0 = !(' '..='~').contains(&c);
    let fragment = c0 || matches!(c, ' ' | '"' | '<' | '>' | '`');
    let query = c0 || matches!(c, ' ' | '"' | '#' | '<' | '>');
    let path = query || matches!(c, '?' | '^' | '`' | '{' | '}');
    match set {
        Set::C0 => c0,
        Set::Fragment => fragment,
        Set::Query => query,
        Set::SpecialQuery => query || c == '\'',
        Set::Path => path,
        Set::Userinfo => path || matches!(c, '/' | ':' | ';' | '=' | '@' | '[' | '\\' | ']' | '|'),
    }
}

pub(crate) fn push_encoded(out: &mut String, c: char, set: Set) {
    if in_set(c, set) {
        let mut buf = [0u8; 4];
        for b in c.encode_utf8(&mut buf).bytes() {
            out.push_str(&format!("%{b:02X}"));
        }
    } else {
        out.push(c);
    }
}
