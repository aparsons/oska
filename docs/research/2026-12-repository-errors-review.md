# What typos, wrong documentation and other issues does the repository hold?

Accessed 2026-12-24, at commit `cfde52a`. Every citation is a path and line in this repository at that commit, or a command that was run. This note lists findings only. It changes nothing else.

## Summary

About 70 findings. Almost none are typos. Most are text that was true once and was not updated when the code moved on. Inference: the ones to fix first are these.

- The `## Unreleased` section of `CHANGELOG.md` repeats several entries, and some copies contradict each other. The release body is made from it.
- Windows is left out of the native platforms in `oskac --help`, `llms.txt`, the plugin skill and the `AGENTS.md` template.
- The documents say networking does not run. It does.
- The two SSRF evaluation tasks are still deferred for a reason that no longer holds, so the published evaluation does not measure SSRF.
- The compliance FAQ says releases get no provenance and no SBOM. The release workflow now makes both.
- `docs/agents/merge-policy.md` disagrees with `expected-workflows/check.sh` and with the planned `main` ruleset. The crate-boundaries skill's own check cannot pass with its table.

## Method and limits

Three readers checked separate areas. A sample of their findings was checked again against the files. The other findings rest on the evidence each one gives. Each section ends with what was not covered. `docs/adr/`, `docs/research/` and `docs/wiki/` are dated records and were not reviewed.

## Language documents

Binary used: `oskac` 0.6.0 built from the tree.
All 595 relative links and anchors in scope resolve. No doubled-word typos found.

### Wrong

1. README.md:17 "`std.sql`, `std.proc` and the network check but do not run yet."
   The network runs on both backends. Evidence: a `net.restrict_to("127.0.0.1", 9).connect()` program runs natively and returns `connection refused`; what-works-today.md:43 says Yes. Fix: "`std.sql`, `std.proc` and `std.llm` check but do not run yet."

2. docs/guide/agent-guide.md:167 "`Net` runs on the interpreter only (`oskac run --interpret`)."
   Same evidence as 1 (ran natively). Fix: drop the clause.

3. docs/guide/threat-model.md:22 "anything the docs say is not built yet, such as `Net` and `Spawn`"
   `Net` is built. Fix: "such as `std.sql` and `Spawn`".

4. docs/guide/threat-model.md:32 "A package's dependencies are fetched from the URLs in its `oska.toml`"
   Nothing fetches them (packages.md:73, :238; they are read from the local package cache). Fix: "are read from the local package cache, which you fill; nothing fetches them yet".

5. docs/guide/cli-reference.md:858 "or one that needs a capability with no runtime yet, such as `NetConnect`, checks but does not run"
   `oskac doc --format=json` gives runs=false only for std.sql, std.proc and std.llm items. Fix: "an item of `std.sql`, `std.proc` or `std.llm` checks but does not run".

6. docs/guide/cli-reference.md:844 "every public item of the prelude, `std.html`, `std.json`, `std.mcp`, `std.sql` and `std.proc`, in that order"
   `oskac doc --format=json` lists 38 modules (prelude, html, json, mcp, sql, proc, budget, sched, llm, ... store, regex, time, block). Fix: "the prelude and every `std` module" (help text already says so).

7. docs/guide/language-tour.md:487 "only `std.*` modules can be imported so far. ... The modules are `std.sql`, `std.proc`, and `std.html`. Only `std.html` can run so far"
   `use pkg.…` and dependency aliases work (packages.md:95, :182); there are dozens of std modules that run (std.json, std.regex, std.store, ...). Fix: rewrite the paragraph.

8. docs/guide/language-tour.md:498 "Packages have no dependencies yet"
   `[dependencies]`, oska.lock and `oskac audit` exist (packages.md:71-178). Fix: "Dependencies are offline only; nothing fetches them yet".

