//! Host parsing and serialization (WHATWG URL "host parser").

use crate::UrlError;

/// A URL host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Host {
    /// A domain, lowercase ASCII.
    Domain(String),
    /// An IPv4 address.
    Ipv4(u32),
    /// An IPv6 address as eight 16-bit pieces.
    Ipv6([u16; 8]),
    /// The host of a non-special URL (percent-encoded, not interpreted).
    Opaque(String),
    /// The empty host (`file:///x`).
    Empty,
}

impl Host {
    /// The serialized host (IPv6 in brackets).
    pub fn serialize(&self) -> String {
        match self {
            Host::Domain(s) | Host::Opaque(s) => s.clone(),
            Host::Ipv4(a) => format!(
                "{}.{}.{}.{}",
                a >> 24,
                (a >> 16) & 255,
                (a >> 8) & 255,
                a & 255
            ),
            Host::Ipv6(p) => format!("[{}]", serialize_ipv6(p)),
            Host::Empty => String::new(),
        }
    }
}

fn is_forbidden_host_cp(c: char) -> bool {
    matches!(
        c,
        '\0' | '\t'
            | '\n'
            | '\r'
            | ' '
            | '#'
            | '/'
            | ':'
            | '<'
            | '>'
            | '?'
            | '@'
            | '['
            | '\\'
            | ']'
            | '^'
            | '|'
    )
}

fn is_forbidden_domain_cp(c: char) -> bool {
    is_forbidden_host_cp(c) || c <= '\u{1f}' || c == '%' || c == '\u{7f}'
}

pub(crate) fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let hex = |i: usize| b.get(i).and_then(|&x| (x as char).to_digit(16));
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if let (b'%', Some(h), Some(l)) = (b[i], hex(i + 1), hex(i + 2)) {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

/// Parses a host. `opaque` is true for non-special URLs.
pub(crate) fn parse_host(input: &str, opaque: bool) -> Result<Host, UrlError> {
    if let Some(rest) = input.strip_prefix('[') {
        let inner = rest.strip_suffix(']').ok_or(UrlError::InvalidHost)?;
        return parse_ipv6(inner).map(Host::Ipv6);
    }
    if opaque {
        if input.chars().any(is_forbidden_host_cp) {
            return Err(UrlError::InvalidHost);
        }
        let mut out = String::new();
        for c in input.chars() {
            crate::encode::push_encoded(&mut out, c, crate::encode::Set::C0);
        }
        return Ok(Host::Opaque(out));
    }
    let bytes = percent_decode(input);
    let decoded = String::from_utf8_lossy(&bytes).into_owned();
    if !decoded.is_ascii() {
        return Err(UrlError::Unsupported);
    }
    let domain = decoded.to_ascii_lowercase();
    if domain.is_empty() || domain.chars().any(is_forbidden_domain_cp) {
        return Err(UrlError::InvalidHost);
    }
    if ends_in_a_number(&domain) {
        return parse_ipv4(&domain).map(Host::Ipv4);
    }
    Ok(Host::Domain(domain))
}

fn ends_in_a_number(s: &str) -> bool {
    let mut parts: Vec<&str> = s.split('.').collect();
    if parts.last() == Some(&"") {
        if parts.len() == 1 {
            return false;
        }
        parts.pop();
    }
    let last = parts[parts.len() - 1];
    if !last.is_empty() && last.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    parse_ipv4_number(last).is_some()
}

fn parse_ipv4_number(s: &str) -> Option<u64> {
    if s.is_empty() {
        return None;
    }
    let (digits, radix) = if let Some(r) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        (r, 16)
    } else if s.len() >= 2 && s.starts_with('0') {
        (&s[1..], 8)
    } else {
        (s, 10)
    };
    if digits.is_empty() {
        return Some(0);
    }
    let mut v: u64 = 0;
    for c in digits.chars() {
        let d = c.to_digit(radix)?;
        v = v
            .saturating_mul(u64::from(radix))
            .saturating_add(u64::from(d));
    }
    Some(v)
}

