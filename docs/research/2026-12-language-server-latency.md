# Does `oskac lsp` meet its latency budget without incremental checking?

Date of access: 2026-12-05. Repo snapshot: branch `spec/275-language-server` on `main`. Statements marked "Inference:" are my conclusions.

This is the dated latency section that ticket #1218 asks for. The language server research note (`docs/research/2026-12-language-server.md`) is still in PR #1210, so these numbers sit in their own file; move them under a dated heading there when that note is on `main`.

## Summary

- The budget in spec #275 is diagnostics within 200 ms of the last keystroke and a cold start under 2 s. It holds with a wide margin on every package measured: whole-package re-checking is fast enough, so no per-body incremental check is proposed.
- Inference: the 60 ms debounce is most of the time of an edit; the check itself took about 2 to 30 ms.

## Method

`scripts/lsp-latency.py` builds throwaway packages of 1, 10 and 40 modules of 25 functions each, starts the release `oskac lsp`, and times what a client sees: process start to the first diagnostics, an edit to the diagnostics that follow, a hover, and the server's peak resident memory (`VmHWM`). Hardware: a 4-core Intel Xeon at 2.1 GHz in a cloud container, one run each.

Limits of the measurement. The packages are generated and simple; the repository holds no large Oska package. The check is timed as a whole, not by pass (parse, collect, resolve, bodies, authority, hoist), and the index build is inside it, because the server has no timing hooks and adding them only to measure would put test code in the product. The script runs on Linux only and is not a pass-fail test.

## Results (milliseconds, MiB)

| Modules | Cold start | Body edit | Signature edit | Hover | Peak memory |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 66 | 62 | 63 | 0 | 8 |
| 10 | 72 | 68 | 69 | 0 | 10 |
| 40 | 96 | 87 | 82 | 0 | 20 |

Inference: from 1 to 40 modules the edit time grows by about 25 ms, so a package of a few hundred modules should still be inside 200 ms. That is an extrapolation, not a measurement; rerun the script when a package that large exists.

## Follow-up

None needed for the budget. Rerun `scripts/lsp-latency.py` on CI hardware before treating it as a gate.
