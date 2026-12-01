# Tor, fingerprinting and extensions

Status: early groundwork. Read the limits first; they matter more than the features.

## What exists today

| Piece | Where | State |
|-------|-------|-------|
| SOCKS5 client (RFC 1928/1929), CONNECT only, with Tor's onion error codes | `crates/rustium-net` (`socks5`) | Implemented. Tested against in-memory and loopback fakes (13 tests), **not** against a real Tor daemon. |
| Stream isolation | `Credentials::isolated(session, group)` | Different `(session, group)` pairs give different SOCKS credentials, which Tor's default `IsolateSOCKSAuth` puts on separate circuits. The embedder picks the group (for example the top-level site). Not verified against real Tor. |
| No local DNS | `socks5::handshake` | Host names are always sent to the proxy as names (never resolved here); only IP literals use address types. |
| Fail closed | `socks5::connect` | Any proxy error is an error. There is no direct-connection fallback. A non-loopback proxy is refused unless `allow_remote_proxy` is set. |
| `.onion` detection | `socks5::is_onion_host` | The loader refuses `.onion` names in direct mode and sends them to the proxy in Tor mode. Nothing else routes by it. |
| Strict JSON parser | `crates/rustium-json` | Implemented (RFC 8259 grammar, depth limit 128, rejects lone surrogates). 7 tests, plus a one-off differential run against Python's `json` on 25,000 generated inputs with 0 accept/reject disagreements (not a permanent test). |
| Extension manifest reader and Tor-mode checks | `crates/rustium-extensions` | Reads `manifest.json` (MV2 and MV3), validates required fields and match patterns, reports recognized-but-unsupported and unknown keys, classifies permissions against the Tor-mode rules (refuse `proxy`, `dns`, `nativeMessaging`; warn on broad access), and has an in-memory install/enable/grant store (extensions start disabled; entering Tor mode disables all and clears optional grants; Tor-mode enabling needs the user to acknowledge each warning; optional permissions can only be granted if the manifest lists them, and `proxy`/`dns`/`nativeMessaging` are refused in Tor mode). 17 tests. The store is policy only and is not persisted to disk. **No extension can run**: `Report::runnable` is always false. Key and permission lists are from memory, not a complete reference. |
| Fingerprint policy | `crates/rustium-privacy` | A policy struct (`off()`, `strict()`), plus pure functions for letterboxing, timer coarsening and request-header normalization (6 tests). |
| Enforcement table | `rustium_privacy::enforcement_status()` | Lists every policy item. **Nothing is enforced end to end today**: the engine has no networking, JavaScript, canvas, font or layout stage to call these from. |

## What does not exist

- TLS (so no `https://`, and Tor mode cannot load HTTPS sites yet), cookies, cache, and a guarantee that no other component bypasses the loader. `rustium-url`, `rustium-http` and `rustium-loader` exist, but the loader has only been tested against loopback fake servers and a fake SOCKS proxy, never a real Tor daemon.
- Tor itself. Rustium would talk to a Tor daemon's SOCKS port (default 127.0.0.1:9050; Tor Browser's bundled tor uses 9150). Embedding a Tor implementation (for example Arti, the Rust one) is an open decision, D10 below; it would be a large third-party dependency and has not been evaluated.
- Tor control port, bridges, pluggable transports, "new identity", circuit display.
- Enforcement of canvas, WebRTC, fonts, time zone and hardware-concurrency items (they need a JS engine and renderer first).
- Tor's SOCKS RESOLVE extensions.
- Any extension runtime (below): only the manifest reader and policy checks exist.

## Limits you should not paper over

1. **Rustium is not Tor Browser and will not be anonymous like it.** Tor Browser's protection comes from every user looking the same: the same engine (Firefox ESR), the same behavior, the same fonts and layout. A new engine behaves differently in thousands of small ways (layout, JS quirks, fonts, timing), so even with every policy item on it forms its own, tiny anonymity set. Fingerprint resistance here reduces the surface; it does not make a user blend in. For strong anonymity today, use Tor Browser.
2. Routing through Tor hides your IP address from sites. It does not hide what you do while logged in, and it does not protect against bugs in the engine that bypass the proxy. The rule that keeps it honest: *every* byte the engine sends (page loads, subresources, DNS, WebRTC, extensions, updates, telemetry) goes through one network path that is either the proxy or nothing.
3. The numbers in `strict()` (100 ms timers, 200x100 letterbox grid, 4 cores) are this project's choices for uniformity. They are not copies of Tor Browser's values, and they have not been compared to any fingerprinting test.

## Firefox extensions together with Tor

Goal: let a user run Firefox (WebExtensions) add-ons while Tor mode is on. What that takes, and what is true now:

- **Today: nothing runs.** Extensions need a JavaScript engine (Phase 7), the `browser.*`/`chrome.*` APIs, a content-script injector, a background page or service worker, and a permission UI. None exist. Nothing here should be described as "Firefox extension support" until an extension actually loads and runs in a test.
- **Built so far:** the `manifest.json` reader/validator (manifest v2 and v3) in `rustium-extensions`, which reports every key it does not support instead of ignoring it, and the Tor-mode permission checks below. Also built: the in-memory enable/grant store. Next: persisting it, then the runtime once the JS engine exists.
- **Compatibility limits to expect:** extensions that depend on Gecko-specific behavior, legacy XUL/XPCOM add-ons, native messaging, and some `webRequest` or `proxy` API uses will not work or must be refused.
- **Rules for extensions in Tor mode (design, not implemented):**
  1. Extension network requests use the same single network path as pages; the `proxy` API and any extension-opened sockets cannot bypass it.
  2. Installed extensions are themselves fingerprintable (a page can often detect which ones are present), and extensions can read every page. So Tor mode starts with extensions off and lets the user enable specific ones from an explicit allowlist, with a warning that this makes them stand out.
  3. Permissions are granted per extension and shown to the user; "all URLs" is a prominent, separate grant.
  4. Extension storage and cookies follow the same first-party isolation as pages.

## Decisions

| # | Decision | Status |
|---|----------|--------|
| D10 | Tor connectivity: external `tor` daemon over SOCKS (implemented) vs embedded Arti | Open. Evaluate when `rustium-net` has HTTP and TLS, against the "no outsourced core functionality" rule. |
| D11 | Extension API surface and how the JS engine exposes `browser.*` | Open. Depends on D4 (JS engine). |
| D12 | One network path: all traffic through a single loader that Tor mode can pin to the proxy | Made as a rule; to be enforced in the future `rustium-net` loader. |
