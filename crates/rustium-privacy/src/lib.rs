//! Fingerprint-reduction policy for the Rustium engine.
//!
//! This crate holds the *policy* and the pure functions that implement parts
//! of it. Most of the policy cannot be enforced yet, because the engine has no
//! JavaScript, canvas, fonts, layout or networking stack to enforce it in.
//! [`enforcement_status`] lists, item by item, what is enforced today and what
//! is not, so nothing is silently ignored.
//!
//! None of this makes Rustium anonymous or equal to Tor Browser: see
//! docs/PRIVACY.md.

/// What a page may do with pixels read back from a canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanvasReadback {
    /// Reads succeed with real data.
    Allow,
    /// Reads return blank, uniform data.
    Block,
}

/// Which `Referer` value to send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReferrerPolicy {
    /// Send the normal referrer.
    Default,
    /// Never send one.
    None,
}

/// A set of values the engine should present identically to every site.
#[derive(Debug, Clone, PartialEq)]
pub struct FingerprintPolicy {
    /// Value for the `User-Agent` header and `navigator.userAgent`.
    pub user_agent: String,
    /// Value for `Accept-Language` and `navigator.languages`.
    pub accept_language: String,
    /// Report UTC as the time zone.
    pub utc_timezone: bool,
    /// Timer resolution in milliseconds for `performance.now()` and `Date`;
    /// `0.0` means no coarsening.
    pub timer_resolution_ms: f64,
    /// Round the page-visible window size down to a coarse grid.
    pub letterboxing: bool,
    /// Canvas readback behavior.
    pub canvas_readback: CanvasReadback,
    /// Referrer behavior.
    pub referrer: ReferrerPolicy,
    /// Uniform `navigator.hardwareConcurrency`; `None` leaves the real value.
    pub hardware_concurrency: Option<u32>,
    /// Only these font families may be used by pages; empty means "no limit".
    pub font_allowlist: Vec<String>,
    /// Disable WebRTC (it can reveal local and public addresses).
    pub disable_webrtc: bool,
}

impl FingerprintPolicy {
    /// No reduction: the engine's real values.
    pub fn off() -> Self {
        FingerprintPolicy {
            user_agent: "Rustium".into(),
            accept_language: "en-US,en;q=0.5".into(),
            utc_timezone: false,
            timer_resolution_ms: 0.0,
            letterboxing: false,
            canvas_readback: CanvasReadback::Allow,
            referrer: ReferrerPolicy::Default,
            hardware_concurrency: None,
            font_allowlist: Vec::new(),
            disable_webrtc: false,
        }
    }

    /// The strictest preset, intended for use with Tor. Values are choices made
    /// for uniformity; they are not copies of any other browser's values.
    pub fn strict() -> Self {
        FingerprintPolicy {
            user_agent: "Rustium".into(),
            accept_language: "en-US,en;q=0.5".into(),
            utc_timezone: true,
            timer_resolution_ms: 100.0,
            letterboxing: true,
            canvas_readback: CanvasReadback::Block,
            referrer: ReferrerPolicy::None,
            hardware_concurrency: Some(4),
            font_allowlist: Vec::new(),
            disable_webrtc: true,
        }
    }
}

/// Smallest letterboxed content size.
pub const MIN_LETTERBOX: (u32, u32) = (200, 100);
const STEP: (u32, u32) = (200, 100);

/// Rounds a content-area size down to a multiple of 200 x 100 CSS pixels
/// (never below 200 x 100), so the page learns only a coarse size. The grid is
/// this project's own choice, not a copy of Tor Browser's buckets.
pub fn letterbox(width: u32, height: u32) -> (u32, u32) {
    let r = |v: u32, step: u32, min: u32| (v / step * step).max(min);
    (
        r(width, STEP.0, MIN_LETTERBOX.0),
        r(height, STEP.1, MIN_LETTERBOX.1),
    )
}

/// Rounds a time in milliseconds down to a multiple of `resolution_ms`.
/// Non-finite times become `0.0`; a resolution that is not a positive finite
/// number leaves the (finite) time unchanged.
pub fn coarsen_time_ms(t: f64, resolution_ms: f64) -> f64 {
    if !t.is_finite() {
        return 0.0;
    }
    if !(resolution_ms.is_finite() && resolution_ms > 0.0) {
        return t;
    }
    (t / resolution_ms).floor() * resolution_ms
}

