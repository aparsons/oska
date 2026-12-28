# Could Oska be written in C or assembly, and what would that change?

- **Date of access:** 2026-12-28.
- **Snapshot:** `main` at `599df8d1`.
- **Method:** repository reading and web sources. No port, prototype or benchmark was run. "Inference:" marks my own conclusions. "Search summary only" marks a source whose page could not be fetched from the research environment.

## Short answer

1. **Yes, it could.** Inference: nothing in Oska's design needs Rust.
2. **A port would not by itself make compiled Oska programs faster** (inference). Oska writes their machine code itself, and their runtime is written in Oska.
3. **It would make the toolchain less safe** (inference), because the compiler's own memory safety would rest on hand review.
4. **I found no change that makes Oska more AI-first or secure and needs C or assembly** (inference). Section 4 lists the changes worth making.

## 1. What would be ported

- A compiled program contains code from `oska-native` and a runtime written in Oska ([ADR 0011](../adr/0011-oska-generates-native-code-itself.md)). TLS, git and crypto are also written in Oska ([ADR 0012](../adr/0012-tls-git-and-crypto-are-written-in-oska.md)). No LLVM, system C compiler or linker is used.
- So a port replaces `oskac`: the parser, checker, interpreter, native backends and command line. That is roughly 90,000 non-blank, non-test lines of Rust under `crates/*/src`, comments included (my rough count, without the `oska-eval` harness), plus the Rust tests.
- The workspace takes no crates from outside the repository ([ADR 0009](../adr/0009-oska-sys-is-the-only-crate-with-unsafe.md)). Inference: a port loses no third-party library, but loses the Rust standard library (collections, strings, threads, files and processes on every host), which would have to be written by hand.
- Inference: in assembly, each host needs its own system layer and each of the two processor families and `wasm32` ([ADR 0047](../adr/0047-wasm32-is-an-output-target-with-a-refused-capability-set.md)) its own output. Assembly for the whole toolchain is not a realistic option. It fits only small, hot or trust-critical pieces.

## 2. Security

