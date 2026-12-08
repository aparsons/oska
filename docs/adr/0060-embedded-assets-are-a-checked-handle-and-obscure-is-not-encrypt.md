# Embedded assets are read through a checked handle, and `--embed-obscure` is not `--embed-encrypt`

- **Status:** Accepted (2026-11-30). The user settled each decision below in a grilling session on 2026-11-30. The research behind it is [docs/research/2026-11-embedded-protected-assets.md](../research/2026-11-embedded-protected-assets.md).

## Decision

`oskac build --embed <path>[=<name>]` (repeatable) and a new `[[embed]]` table in `oska.toml` both add a named asset to a build. `--embed-compress`, `--embed-encrypt=env:<VAR>|file:<path>` and `--embed-obscure` each apply to every embedded asset in the build, not per-asset; none has a default, and a program built with none of them is unaffected, same as today.

A compiled program never names an embedded asset with a bare string at the read site. `std.embedded.asset("name")` is a checker-specialized prelude function: it accepts only a literal string, which the checker validates against the build's asset names at check time (`E0xxx` if the name was never embedded), and returns a typed handle rather than a `Text`. A non-literal argument is a compile-time error, not a runtime fallback. `std.embedded.read(handle)` takes that handle and returns the asset's bytes, decompressing and decrypting as the build's flags require; a handle it accepts is one the checker has already proven refers to something actually embedded, so `read` never fails with "no such asset" — only with a decode failure if the stored bytes were damaged.

`--embed-encrypt` and `--embed-obscure` are two different flags for two different guarantees, and they compose (a build may set either, both, or neither):

- `--embed-encrypt=env:<VAR>|file:<path>` is authenticated encryption (AES-GCM, the AEAD primitive [ADR 0012](0012-tls-git-and-crypto-are-written-in-oska.md) already specifies) whose key comes from outside the binary, read once through Oska's confined-capability model: `file:<path>` through a `FileRead` restricted to exactly that path, `env:<VAR>` by reading exactly that one named variable. There is no form of `--embed-encrypt` that bakes a key into the binary.
- `--embed-obscure` also runs the asset through AES-GCM, but with a key compiled into the binary (optionally itself run through [ADR 0024](0024-oskac-build-obfuscate-is-an-opt-in-native-backend-pass.md)'s constant-obfuscation pass). It is named, documented, and kept as a separate flag from `--embed-encrypt` specifically so that choosing it is a visible, deliberate act, never a default or a quiet degrade of `--embed-encrypt`. Its documentation uses only "obscures" and "raises the cost of a casual scan," never "encrypts," "protects," or "secures": the central caveat the hardening and embedded-assets research both state holds without exception here too — the key and the decrypted bytes must exist in the running process, so anyone who runs the program on their own hardware with a debugger can recover both, regardless of how the key was hidden.

Compression (`--embed-compress`) reuses the store's block codec (spec #1072, ADR ticket #1100, codec ticket #1106), once it lands, rather than a second or third from-scratch decoder for the same basic need; this spec is blocked by #1106.

[ADR 0014](0014-every-supported-platform-builds-and-runs-natively.md)'s parity gate applies: every flag ships on Linux, macOS and Windows (aarch64 and x86_64) in one change, and the differential suite passes unchanged with each flag, and every combination, on.

## Why

Oska's checker already validates a dependency alias against `oska.toml` at check time ([ADR 0042](0042-the-manifest-names-dependencies-by-alias-and-the-lockfile-hashes-a-canonical-listing.md)); doing the same for an embedded asset's name, through a specialized prelude function rather than new syntax, catches the typo case (a misspelled asset name) at check time with no new grammar for the parser, formatter, or editor tooling to learn. A handle type, rather than a validated `Text`, means `std.embedded.read` only needs to report a decode failure, never "no such asset," because the checker already ruled that out.

Splitting `--embed-obscure` from `--embed-encrypt` keeps the one flag whose name promises real confidentiality (`--embed-encrypt`, key supplied from outside the binary) from ever being confused with the one that does not (`--embed-obscure`, key compiled in). [ADR 0024](0024-oskac-build-obfuscate-is-an-opt-in-native-backend-pass.md) already drew the identical line for string-literal obfuscation; this reuses its framing and its AES-GCM primitive rather than inventing a second cryptographic choice.

Reusing the store's block codec, rather than DEFLATE or Zstandard, avoids a third hand-written compression format doing the same job: the store research already weighed DEFLATE against Zstandard and rejected Zstandard as too large to hand-write safely in Oska, and that finding applies here unchanged.

## Considered options

- **A plain string name, checked only at runtime.** Rejected: it would catch a typo'd asset name only when the program runs, not when it is checked.
- **A new literal syntax form (e.g. `embedded!("name")`) instead of a specialized prelude function.** Rejected: it teaches the parser a new grammar form, and every tool that reads Oska source would need to learn it exists; a checker-specialized ordinary-looking call gives the same compile-time guarantee with no new syntax.
- **One flag (`--embed-encrypt`) covering both a supplied key and a baked-in key.** Rejected: a single flag whose meaning silently varies by argument risks someone shipping the weak, baked-in-key form while believing they used the strong one. A separate flag, named differently, makes the weaker guarantee visible in the flag name itself.
- **DEFLATE or Zstandard for compression.** Rejected: both would be a second or third hand-written compression decoder in the repo for the same need the store's block codec already covers; Zstandard in particular was already rejected for the store as too large to hand-write safely in Oska.
- **A default or implicit key source for `--embed-encrypt`.** Rejected: `--embed-encrypt` with no key source is a build error, so a user cannot end up with a binary they believe is encrypted in the strong sense when it is not.

## Consequences

- `oska-check` gains a new validation: `std.embedded.asset`'s literal argument against the build's `[[embed]]` manifest (from `oska.toml` or repeated `--embed` flags), and a new handle type in the prelude.
- `oska-native` gains a manifest-plus-payload region appended to each writer's existing read-only area (ELF's rodata `PT_LOAD`, Mach-O's `__DATA_CONST`, PE's `.rdata`), and the AES-GCM and block-codec calls the runtime needs to decode it.
- This spec is blocked by #1106 (the store's block codec) for compression; `--embed-compress` cannot ship before it lands.
- Documentation for `--embed-obscure` must use only "obscures" and "raises cost," never "encrypts" or "protects," and a test should confirm that wording does not drift.