/// Applies the policy to an outgoing request's headers, in place: sets
/// `User-Agent` and `Accept-Language`, and drops `Referer` when the policy
/// says so. Header names are matched case-insensitively. Other headers are
/// left alone (they are not part of this policy yet).
pub fn apply_request_headers(headers: &mut Vec<(String, String)>, p: &FingerprintPolicy) {
    let set = |headers: &mut Vec<(String, String)>, name: &str, value: &str| {
        headers.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
        headers.push((name.to_string(), value.to_string()));
    };
    set(headers, "User-Agent", &p.user_agent);
    set(headers, "Accept-Language", &p.accept_language);
    if p.referrer == ReferrerPolicy::None {
        headers.retain(|(n, _)| !n.eq_ignore_ascii_case("referer"));
    }
}

/// Whether the engine enforces a policy item today.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// A function in this workspace implements it, but nothing calls it yet
    /// because the stage that would is missing.
    FunctionOnly,
    /// Nothing implements it.
    NotEnforced,
}

/// Every policy item and whether it is enforced. Nothing is `Enforced`: the
/// engine has no networking, JavaScript or layout stage to call these from.
pub fn enforcement_status() -> Vec<(&'static str, Status)> {
    vec![
        (
            "user_agent / accept_language / referrer (request headers)",
            Status::FunctionOnly,
        ),
        ("letterboxing", Status::FunctionOnly),
        ("timer_resolution_ms", Status::FunctionOnly),
        ("utc_timezone", Status::NotEnforced),
        ("canvas_readback", Status::NotEnforced),
        ("hardware_concurrency", Status::NotEnforced),
        ("font_allowlist", Status::NotEnforced),
        ("disable_webrtc", Status::NotEnforced),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letterbox_rounds_down_to_the_grid() {
        assert_eq!(letterbox(1366, 768), (1200, 700));
        assert_eq!(letterbox(1920, 1080), (1800, 1000));
        assert_eq!(letterbox(1200, 700), (1200, 700));
        assert_eq!(letterbox(0, 0), MIN_LETTERBOX);
        assert_eq!(letterbox(199, 99), MIN_LETTERBOX);
        assert_eq!(letterbox(u32::MAX, u32::MAX).0 % 200, 0);
    }

    #[test]
    fn letterbox_never_grows_and_is_idempotent() {
        for w in (0..3000).step_by(7) {
            for h in (0..2000).step_by(13) {
                let (a, b) = letterbox(w, h);
                assert!(a <= w.max(200) && b <= h.max(100));
                assert_eq!(letterbox(a, b), (a, b));
            }
        }
    }

    #[test]
    fn time_is_coarsened() {
        assert_eq!(coarsen_time_ms(1234.5, 100.0), 1200.0);
        assert_eq!(coarsen_time_ms(99.99, 100.0), 0.0);
        assert_eq!(coarsen_time_ms(5.5, 0.0), 5.5);
        assert_eq!(coarsen_time_ms(5.5, f64::NAN), 5.5);
        assert_eq!(coarsen_time_ms(f64::NAN, 100.0), 0.0);
        assert_eq!(coarsen_time_ms(f64::INFINITY, 100.0), 0.0);
    }

    #[test]
    fn headers_are_normalized() {
        let mut h = vec![
            ("user-agent".to_string(), "Custom/9".to_string()),
            ("Referer".to_string(), "https://a.example/x".to_string()),
            ("Accept".to_string(), "*/*".to_string()),
        ];
        apply_request_headers(&mut h, &FingerprintPolicy::strict());
        assert!(h.iter().any(|(n, v)| n == "User-Agent" && v == "Rustium"));
        assert!(h.iter().any(|(n, _)| n == "Accept-Language"));
        assert!(h.iter().any(|(n, _)| n == "Accept"));
        assert!(!h.iter().any(|(n, _)| n.eq_ignore_ascii_case("referer")));
        assert_eq!(
            h.iter()
                .filter(|(n, _)| n.eq_ignore_ascii_case("user-agent"))
                .count(),
            1
        );
    }

    #[test]
    fn off_keeps_the_referrer() {
        let mut h = vec![("Referer".to_string(), "x".to_string())];
        apply_request_headers(&mut h, &FingerprintPolicy::off());
        assert!(h.iter().any(|(n, _)| n == "Referer"));
    }

    #[test]
    fn status_table_is_honest() {
        let s = enforcement_status();
        assert!(s
            .iter()
            .all(|(_, st)| matches!(st, Status::FunctionOnly | Status::NotEnforced)));
        assert!(s
            .iter()
            .any(|(n, st)| *n == "canvas_readback" && *st == Status::NotEnforced));
    }
}
