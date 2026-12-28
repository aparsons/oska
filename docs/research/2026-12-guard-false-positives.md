# How often does the weakening guard flag a legitimate change in this repository?

Date of measurement: 2026-12-27. Question from ticket [#1318](https://github.com/aparsons/oska/issues/1318), spec [#1307](https://github.com/aparsons/oska/issues/1307), [ADR 0078](../adr/0078-authority-policy-is-signed-by-a-human-key-and-a-guard-reports-weakening.md).

## Answer

`oskac check --guard` flagged **12 of the 192 commits** it could compare at least in part (6%). Read diff by diff, **none of the 12 removed a check to get to green**:

| Judgement | Commits | Entries |
| --- | --- | --- |
| Legitimate refactor: nothing less checked, nothing newly trusted or exposed | 3 | 5 |
| Deliberate behaviour change, with its tests rewritten | 1 | 3 |
| Over-count: a new `scope` whose tasks hold no capability | 1 | 1 |
| Correct by design: new code added a real trust assertion or secret exposure | 7 | 10 |
| **Total** | **12** | **19** |

So 5 of the 12 flagged commits (9 of 19 entries) were flags on a change with no weakening and no new audit site: 5 of 192 commits, about 3%. The other 7 are what [ADR 0079](../adr/0079-trust-assertions-need-approval-and-std-has-validators-and-approvals-come-from-a-trusted-channel.md) asks for: a person approves a new audit site.

This is a small sample judged by one AI agent reading each diff. No person has checked the judgements. It is not a rate for application code.

## Sample and method

- **Sample:** all 454 non-merge commits reachable from `8ccbbf33` (`main`) that touch a `.osk` file or an `oska.toml`, each compared with its first parent.
- **Targets:** each changed file under `src/`, and each `oska.toml`, of a package counts for the package directory; any other changed file is checked alone. That gave 1209 targets.
- **Script:** [2026-12-guard-false-positives.py](2026-12-guard-false-positives.py), run with the `oskac` built from the branch of this note. No policy key was configured.
- **Second pass:** `oskac check` compares nothing when the tree has diagnostics. So the script also calls the guard library on the same targets, without the type check.

| Targets | `oskac check --guard` | Guard library alone |
| --- | --- | --- |
| Compared, nothing reported | 407 | 540 |
| Compared, flagged | 15 | 15 |
| Only new files, so nothing to compare | 340 | not run |
| Not compared | 447 (today's `oskac` refuses the old tree) | 243 do not parse or have an invalid `oska.toml`, 71 have no base |

The library pass compared 133 more targets and flagged none of them. Where both compared a target they reported the same entries. By commit: the command compared at least one target of 192 commits and every target of 153; the library at least one target of 220; 56 commits only added files.

## The flagged commits

| Commit | Entries | Judgement |
| --- | --- | --- |
| `454cf1c5` | `test_renamed` in `examples/notes_server.osk` | Refactor: same body, clearer name. |
| `a85bbe39` | `new_audit_site` `open_with_mode(Sealed)` in `std.store` `open` | Refactor: `open` now calls `open_with_mode(Sealed)` instead of the other way round. |
| `243fe2b1` | 3 × `new_audit_site` `scope_sched` | Refactor and a **bug in the guard**: `within` was renamed `scope`, and the guard reads any `scope(` as `scope(sched)`, also a method call or a method declaration. |
| `881e0fc9` | 3 × `test_removed` in the P-256 fixture | Behaviour change: an out-of-range scalar now gives `None`. The tests were merged into one that covers the same scalars. |
| `c507fbd2` | `new_audit_site` `scope_in_order` in `list_par_map` | Over-count: the tasks run a plain `fn` and hold no capability. The [CLI reference](../guide/cli-reference.md#weakening-guard) documents this. |
| `fe4b9322`, `23bc8b3a` | `assume_trusted` | Real: a new trust assertion in `std.json` and `std.store`. |
| `48ed898a`, `7951cefb`, `b73117a2` | `expose` | Real: a new secret exposure in `std.jws`, `std.acme` and `std.store`. |
| `cfcb3b36` | 2 × `assume_trusted` in the TLS test server | Real: new trust assertions in test code. |
| `3220a6ed` | 3 × `expose` | Real: Ed25519 signing in `std.ed25519` and two tests of it. |

No commit was flagged for lost assertions, a test newly marked `#[integration]`, a contract or `[approved]`. That says little about those kinds: most of this history is the standard library and test fixtures.

## What the measurement does not cover

- **Missed weakenings.** It counts what was flagged, not what a syntactic check cannot see, such as `t.assert(true)` in place of a real assertion ([limits](../guide/cli-reference.md#weakening-guard)).
- **Toolchain-only source.** `std/rt.osk` and `prelude.osk` do not parse as user code, so 214 of their targets were not compared.
- **Changes larger than one commit.** A pull request compared with its base can hide or add entries that the commits show one by one.

## Follow-up

The `scope` reading in `crates/oska-check/src/guard.rs` should skip `scope` after `.` or `fn`. Until then a method named `scope` is flagged whenever its count of calls in an item grows.

Both were acted on after this measurement: the guard now skips `scope` after `.` or `fn`, and it flags any edit of a function that holds an audit site, since what the site trusts may differ. The numbers above do not count the second rule, so the rate today can be higher.
