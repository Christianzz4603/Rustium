# HTML conformance status

Measured, not claimed. Rustium does **not** claim HTML standards compliance;
this file records what the tree-construction vectors currently show.

## How to reproduce

The vectors are maintained in web-platform-tests (html5lib-tests moved its
tree-construction data there) and are not vendored here.

```sh
git clone --depth 1 --filter=blob:none --sparse https://github.com/web-platform-tests/wpt
git -C wpt sparse-checkout set html/syntax/parsing
cargo run -p html5lib-runner -- wpt/html/syntax/parsing/resources            # summary
cargo run -p html5lib-runner -- wpt/html/syntax/parsing/resources -v --file tests1.dat --limit 5
```

Run in the debug profile: release builds use `panic = "abort"`, and the runner
relies on catching panics so one crash counts as one failure.

## What is compared

- Only the resulting tree, dumped in the html5lib format. The `#errors` lists are **not** compared.
- Tests marked `#script-off` run with `scripting: false`; all others with `scripting: true`.
- **Skipped** (counted separately, never as passes): fragment tests whose context element is namespaced (`svg x`, `math x`).
- A panic is a failure.

## Results

WPT commit `fa649586f35119af9032312ef21e300e41d1c3b6`.

| Stage | Pass / run | Rate | Skipped |
|-------|-----------:|-----:|--------:|
| Runner introduced (simplified tables) | 1051 / 1891 | 55.6% | 67 |
| Table mode family + foster parenting + quirks approximation | 1221 / 1891 | 64.6% | 67 |
| In head noscript | 1247 / 1891 | 65.9% | 67 |
| Script-data escape states, `</script` at EOF | 1311 / 1891 | 69.3% | 67 |
| Frameset modes + `frameset-ok` | 1376 / 1891 | 72.8% | 67 |
| DOCTYPE public/system identifiers + spec quirks detection | 1397 / 1891 | 73.9% | 67 |
| Full named character reference table | 1414 / 1891 | 74.8% | 67 |
| EOF-in-comment drops pending dashes (tokenizer-runner finding) | 1415 / 1891 | 74.8% | 67 |
| In select / in select in table (fitted to vectors) | 1430 / 1891 | 75.6% | 67 |

Files where every run vector passes: `blocks`, `comments01`, `doctype01`, `entities01`,
`entities02`, `inbody01`, `isindex`, `menuitem-element`, `noscript01`,
`pending-spec-changes-plain-text-unsafe`, `quirks01`, `ruby`, `scriptdata01`, `tests2`,
`tests3`, `tests5`, `tests6`, `tests8`, `tests14`, `tests15`, `tests16`, `tests17`,
`tests22`, `tests23`, `tests24`, `tests25`, `tricky01`, `void-in-phrasing`.

## Remaining failures, by cause

| Area | Vectors (fail count) |
|------|----------------------|
| `<template>` (no template contents, no template insertion mode) | template.dat (124) |
| Processing-instruction nodes expected by current vectors; Rustium emits bogus comments | processing-instructions.dat (84) |
| Foreign content (svg, math, namespaced attributes, integration points) | tests9 (25), tests10 (52), tests11 (13), tests19 (part), tests24, svg, math |
| In select: a few vectors left | tests1 (1 select case), webkit02, tests_innerHTML_1 (not triaged individually) |
| `html5test-com` (9 left), `webkit01` (8) | foreign content, `<?import ...>` processing instruction, and one select case |
| `tests21`, `domjs-unsafe`, most of `plain-text-unsafe`, `webkit02`, `tests20`, `tests26` | triaged by sampling: SVG/MathML foreign content (including `<![CDATA[`), so they are covered by the foreign-content row |

Triage was done by reading the first failures of each file, not every failure; some failures in these files may have other causes.

Update this file whenever the runner's total changes, with the WPT commit used.

## Tokenizer vectors

The html5lib-tests `tokenizer/*.test` files, run by `tools/tokenizer-runner`
(own minimal JSON reader, no dependencies):