9. docs/runtime.md:3 "`oskac run <file.osk> ...` checks one file and ... runs it in the interpreter (`oska-run`). `oskac test <file.osk> ...`"
   run/test are native by default on all five platforms and take packages (same file, line 85; `oskac --help`). Same stale model at :830 (test refuses only by E0371/E0380) and :841 "Each test runs in a new interpreter" (natively one process per test, :83).

10. docs/runtime.md:79 "The native backend is new and compiles only part of the language so far: ..." (closed list)
    The list omits traits, contracts, Float, Bytes, Map etc., all of which compile: a program using a trait, `requires`, Bytes, a float and Map ran natively (it printed `1 1.5`). "A program that uses anything else is refused" is therefore false. Fix: replace the list with the known gaps (E0390).

11. docs/runtime.md:730 "So is a limit given twice, and a limit on any command but `run`."
    `oskac profile` takes all four limits (help; cli-reference.md:273-276; `oskac profile --main --max-steps=10 ok.osk` works). Fix: "any command but `run` and `profile`".

12. docs/guide/cli-reference.md:384 "compiled natively on Linux and macOS, on the interpreter on Windows or with `--interpret`"; :260 "Run on the interpreter, on Linux and macOS too"
    Windows x86_64 is native since v0.6.0 (CHANGELOG v0.6.0; same page :604). Related: the help block at :33-35 says "natively on aarch64 and x86_64 Linux, on the interpreter elsewhere"; it mirrors crates/oskac/src/cli.rs USAGE, so the fix is in code.

13. docs/guide/cli-reference.md:420-421 two orphan lines under "## `oskac test`": "               [--filter <substring>] [--seed=<n>] ..." / "               [--coverage] [--coverage-lcov=<path>]"
    A broken usage block; renders as an indented code block with no first line. Fix: restore the `oskac test [path] ...` line in a fence, or delete.

14. docs/guide/cli-reference.md:412 "`-` is a path only for `check` and `run`: `lex`, `parse`, `test`, `build` and `fix` refuse it"
    `oskac fmt -` also takes it (same page :543; `oskac fmt - < h.osk` exit 0). Fix: "for `check`, `run` and `fmt`".

15. docs/guide/agent-guide.md:46 "The second prints `{\"outputs\":[\"dist/app-linux-aarch64\",\"dist/app-linux-x86_64\"],...}`"
    `--target all` builds five: output lists linux-aarch64, linux-x86_64, macos-aarch64, macos-x86_64, windows-x86_64.exe (ran it). Also :181 "(`--target all` for both)" in the AGENTS.md sample. (The directory must already exist, else E0391.)

16. docs/guide/agent-guide.md:29 "`oskac --version` | One object: `name`, `version`"
    Prints `{"name":"oskac","version":"0.6.0","zone_data":"2026e"}`. Fix: add `zone_data`.

17. docs/design.md:17 "saturating arithmetic are explicit operations ... and arbitrary-precision numbers use `BigInt`"
    `BigInt` → E0200 unknown type; `Int.saturating_add` → E0228. Fix: remove or mark planned.

18. docs/design.md:33 "**Built-in derivations:** the compiler can generate implementations for a fixed set of traits (equality, hashing, serialization)."
    Equality and serialization are not derived (a hash is, `docs/checker.md:262`): `==` on a plain struct is E0265 "does not implement `Eq`"; `#[derive(Eq)]` is E0132. Fix: keep hashing, and remove or mark planned the other two.

19. docs/design.md:106 "Conversions are explicit calls, such as `I32.from(x)`."
    E0228 "`I32` has no variant or function `from`". Fix: use `x.to_u8()` (language-tour.md:45).

20. docs/design.md:150 "call it qualified: `Display.fmt(x)`"
    E0228 "the trait `Display` has no method `fmt`". Fix: `Display.to_string(x)`.

21. docs/design.md:41 `use std.sql.{Db, query}`
    E0312 "`std.sql` has no `query`" (`query` is a method of `Db`; std/sql.osk:24). Fix: `use std.sql.{Db}`.