- Chromium's security rule names C, C++ and assembly as unsafe implementation languages, and says not to combine an unsafe language with untrusted input and high privilege ([Rule of 2](https://github.com/chromium/chromium/blob/main/docs/security/rule-of-2.md)). Inference: `oskac` reads untrusted input (dependency source and release data) and runs with the developer's privileges.
- The OpenSSF guide says C and C++ have no language-level memory safety, and reports that Microsoft and Chrome each found about 70% of their vulnerabilities to be memory safety issues. Compiler hardening options only reduce the risk ([OpenSSF hardening guide](https://github.com/ossf/wg-best-practices-os-developers/blob/main/docs/Compiler-Hardening-Guides/Compiler-Options-Hardening-Guide-for-C-and-C%2B%2B.md)).
- Google reports about 0.2 memory safety vulnerabilities per million lines of Android Rust, against about 1,000 for its historical C and C++ ([Rust in Android](https://blog.google/security/rust-in-android-move-fast-fix-things/), search summary only; the figures are Google's own and rest on very few Rust cases).
- Today `unsafe` is confined to `oska-sys`, about 6,000 lines with tests. Every other crate forbids it (ADR 0009). In C or assembly the whole toolchain would be in that position.
- Inference: a port also drops checks that the code base leans on: ownership, exhaustive `match` on the syntax and type trees, and the panic lints ([ADR 0059](../adr/0059-rust-panics-in-the-compiler-are-linted-and-each-allowed-site-states-its-reason.md)).
- In a study of 47 people, those with an AI assistant wrote less secure code, in Python, JavaScript and C, and more often believed it was secure ([Perry et al.](https://arxiv.org/abs/2211.03622); the model was `codex-davinci-002`, which is old, and the study did not compare languages). Inference: Oska is written mostly by agents, so checks done by a compiler matter more than checks done by a reader.

### What C or assembly would offer

- **A verified compiler.** CompCert is formally verified: its assembly is guaranteed to behave as the semantics of the C source prescribe ([CompCert](https://github.com/AbsInt/CompCert)). Inference: a program with undefined behaviour gets no useful guarantee, so this does not make the C itself safe. Also, the public release is for non-commercial use only.
- **Proofs about the program.** CakeML is a verified compiler for an ML language that reaches machine code ([CakeML](https://github.com/CakeML/cakeml)). Inference: proofs of this kind for a C or assembly `oskac` would be a research project, not a port. Oska already has a Lean reference for its core ([ADR 0018](../adr/0018-oska-core-in-lean-is-the-reference-for-the-interpreter.md)).
- **A small trust root.** The stage0 project starts a C toolchain from a tiny hex seed ([stage0-posix](https://github.com/oriansj/stage0-posix)), and live-bootstrap carries the chain on to GCC ([live-bootstrap](https://github.com/fosslinux/live-bootstrap)).
- **A second compiler for checking.** Diverse double-compiling detects a subverted compiler by rebuilding it with an independent one and comparing bytes ([Wheeler](https://arxiv.org/abs/1004.5534)). Inference: C has more independent compilers than Rust, which has few besides `rustc`; [mrustc](https://github.com/thepowersgang/mrustc) exists mainly to bootstrap it and trails the current release. This is the strongest argument for C, but it needs a threat model that includes a hostile `rustc`, and Oska's is not there today.

## 3. Performance

| What | Effect of a port (inference) |
| --- | --- |
| Speed of compiled programs | None by itself, if the backend is ported faithfully. Oska gives the same bytes on every host, so a port can be checked byte for byte. |
| Interpreter | A guess: a few percent from better dispatch. |
| Compile time | Unknown. Allocation and copying matter more than the language. |
| Binary size and start-up | Possibly smaller. Not measured. |

- CPython's tail-calling interpreter, written in C, gained a preliminary 3 to 5% on its benchmark suite ([What's New in 3.14](https://github.com/python/cpython/blob/3.14/Doc/whatsnew/3.14.rst)). Rust's matching feature, `explicit_tail_calls`, is still marked incomplete ([rustc feature list](https://github.com/rust-lang/rust/blob/master/compiler/rustc_feature/src/unstable.rs)).
- In a profile of the interpreted site build on `b806636f` (2026-12-22, run in the project and not recorded in the repository), operators took 21% of instructions, evaluation 13%, and dropping and cloning values 14%. Inference: much of this follows from how values are represented, which a port can change but Rust does not force.
- The musl build's slowness came from its C library's allocator and `memcpy`, and the cheapest fix was to allocate and copy less ([musl note](2026-11-musl-oskac-performance.md)). The project later also wrote its own allocator and `memcpy` in Rust, as `unsafe` code in `oska-sys` (ADR 0009 amendments). Inference: low-level speed work is possible without leaving Rust.
- Faster compiled programs come from a better optimizer in `oska-native`. ADR 0011 already states that plain code is slower than LLVM output until that work is done.

## 4. Changes that would make Oska better

The ranking and the effects are inferences. None needs a port.

### For AI-written programs

| Change | Security effect | Performance effect |
| --- | --- | --- |
| Run `std.sql` and `std.proc` ([#661](https://github.com/aparsons/oska/issues/661)). They only check today ([what works today](../guide/what-works-today.md)). | The injection rules start to protect running programs. | Adds runtime features; no cost to other programs. |
| Finish the signed authority policy and guard ([#1307](https://github.com/aparsons/oska/issues/1307)). | An agent can no longer widen its own authority unnoticed. | Check time only. |
| Better agent feedback: flow paths, a syntax card, rejection of vacuous contracts ([#1449](https://github.com/aparsons/oska/issues/1449)). | Fewer contracts that promise nothing. | Check time only. |
| List the places that can panic (overflow, index, division) in `oskac obligations`, as the [Rattle comparison](2026-12-rattle-comparison.md) suggests. | An agent and a reviewer see what is unproved. | Check time only. |
| Run the first evaluation batch ([#217](https://github.com/aparsons/oska/issues/217)). | Shows which of the above helps agents. | None. |

### For trust in the toolchain

1. **Fuzz the checker and the native backend.** The checker is the gate for authority and trust ([threat model](../guide/threat-model.md)). The interpreter is a ready oracle for the backend. The repository has a store fuzzer and no checker or backend fuzzer that I found. No effect on speed.
2. **Write down the trusted base:** what `oskac`, a compiled program, `std.rt` and the host are assumed to do.
3. **Check more of what the backend produces.** The backend already follows secrets through its optimized intermediate code, before it selects instructions, and refuses a secret-dependent branch or address (`E0398`, [runtime](../runtime.md)). A further pass could check the emitted machine code, for example that system calls come only from `std.rt`. It would cost compile time only.
4. **Keep assembly-level control where it pays:** constant-time crypto routines and hot runtime paths, emitted by Oska's own backend. Jasmin is a language for high-assurance, high-speed cryptography ([Jasmin](https://github.com/jasmin-lang/jasmin)); its compiler is reported to be formally verified (search summary only).
5. **If Rust is ever replaced, replace it with Oska.** ADR 0011 names self-hosting as a later goal. Oska keeps the safety that C would give up. The [earlier estimate](2026-11-oska-replacing-rust.md) lists what is missing, and notes that a port loses the Rust interpreter as an independent reference.

## Open questions

- No C or assembly prototype was measured. A fair test would port one hot path, the interpreter's operator dispatch, and compare.
- How often `oskac` itself has had memory faults inside `oska-sys` was not counted.

## Sources

The links above, and in the repository: ADRs 0009, 0011, 0012, 0018 and 0059, `docs/guide/threat-model.md`, `docs/runtime.md` and `Cargo.toml`.
