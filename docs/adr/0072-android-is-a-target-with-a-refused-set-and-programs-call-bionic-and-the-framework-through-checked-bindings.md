# Android is a target with a refused set, and programs call Bionic and the framework through checked bindings

## Decision

`oskac build --target android-aarch64` and `--target android-x86_64` write an executable for Android. Two specs build it, planned together: first an executable that runs under `adb shell`, then an installable APK.

- **Amends ADR 0014 and ADR 0047.** An Android target is a **target**, as `wasm32` is. It is not a **supported platform**, no `oskac` is released for it, and it is never in `--target all`. It has a **refused set**: a feature that Android cannot honour yet, such as `--harden`, `--obfuscate`, or text composition (IME) and custom views in the APK, does not build for it and names the feature in a build error. For everything that does build, the parity gate of ADR 0014 holds: the same bytes of output, the same errors, the same exit codes as the interpreter.
- **Two processors.** `android-aarch64` runs on devices. `android-x86_64` runs on the emulator with KVM, which is how CI tests (the emulator needs a hardware hypervisor and cannot run inside another VM).
- **Bionic, not raw system calls.** The executable is a dynamic ELF that names the linker and imports from Bionic's `libc.so`, as a macOS executable imports from libSystem (ADR 0015). Android has its own intrinsics file with one intrinsic per call (ADR 0013). We did not read Android's seccomp filter for app processes, and Bionic is the documented interface, so no program makes a raw system call.
- **No Java in the APK.** The manifest sets `android:hasCode="false"` and names `NativeActivity`. Oska reaches the framework through JNI, so no `classes.dex` and no DEX encoder is needed.
- **Checked bindings.** A program never sees `JNIEnv`. It calls Android bindings that are generated from a pinned description of the Android API, so a wrong name or signature is a build error. The runtime resolves every method it can reach at start, and a device that lacks one fails the load with a named error. The raw JNI calls live only in `oska-sys` (ADR 0009). A Java exception becomes an Oska error, and the runtime owns reference lifetimes. The build output lists each Android API that a program can reach, as ADR 0047 lists WASI imports. Each framework area is a capability.
- **Agents.** `oskac android-api` lists and searches the bindings as JSON with stable error codes. A fake Android host runs binding calls in tests, including failures such as a missing method or a Java exception.
- **Debug signing.** `oskac` makes one ECDSA P-256 debug key per user, in the user's config directory with owner-only permissions, held as a unique `Key` (ADR 0063), and signs with APK schemes v2 and v3. A release key comes only through a signing capability, in a later spec. A debug key is never committed to a repository. The first ticket must confirm that Android accepts P-256; `std.rsa` is the fallback.
- **CI.** A separate `android` job runs on pull requests that touch Android code and on every push to `main`, sharded. It needs a runner with KVM, which the first ticket checks. The workflow change needs a human merge.

## Why

A phone is a place where programs run, not where `oskac` runs, which is the case ADR 0047 settled for `wasm32`. A small first spec and a refused set let Android ship in pieces without waiting for every flag. Bionic keeps one design for the executable and the APK, and avoids a filter we have not read. A native-only APK avoids a DEX encoder or a vendor tool. Checked bindings answer the cost of untyped JNI and new `unsafe`.

## Considered options

- **A full supported platform.** Rejected: ADR 0014 would force every flag and the whole corpus onto Android in one change, while several flags are still being built.
- **Raw system calls with the Linux backend.** Rejected: an APK is a shared object that the linker loads, so the work would be done twice, and the seccomp rules are unread.
- **A Java shim with a checked-in `classes.dex` from `d8`.** Rejected for now: it needs a vendor tool and a binary in the repository.
- **Oska writes DEX.** Rejected for now: a large encoder for a feature that is not yet needed. Revisit when a feature needs Java classes.
- **aarch64 only.** Rejected: CI could not run a fast emulator on the usual runners.
- **A well-known debug key in the repository.** Rejected: anyone could sign an update as the developer.
- **Emulator tests on every pull request, or nightly only.** Rejected: the first slows every PR (spec #711), the second finds breakage a day late.

## Consequences

- The store release (a Play-signed app bundle, API level 36 and 16 KB alignment see the [mobile apps note](../research/2026-12-mobile-apps.md)) is a later spec. The debug lane does not promise it.
- The refused set for Android lives in the checker table beside the one for `wasm32`, and the docs read it.
- The glossary gains **Android binding**, and **Target** and **Refused set** name the Android targets.
