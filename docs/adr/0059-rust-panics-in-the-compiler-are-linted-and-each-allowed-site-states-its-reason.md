# Rust panics in the compiler are linted, and each allowed site states its reason

Rust panics in `oskac` and its crates are bugs, not program stops (the language's own `P00xx` stops are a separate matter), and the one lint that covered them, `unwrap_used`, left about 80 non-test `expect` calls, 65 `unreachable!` and about 12 `panic!` sites unchecked. The workspace denies `clippy::expect_used`, `panic`, `unreachable`, `todo` and `unimplemented` in every crate, test code included, once the rollout below lands, so `scripts/check.sh` (`cargo clippy --all-targets -- -D warnings`) rejects a new site. A site that records a real invariant is allowed with `#[expect(clippy::..., reason = "...")]`, never `#[allow]`, so the exception fails the build when the code stops needing it. `oska-sys` also enables `clippy::indexing_slicing` and `clippy::arithmetic_side_effects`, because a wrong index or size there is memory-unsafe.

We chose lints over a grep count script because Clippy reads the syntax tree and the existing gate runs it for free. We included tests so one rule covers all code. We left out indexing and arithmetic in the other crates because release builds wrap on overflow rather than panic, and because the number of indexing sites (about 700) is large against its value until we know which are reachable from untrusted input. We did not touch `panic = "abort"` in the `dist` profile, `catch_unwind` in `oska-eval`, or `forbid(unsafe_code)` (see [ADR 0009](0009-oska-sys-is-the-only-crate-with-unsafe.md)). Miri on `oska-sys` was considered and put off.

## Consequences

- Each lint is turned on in its own pull request, across all crates, with every existing site fixed or annotated in that pull request.
- The 65 `unreachable!` in `oska-run` stay as annotated invariants. Removing them needs a typed checker output, which is a separate design decision.
- Research: `docs/research/2026-11-reduce-unsafe-and-panics.md`.