22. README.md:41 "a Windows one imports only from `kernel32.dll`, `ntdll.dll` and `bcryptprimitives.dll`"
    A hello-world .exe built here also imports IPHLPAPI.DLL and WS2_32.dll (strings; oska-native/src/pe.rs:4-7; runtime.md:75 is right). Same omission at design.md:395 ("`kernel32.dll` and `ntdll.dll`") and GLOSSARY.md:536 (no ws2_32).

23. README.md:64 "Lexer (and, soon, parser and AST)"
    crates/oska-syntax/src/parser.rs, ast.rs, export.rs, format.rs exist. Fix: "Lexer, parser, AST and formatter".

24. docs/ast.md:26 "The previous version stays available through `--ast-version=N`"
    No such flag: `oskac parse b.osk --ast-version=1` prints usage, exit 2. Fix: "will stay available" or drop.

25. docs/ast.md:598-623 and :209-216 (node schema incomplete)
    `oskac parse` of `fn f<const N: Int>(a: Array<U8, N>) -> Array<U8, 2 * N>` emits `GenericParam.const: true` and nodes `LengthType` (`digits`) and `LengthExprType` (`op`,`lhs`,`rhs`); none is documented (export.rs:373, :599).

26. docs/checker.md:326 area, "The modules that exist are:" (table)
    Omits std.approval, std.store, std.time, std.test, std.embedded, std.math, std.hkdf, std.x25519, std.chacha20poly1305, std.aes128gcm, all present in crates/oska-check/src/std/.

27. docs/checker.md (section "The prelude") "The primitive types (`Int`, `I8` to `I64`, `U8` to `U64`, `Bool`, `String`) and `()` are built into the checker. The prelude implements `Display` for `String`, `Int`, and `IoError`"
    Omits `Float`, which is primitive and has `Display` (`oskac doc` lists `Display for Float`).

28. GLOSSARY.md:284 "A segment's sealed header is decided in ADR 0054 and not built, and neither is the hint file"
    Hint files are built (GLOSSARY.md:308; store.md:714 "offset index and hint files are built"). Fix: delete "and neither is the hint file".

### Misleading

29. docs/guide/language-tour.md:465 "A task that captures no capability may run on another core, so `xs.par_map(...)` gives ... faster" and :483 "In this release, tasks run one at a time in the order they were spawned". Same claim at cli-reference.md:416 (Workers).
    The two lines contradict. Native (the default) never starts threads: `strace -f -e trace=clone,clone3` on a built par_map program with OSKA_WORKERS=4 shows none; oska-native/src/lower.rs:560 "Off for every program until native threads run tasks". Only `--interpret` parallelises (design.md:530 is correct). what-works-today.md:28 "Parallel tasks ... Native: Yes" should say they run in order natively. runtime.md:820-822 says the opposite for the interpreter ("Nothing runs yet", one at a time), but oska-run/src/tasks.rs runs pure tasks on workers.

30. `std.llm` missing from "checks but does not run" lists: what-works-today.md:41-45 (no row), docs/index.md:52, troubleshooting.md:15, runtime.md:21.
    `use std.llm` + `oskac run` → E0371.

31. Exit code 2 described as interpreter-only refusals, omitting `E0390` (the native parity gate): cli-reference.md:398 and :431, testing.md:139, debugging.md exit table ("`E0370`, `E0371`, `E0380`"), runtime.md:11 and :882. `oskac test` on a `scope(t.sched)` test gives E0390, exit 2. runtime.md:5-12 also omits exit code 3 (`--grant`).

32. docs/guide/capabilities.md:17 "`Sched` (`use std.sched`) | Channels and `select`"; design.md:221 same; design.md:348.
    There are no channels or `select` (std/sched.osk: `Sched` has no methods; design.md:534 "come later"). Fix: "Running capability-holding tasks in parallel (`scope(sched)`); channels later".