fn parse_ipv4(s: &str) -> Result<u32, UrlError> {
    let mut parts: Vec<&str> = s.split('.').collect();
    if parts.last() == Some(&"") && parts.len() > 1 {
        parts.pop();
    }
    if parts.len() > 4 {
        return Err(UrlError::InvalidHost);
    }
    let mut nums = Vec::new();
    for p in &parts {
        nums.push(parse_ipv4_number(p).ok_or(UrlError::InvalidHost)?);
    }
    let last = nums[nums.len() - 1];
    if nums[..nums.len() - 1].iter().any(|&n| n > 255) {
        return Err(UrlError::InvalidHost);
    }
    if last >= 256u64.pow(5 - nums.len() as u32) {
        return Err(UrlError::InvalidHost);
    }
    let mut ipv4 = last;
    for (i, n) in nums[..nums.len() - 1].iter().enumerate() {
        ipv4 += n * 256u64.pow(3 - i as u32);
    }
    Ok(ipv4 as u32)
}

fn parse_ipv6(input: &str) -> Result<[u16; 8], UrlError> {
    let c: Vec<char> = input.chars().collect();
    let mut a = [0u16; 8];
    let mut idx = 0usize;
    let mut compress: Option<usize> = None;
    let mut p = 0usize;
    let at = |p: usize| c.get(p).copied();
    let bad = Err(UrlError::InvalidHost);
    if at(p) == Some(':') {
        if at(p + 1) != Some(':') {
            return bad;
        }
        p += 2;
        idx += 1;
        compress = Some(idx);
    }
    while at(p).is_some() {
        if idx == 8 {
            return bad;
        }
        if at(p) == Some(':') {
            if compress.is_some() {
                return bad;
            }
            p += 1;
            idx += 1;
            compress = Some(idx);
            continue;
        }
        let (mut value, mut len) = (0u32, 0);
        while len < 4 {
            match at(p).and_then(|ch| ch.to_digit(16)) {
                Some(d) => {
                    value = value * 16 + d;
                    p += 1;
                    len += 1;
                }
                None => break,
            }
        }
        if at(p) == Some('.') {
            if len == 0 {
                return bad;
            }
            p -= len;
            if idx > 6 {
                return bad;
            }
            let mut seen = 0;
            while at(p).is_some() {
                let mut piece: Option<u32> = None;
                if seen > 0 {
                    if at(p) == Some('.') && seen < 4 {
                        p += 1;
                    } else {
                        return bad;
                    }
                }
                if !at(p).is_some_and(|ch| ch.is_ascii_digit()) {
                    return bad;
                }
                while let Some(d) = at(p).and_then(|ch| ch.to_digit(10)) {
                    piece = match piece {
                        None => Some(d),
                        Some(0) => return bad,
                        Some(v) => Some(v * 10 + d),
                    };
                    if piece.unwrap_or(0) > 255 {
                        return bad;
                    }
                    p += 1;
                }
                a[idx] = a[idx] * 0x100 + piece.unwrap_or(0) as u16;
                seen += 1;
                if seen == 2 || seen == 4 {
                    idx += 1;
                }
            }
            if seen != 4 {
                return bad;
            }
            break;
        } else if at(p) == Some(':') {
            p += 1;
            if at(p).is_none() {
                return bad;
            }
        } else if at(p).is_some() {
            return bad;
        }
        a[idx] = value as u16;
        idx += 1;
    }
    if let Some(comp) = compress {
        let mut swaps = idx - comp;
        let mut i = 7;
        while i != 0 && swaps > 0 {
            a.swap(i, comp + swaps - 1);
            i -= 1;
            swaps -= 1;
        }
    } else if idx != 8 {
        return bad;
    }
    Ok(a)
}

fn serialize_ipv6(p: &[u16; 8]) -> String {
    // First longest run of zero pieces with length > 1.
    let (mut best, mut best_len, mut i) = (None, 1, 0);
    while i < 8 {
        if p[i] == 0 {
            let start = i;
            while i < 8 && p[i] == 0 {
                i += 1;
            }
            if i - start > best_len {
                best = Some(start);
                best_len = i - start;
            }
        } else {
            i += 1;
        }
    }
    let mut out = String::new();
    let mut ignore0 = false;
    for (i, piece) in p.iter().enumerate() {
        if ignore0 && *piece == 0 {
            continue;
        }
        ignore0 = false;
        if best == Some(i) {
            out.push_str(if i == 0 { "::" } else { ":" });
            ignore0 = true;
            continue;
        }
        out.push_str(&format!("{piece:x}"));
        if i != 7 {
            out.push(':');
        }
    }
    out
}