```sh
git clone --depth 1 https://github.com/html5lib/html5lib-tests
cargo run -p tokenizer-runner -- html5lib-tests/tokenizer            # summary
cargo run -p tokenizer-runner -- html5lib-tests/tokenizer -v --file test3
```

Result: **6951 of 6980 run pass (99.6%)**, 66 skipped. Only tokens are compared (not the `errors` lists);
consecutive character tokens are merged. Skipped and counted: the `CDATA section state` initial state,
inputs with lone UTF-16 surrogates (not representable as Rust strings), `ProcessingInstruction` expectations
that the runner does not model, and `xmlViolationTests`.

The 29 failures, all known and understood:

| Cause | Vectors |
|-------|---------|
| `<?` handling: current vectors expect no comment token for `<?x`; Rustium emits a bogus comment (same open question as processing-instructions.dat above) | 25 |
| NUL in the data state is dropped instead of emitted as a character (documented deviation; the tree builder would have to ignore it per mode) | 4 |

## CSS tokenizer, component values, rules and declarations

`crates/rustium-css` implements the CSS Syntax Module Level 3 tokenizer, grouping into
component values (blocks and functions, built with an explicit stack), and a generic parser
for declaration lists, rule lists, stylesheets and single items (preludes, values and blocks
stay unparsed). It is run against seven files of
<https://github.com/SimonSapin/css-parsing-tests> (not vendored) with `tools/css-runner`:

**123 of 123 run pass (100%); 13 skipped.** Files run: `component_value_list`,
`one_component_value`, `declaration_list`, `one_declaration`, `rule_list`, `stylesheet`,
`one_rule`. Not run: `blocks_contents` (nested rules; not implemented), `stylesheet_bytes`
(needs encoding detection), `An+B`, and the color files (no parser for them yet).

Skipped, on purpose, and counted:
- 9 vectors expecting `unicode-range` tokens and 2 expecting `~=`-style match tokens: both
  were removed from the spec, so the current tokenizer does not produce them.
- 2 vectors expecting `["error", ")"]`-style entries for mismatched closers (this layer keeps a
  mismatched closer as a plain token and reports no error for it).

Comparison limits: numbers are compared by value and integer/number type only (the tokenizer
keeps no source text), percentages by value only, and of the tokenizer's parse errors only
`eof-in-string` and `eof-in-url` are compared (as counts, component lists only). The runner
was checked to be able to fail: breaking the `!important` check made 3 vectors fail. The runs
found one real bug (a lone `\` at end of input must be a valid escape yielding U+FFFD), fixed
with a regression test. This is a measurement on parts of one suite, not a compliance claim.
Other evidence: hand-written tests, seeded fuzz tests, linear-time checks, and 100,000-deep
nesting tests for parsing and dropping.

## URL parser (WHATWG URL)

Measured with `tools/url-runner` against web-platform-tests `url/resources/urltestdata.json`
(904 entries; the vectors are not vendored):

- **872 of 872 run vectors pass (100%), 32 skipped.** All 32 skipped vectors need IDNA
  (non-ASCII domains, fullwidth digits, soft hyphens, percent-encoded non-ASCII in hosts):
  `rustium-url` returns `UrlError::Unsupported` for them instead of guessing, and the runner
  counts them as skipped (`-v` lists them).
- Compared per vector: href, protocol, username, password, host, hostname, port, pathname,
  search, hash and origin.
- The first run failed 239 vectors because of one bug in how the end-of-input pointer was
  handled after the authority state; fixed. A second run found the opaque-path space rule
  (a space before `?` or `#` becomes `%20`) and `blob:` origins; both fixed.
- Not covered: `setters_tests.json` (there are no setters), `toascii.json` and the IDNA
  tests (no IDNA), `percent-encoding.json` (query encodings other than UTF-8), and
  `urltestdata-javascript-only.json`. This is a measurement on one suite, not a compliance
  claim. Other evidence: 7 hand-written tests including 20,000 seeded fuzz inputs checking
  that a serialization re-parses to itself, and a 100,000-segment `..` path.