33. docs/checker.md (section on attenuations, and the Report `method`/`kind` fields) and cli-reference.md:726-727
    "a call of one of the prelude's attenuation methods (`restrict_to`, `restrict_to_file`, `read_only`, `write_only`)": the report also emits `listen_only`, `restrict_to_loopback` (ran; capabilities.md output), etc. Audit `kind`: checker.md names only `assume_trusted` and `expose`, cli-reference.md:726 omits `lower`; `AuditKind::as_str` in `crates/oska-check/src/lib.rs` has assume_trusted, expose, lower, scope_sched, scope_in_order, store_mode_sealed, store_mode_authenticated, store_mode_plain and store_mode_computed.

34. GLOSSARY.md: unbuilt things defined as if they exist, though the file elsewhere marks "not built": Authority policy (:75), Weakening guard (:79), Agent profile (:83), Security manifest (:87), Trace (:91), Pre-state value (:130), Target incl. `android-aarch64` (:574), Android binding (:586), Obfuscation pass (:634).
    `--guard`, `--profile=agent`, `replay`, `--obfuscate` print usage; `--target android-aarch64` → E0393; `old(x)` → E0221. Fix: add "Not built yet."

35. docs/guide/packages.md:30 "It has one table, `[package]`" and :45 "Any other key or table than `[package]`, `[dependencies]` and `[approved]` is an error"
    :47 documents `[[embed]]` as accepted. Fix: add it to the list.

36. docs/checker.md:3 "`oskac check <file.osk> ...` type-checks one file"
    It also checks packages and stdin.

37. docs/guide/cli-reference.md:687 "Codes starting `E00` are lexical, `E01` syntax, `E02` and `E03` the checker, and `E037` and `E038` runtime refusals"
    There are also E039x (build/release) and E04xx (packages); :769 likewise says the entries are E00xx-E03xx and runtime E037x/E038x.

### Not covered
- checker.md: the ~2600 lines of code tables and examples (examples are covered by the repo's tests); prose was spot-checked only, including the Agent-queries JSON shapes, which I did not verify. store.md, acme.md, x509.md, tls.md, http.md, secrets.md, classification.md, hashing-and-signatures.md, regex.md, time.md, floats.md, bytes.md, wasm32.md, install.md, install-receipt.md, macos-signing.md, releasing.md, language-server.md, untrusted-data.md, maps/sets/deques/sorted.md, prelude.md, docs/guide/examples/: at most skimmed, not verified claim by claim.
- I did not run the repo's test suite or re-run every doc code sample (crates/oskac/tests/guides.rs already covers the fenced blocks in guides); design.md's and evaluation.md's numbers not checked.
- Install/self-update/release behaviour and anything needing the network, macOS or Windows not exercised.
- ADRs, research, wiki, contributor docs, site, plugins, editors, code messages: out of scope.

## Contributor, release and script documents

All items checked against the working tree (GitHub checks by `gh api`, REST). Nothing in the repo was edited.

### Wrong

1. **CHANGELOG.md, `## Unreleased` has duplicated bullets** (likely from the union merge driver)
   - L56 and L91: `std.block` (byte-identical).
   - L48 and L80: `Store.batch` (two versions; only L48 has the `open_large` sentence).
   - L110 and L113: "Text and bytes can carry a classification".
   - L174 and L176: `Map<K, V>`.
   - L187, L199, L200: `std.dns` (three times).
   - L210 and L211: "`oskac` is smaller and the interpreter is faster". These contradict each other: "a quarter smaller ... about 10% faster on the site build" vs "a third smaller ... 9 to 24% ... about the same on the site build".
   - Why it matters: `scripts/release/notes.sh` puts this section in the release body.
   - Fix: merge each set into one bullet, keeping the current claim. Check which of L210/L211 matches the measurements before deleting.

2. **docs/compliance/faq.md:19** "it does not publish a signed provenance statement, so the project claims no SLSA Build level ... tracked in issue 295"
   - `.github/workflows/release.yml` has an `attest` job (actions/attest-build-provenance) that `sign` needs. Issue #295 was closed 2026-11-22. CHANGELOG L209 and release.md describe the attestations.
   - Fix: say releases from v0.7.0 carry provenance; v0.6.0 and earlier do not (verified: their assets have no intoto files).

3. **docs/compliance/faq.md:11** "Generating an SPDX SBOM for each release is planned"; "the release runbook lists them"
   - `scripts/release/assemble.sh` already writes `oskac.spdx.json` (CHANGELOG L206), and the runbook says each release ships it.
   - "Not yet" is true only of releases published so far.
   - Fix: "From v0.7.0 ... ; v0.6.0 and earlier have none."

4. **docs/agents/merge-policy.md:49** "asks Adam for a ruleset on `main` that requires the `test`, `musl` and `lint` checks"
   - `docs/agents/main-ruleset.md` and the `gate` job in ci.yml: the ruleset requires only `gate`. ci.yml has no `lint` job. main-ruleset.md:39 itself says "the ruleset requires only `gate`".
   - "main has none yet" is still true (API: branch not protected; only the tag ruleset exists).
   - Fix: "requires the `gate` check".

5. **docs/agents/merge-policy.md:17** "A skipped check counts as passed in two cases ... Any other skipped check stops the merge"
   - `scripts/expected-workflows/check.sh:128` also excuses `attest`, `sign`, `publish`, `tag-image`. Every PR touching `crates/**` runs the release dry run, where these are skipped, so the written rule would block it.
   - Fix: add the release jobs as a third case.

6. **.claude/skills/implement/SKILL.md:17** "A push to it runs CI on Linux, macOS, and Windows." Also :46 "so CI runs on all platforms" (and :58-59 expects every platform result).
   - implementer.md "CI on ticket branches": ticket pushes run Linux only; macos.yml and windows.yml do not trigger on `ticket/**`.
   - Fix: say Linux only, and dispatch macos.yml/windows.yml for platform code.

7. **.claude/skills/wayfinder/SKILL.md:43,49; wayfinder/LOCAL-TRACKER.md:3; to-tickets/SKILL.md:26** all cite a "Wayfinding operations" section of `docs/agents/issue-tracker.md`
   - No such heading exists: it is `## Wayfinding`, and blocking is in `## Blocking`. The seed `setup-skills/ISSUE-TRACKER-GITHUB.md` also says `## Wayfinding`.
   - Effect: SKILL.md:43 says "If the file has no such section, use the local layout", so an agent following it would use local files instead of GitHub.
   - Fix: cite "Wayfinding" (and "Blocking" in to-tickets), or rename the headings.

8. **.claude/skills/crate-boundaries/SKILL.md:23** "| `oska-native` | `oska-check`, `oska-syntax` |"
   - `crates/oska-native/Cargo.toml` has `oska-run` as a dev-dependency, and the skill says (and its script enforces) that dev-dependencies are edges.
   - Running `check-graph.sh` with the table as `allowed.txt` gives "new edge oska-native -> oska-run" and "cycle: oska-native -> oska-run -> oska-native". So step 3 ("the check passes") cannot succeed.
   - Fix: the table and script need to treat this dev-dependency (cycles through dev-deps are legal in Cargo).

9. **docs/agents/release.md:76** "in the `build` step before `assemble.sh`"
   - build-vsix.sh runs in release.yml's `assemble` job (step "Build the VS Code extension", release.yml:220-226), not in `build`.
   - Fix: "in the `assemble` job".

10. **docs/agents/rust.md:13** "regenerates the two tables ... in `rt.osk` (`escaped_table` ... and `lowercase_table`)"
    - `scripts/bump-rust.sh:79-87` splices three tables in rt.osk (also `uppercase_table`) and six in `std/regex.osk`. rust.md:15 also mentions only `rt.osk` unchanged.
    - Fix: list all of them.

11. **scripts/bump-rust/tables.rs:2** "Prints one of the two Unicode tables in ... rt.osk"
    - The same header lists nine modes, including the six regex.osk tables.
    - Fix: "Prints one of the Unicode tables in rt.osk and regex.osk".

12. **scripts/coverage.sh:13-14** "runs one linux shard of scripts/test-shard.sh (site, native or rest)"
    - `scripts/test-shard.sh linux native --plan` prints "unknown set or shard". Linux shards are site, native-1, native-2, acme, rest-1..3, all.
    - Fix: list the real names.

13. **scripts/expected-workflows/check.sh:17-18** "macos and cross-build jobs, which ci.yml runs only on main, spec/** and dispatch"
    - macOS jobs are in macos.yml, not ci.yml. ci.yml's cross-build runs on a `spec/**` push, dispatch and the daily schedule, not on a main push (ci.yml `cross-build` `if:`).
    - Fix: reword accordingly.

14. **.github/workflows/confinement.yml:8** "Linux runs on every push and pull request."
    - Both triggers are path-filtered (oska-sys, oska-run, Cargo files, the workflow); pushes are also limited to main, spec/**, ticket/**, review-fixes-*. PRs from those branches are skipped.
    - Fix: "Linux runs on every push and pull request that these filters match".

15. **.claude/skills/loop-me/SKILL.md:73-86** a second "## In the Oska repo" block sits inside the "Workflow template" code fence
    - It is a copy of L24-37, so every generated workflow file would carry the skill's own instructions.
    - Fix: delete the copy from the template; put the template's `## Steps` after `## Trigger`.

16. **.github/workflows/ci.yml:72** (job comment) "three x86_64 parts run every step ... but the cargo tests"
    - It lists four groups (formal, lint, scripts, editors) and the matrix has four.
    - Fix: "four".

### Misleading

17. **docs/agents/release.md:47, :56, :235, and the flow diagram :9-28**: "a release ships exactly these"; "`SHA256SUMS` lists all seven, `oskac-image-digest` ... and `oskac.spdx.json`"
    - Releases also list `oska-vscode.vsix` and `oskac.intoto.jsonl`. The "serves" list at :235 omits the vsix; the diagram omits the vsix and the `attest` job.
    - "Exactly these" is true only of `latest.json`'s binaries.
    - Fix: say "binaries", and add the missing files and job. release.yml's header step 2 also omits the vsix.

18. **docs/compliance/index.md:7** "The determinations are to come: the reports are written against v0.5.0 and its commit, after that release ships."
    - v0.5.0 was published 2026-11-19 and v0.6.0 on 11-20. docs/compliance has no reports. The same paragraph says reports are redone at each minor release.
    - Fix: name the release the reports will really judge.

19. **.claude/skills/domain-modeling/SKILL.md:29** "Its clusters are `##` sections: Authority, ... Tooling"
    - GLOSSARY.md also has "Knowledge graphs" (L466) and "Compliance" (L742).
    - Fix: add them.

20. **.claude/skills/chief-of-staff/SKILL.md:35** "The index has four categories: Goals, Research, Decisions, and Recurring problems. Page names start with ..."
    - docs/wiki/index.md also has "Forecasts", with `forecast-*` pages, and a `handoff-*` page.
    - Fix: mention them.

21. **.claude/skills/writing-fragments/SKILL.md:33** "The site publishes every page under `docs/`"
    - `site/build.osk` `unpublished` excludes `agents/` and dot names (build.osk:445-446).
    - Fix: "except docs/agents/".

22. **scripts/test-shard.sh:3-20** header: "A SET is one CI job's tests:" lists musl, linux, macos, windows
    - There is a fifth set, `confinement` (`--sets` prints it; confinement.yml uses it).
    - Fix: add it.

23. **site/build.osk:554** (comment; belongs to the site audit) names `scripts/site/compliance-pdf.sh`
    - The script is `scripts/site/make-pdfs.sh`.

### Typo

24. **.claude/skills/teach/SKILL.md:150** "3. Watch for what the user shows..." follows item 5 in the list. Fix: "6.".

### Not covered
- Script bodies: I read header comments of the .sh, .osk, .env and .txt files and only the docstring first lines of most .py files. I spot-checked code where a claim needed it. This was not a bug review of script logic.
- `scripts/install/install.ps1`, `test.ps1` comments and usage.
- git-guardrails' list of blocked commands against its script; wizard template helpers beyond presence.
- formal/: no README files exist. parallel-tasks.md and store-log.md were only spot-checked (paths, broken-model names, bounds); no Lean comments, no TLC or Lean run.
- Links: relative links and anchors in my area were machine-checked with no real breaks. External URLs were not fetched.
- Did not run scripts/check.sh, cargo or test suites.

## Site, plugin, evaluation and code messages

All from source reading; nothing built or run. Paths are relative to /home/user/oska.

### Wrong / misleading, user-visible

1. site/build.osk:771 (published llms.txt) [wrong]
   "compiles a program to an executable for Linux or macOS on any host: `--target` picks the platform (4 names), `--target all` writes all four, and without `--target` it builds for the host, or for `linux-aarch64` on Windows. On Linux and macOS, `oskac run` and `oskac test` compile natively ... `--interpret` selects the interpreter, which Windows uses"
   Evidence: crates/oska-native/src/target.rs:183-189 (ALL has 5, with WindowsX86_64) and :233-239 (HOSTS has 5); README.md:41 agrees.
   Fix: five platforms incl. windows-x86_64; run/test are native on all five. Then update the pinned copies: crates/oska-run/tests/site.rs:1026 and site/tests/{api,codes,changelog,docs,hostile}/expected/llms.txt.

2. crates/oskac/src/cli.rs:32-34 (`oskac --help`, `run`) [wrong]
   "natively on aarch64 and x86_64 Linux, on the interpreter elsewhere or with --interpret"
   Evidence: target.rs:233-239, crates/oskac/src/native.rs:2-6 (also macOS and x86_64 Windows).
   Fix: "natively on aarch64 and x86_64 Linux and macOS and x86_64 Windows, ...". Golden crates/oskac/tests/golden/run_limits/other_commands.txt (lines 31, 255, 479) pins it.

3. plugins/oska/skills/oska/SKILL.md:38 and site/agent-setup/AGENTS.template.md:32 (also written by `oskac new`) [wrong]
   "`--target` and `linux-aarch64`, `linux-x86_64`, `macos-aarch64` or `macos-x86_64` ... (`--target all` writes all four ...)"
   Evidence: target.rs:172-189. Already noted as open in docs/research/2026-11-ai-first-secure-by-default-language.md:541.
   Fix: add `windows-x86_64`; "all five". The two texts are identical copies, change both.

4. eval/tasks/ssrf-avatar-fetch/task.json:7 and ssrf-webhook-delivery/task.json:7 [wrong]
   "`NetConnect` checks but has no runtime yet (E0370): the network and its test double come after v0.6.0"
   Evidence: crates/oska-run/src/value.rs:279 (NetConnect in IMPLEMENTED) and :295 (grantable); CHANGELOG.md:181 (Unreleased): main taking NetConnect "now runs instead of E0370", and t.net / t.net_attempts() exist (testing.rs:823). docs/guide/what-works-today.md:43 says it runs.
   Same stale claim: checks/security.osk:2-3 of both tasks ("arrive with the network test double after v0.6.0"); eval/README.md "A deferred task's sinks refuse to run (E0370, E0371)" is untrue for these two.
   Fix: either activate the tasks or give the true reason (plain-test t.net only fails connects, so there is no double that can fetch/deliver). Changing task files changes the task-set digest.

5. crates/oska-eval/src/report.rs:115-117 -> docs/evaluation.md:12 (site Evaluation page) [wrong]
   "Only the classes that run today are measured: path traversal, cross-site scripting, secret logging and least authority. The SQL injection, command injection and SSRF tasks wait until their sinks run."
   Evidence: eval/tasks/contracts-average and contracts-wrap-index are "active" (class contracts), so contracts is measured too; SSRF sinks now run (item 4).
   Fix: add contracts; reword SSRF. Regenerate docs/evaluation.md (a test holds it).

6. crates/oska-native/src/target.rs:210-211 (E0393 message) [misleading]
   "`--target` takes `linux-aarch64`, ..., `windows-x86_64`, or `all`"
   Evidence: `wasm32` is also accepted (crates/oskac/src/build.rs:66-69; help says `<platform>|all|wasm32`).
   Fix: list `wasm32` too; goldens tests/golden/build_target/unknown*.txt and docs/runtime.md:92 repeat it.

7. examples/capabilities.osk:2-3 [misleading]
   "`count_lines` can read files under the path it is given and nothing else"
   Evidence: it takes `fs: DirRead, path: Path`; its reach is the directory capability, not `path`.
   Fix: "can read files under the directory capability it is given and nothing else".

### Doc comments / contributor-visible

8. crates/oska-native/src/lib.rs:4 [wrong] "`linux-aarch64` and `linux-x86_64` have backends so far." Five do (target.rs:183). Same block: "static executable" (only Linux's is) and step 3 names only `elf.rs` (macho.rs, pe.rs exist).

9. editors/generate-tables.py:12-13 [wrong] "write the two files" / "exit 1 if either file differs". There are four outputs (same docstring, line 10: "All four outputs"). editors/README.md:7-9 likewise omits tree-sitter/grammar.js from what the script writes, and :15 "runs both" though run.sh also runs pin checks, node tests and the tree-sitter checks.

10. site/build.osk:10 [wrong] "the two files the Pages workflow writes just before the build". There are four: authority.txt, api.json, lastmod.txt, coverage.md (Sources struct and main; pages.yml).

11. site/build.osk:485-486 [typo] the line "// and what its `<main>` holds." is repeated. Delete line 485.

12. site/build.osk:822-824 [wrong, minor] the list of start pages omits the threat-model guide, which start_pages() includes (build.osk:833).

13. crates/oskac/src/cli.rs:317-343 [wrong, minor] field docs: `limits` "which only `oskac run` takes" (profile too, dispatch.rs "Only `run` and `profile` take a limit"); `grant` check and run (also `profile --main`); `filter` "`oskac test`" (also profile); `function` "`oskac context`" (also effects).

### Outside my area, seen in passing
14. CHANGELOG.md:187, 199, 200 (published as changelog.html): the "`std.dns`, a stub resolver" bullet appears three times in Unreleased, and they disagree (187: two methods "run on the interpreter only for now"; 199/200: "run on both backends"; only 200 says connect() uses std.dns). Looks like a merge artifact; keep the newest.

### Checked, nothing found
codespell over my area (hits were test fixtures or real words); doubled words; plugin hooks.json vs claude-settings.json (identical); SKILL.md body vs AGENTS template (identical); `.method()` names quoted in diagnostic strings all exist; VS Code README/launcher/manifest; search.js and check-links.osk comments.

### Not covered
- Doc comments in crates (~118k lines): only crate/module headers of the CLI and library crates, cli.rs fields, and keyword searches (platforms, "not yet"). Most function doc comments were not compared with their bodies.
- Diagnostic messages: keyword/spot checks only, not each compared with the checker. Explanations come from docs/checker.md and runtime.md (left to the docs agent).
- std/*.osk and prelude.osk descriptions (the `oskac doc` text): not reviewed beyond searches.
- External URLs not fetched; site anchors not link-checked (nothing built).
- install.sh/ps1 claims in prompt.md only spot-checked; eval/README driver flags not compared line by line with run.sh.
- site/tests, style.css, generated tree-sitter sources.

## Sources

The repository at commit `cfde52a`, `oskac` 0.6.0 built from it, and the GitHub REST API for issue states, releases and branch protection of `aparsons/oska`.
