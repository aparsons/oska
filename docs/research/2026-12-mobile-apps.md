# How could Oska build, test, and deploy mobile apps for iOS and Android, and what would make that AI-first and secure by default?

Accessed 2026-12-09. Each claim has a source number from the list at the end. A line that starts with "Inference:" is my own conclusion, which no source states. "Not checked" marks something I did not read in a primary source.

## 1. Short answer

- Inference: Oska is closer to Android and iOS than it looks. It already writes arm64 Mach-O files that link dynamically against libSystem, it already writes `wasm32` modules, and its capabilities already have the shape of mobile permissions. The distance is in packaging, signing, platform entry points, and a UI layer, not in code generation.
- Both stores impose rules that a toolchain with no vendor tools cannot meet today. The biggest is on iOS: App Store Connect accepts only apps built with Xcode 26 or later [2]. Inference: so Oska cannot own the whole iOS release path.
- Recommendation (inference): two lanes. A **development lane** that uses only Oska's own tools (build, package, sideload, run on a simulator or emulator, test). A **store lane** where Oska produces the code, the permission list and the privacy declarations, and a pinned vendor tool on a macOS runner only wraps, signs and uploads. This is the way ADR 0047 treats Wasmtime: a pinned outside tool, never part of `oskac`.
- Inference: the UI should be the "typed semantic tree behind a trusted host" option from the [gpui note](2026-11-ai-first-gpu-ui-framework.md), because the same tree is what an agent reads and what accessibility needs.

## 2. What Oska already has (from the repository)

- ADR 0011: Oska writes its own object files. `macho.rs` writes arm64 and x86_64 Mach-O, linked against libSystem through dyld and ad-hoc signed. `elf.rs` writes static Linux ELF that makes system calls directly, with no libc. `wasm.rs` writes `wasm32` (ADR 0047).
- ADR 0014 sets the parity gate: a feature is the same on every supported platform or it is an error. ADR 0047 shows how to add a target that has a refused set of capabilities, with `E0437` at build time.
- ADR 0008 and ADR 0025: files and network go through confined capabilities. ADR 0016 rejects unused authority. The authority report lists what a program can reach.
- Data classification (ADR 0029), the unique `Key` type (ADR 0063), `std.http`, a TLS client, `std.json`, Ed25519, and ECDSA for ACME exist or are specified.
- The UI note (option 3) proposes a typed semantic tree rendered by a fixed trusted host, with stable ids and agent-drivable actions.

## 3. Android

### Facts

- A native-only app is possible: declare `NativeActivity` and set `android:hasCode="false"`. The NDK supports 32-bit ARM, AArch64, x86 and x86-64. Framework APIs stay reachable through JNI [3].
- Apps must load only code that is in the APK. Executing a file from the app's home directory is a W^X violation, and `execve()` on such a file is refused for apps that target Android 10 [4].
- Google Play needs apps that target API 36 for new apps and updates by 2026-08-31 (an extension to 2026-11-01 can be requested) [5].
- Apps with native code must align ELF LOAD segments to 16 KB (`0x4000`). From 2027-02-01, updates that do not support 16 KB pages cannot be released. NDK r28 and later do this by default. Shared libraries must be stored uncompressed and zip-aligned, and `GNU_RELRO` must end on a 16 KB boundary [6].
- New apps must be published as an Android App Bundle. Google Play generates and signs the APKs from it [7]. Not checked: the bundle's internal format (I believe it holds a protobuf manifest) and whether `bundletool` is the only way to build one.
- An APK needs a compiled binary manifest and, if there are resources, `resources.arsc`. `aapt2` makes both. Its output has no DEX and is not signed [8]. APK signature scheme v2 (Android 7.0+) hashes the whole file and adds a signing block. v3 (Android 9+) adds more information to that block [9]. Not checked: v3.1, v4, key rotation.
- The Google Play Developer API automates uploads, track assignment and release. Changes go in an "edit" that is committed all at once [10]. Not checked: its authentication.
- The Android emulator needs hardware acceleration: KVM on Linux, Hypervisor.Framework on Apple silicon, WHPX on Windows. It cannot run accelerated inside another VM or a container [11].
- Android Keystore keys can live in a TEE or a secure element (StrongBox, Android 9+). The key never enters the app process. Keys can require biometric or lock-screen authentication. StrongBox supports a short list of algorithms: RSA 2048, AES-128/256, ECDSA and ECDH P-256, HMAC-SHA256 and Triple DES [12].
- The Play Integrity API lets a server check that requests come from an unmodified app installed by Google Play on a genuine device [13]. Not checked: verdict fields.
- Not checked: the seccomp filter that Android applies to apps, and what it allows for raw system calls. My search for it failed.

### What this means for Oska (inference)

- Oska's Linux output is a static ELF that makes raw system calls. An Android app is a shared object that the runtime loads, so the Android backend would be a new output kind (ET_DYN with a dynamic section and exported entry points), and a new intrinsics set that calls Bionic the way ADR 0015 calls libSystem. This follows the macOS pattern, and avoids raw system calls whose filtering I have not read.
- A packager is a small amount of code: a zip writer, a binary-XML encoder for the manifest, and a v2/v3 signer. Oska already has SHA-256 and Ed25519, and ECDSA is on the way. RSA or ECDSA P-256 for the APK signature is new work.
- `NativeActivity` gives a window and input, but a runtime permission prompt and most framework services need JNI calls to Java objects (inference, not read). So the first version needs a JNI call layer in `std.rt`, or a tiny fixed Java shim that `oskac` generates and checks. A fixed shim keeps `android:hasCode="false"` out of reach, so that trade-off is a decision for ADR time.
- CI can build and sign on Linux. Running an emulator in CI needs a runner with KVM, so the cloud sandbox used by these threads cannot do it (inference from [11]).

## 4. iOS

### Facts

- iOS requires all executable code to be signed with an Apple-issued certificate. At launch, dyld checks every dynamic library a process links: it must be a system library or have the same Team ID as the main executable [14]. Not checked: JIT and writable-executable memory rules (the page I read says nothing about them).
- Since 2026-04-28, apps uploaded to App Store Connect must be built with Xcode 26 or later, using an SDK for iOS 26 or later. Since 2026-09-09, iOS apps must target iOS 13 or later. Approved reasons for "required reason" APIs have been needed since 2024-05-01 [2].
- Upload tools: Xcode, `altool`, Transporter, and the App Store Connect API endpoint `post-v1-builduploads`. API calls use JWTs made from an API key [15]. Not checked: the JWT algorithm (I believe ES256).
- A privacy manifest, `PrivacyInfo.xcprivacy`, is a property list with `NSPrivacyTracking`, `NSPrivacyTrackingDomains`, `NSPrivacyCollectedDataTypes` and `NSPrivacyAccessedAPITypes` [16].
- Review guideline 2.5.2: apps must be self-contained and may not download or execute code that adds or changes features. Guideline 4.7 allows HTML5 and JavaScript mini apps, but they may not expose native platform APIs without Apple's permission, and may not share data or permissions without consent each time. Guideline 4.2 rejects a repackaged website. Guideline 5.1.2 requires disclosing sharing of personal data, including with third-party AI [17].
- `rcodesign` signs Mach-O files and `.app` bundles, and notarizes them, from Linux [18]. Not checked: iOS provisioning profiles and entitlements.
- Second-hand, not read in the original: a Swift Forums post quotes the Apple Developer Program License Agreement, section 2.1 (install Apple software on Apple-branded products) and section 2.6 (limits on Apple SDKs on non-Apple computers), and calls building iOS apps on Linux risky for App Store apps [19]. I could not read the agreement itself or Apple's forum thread. This needs a lawyer or Apple, not more reading.
- Secure Enclave keys: not checked (the page needs JavaScript).
- App Attest: not checked (same reason).

### What this means for Oska (inference)

- A debug iOS build could come from `macho.rs`: a new platform value in the build-version load command, the same dyld and libSystem approach, plus UIKit through the Objective-C runtime (`objc_msgSend` and friends are plain C calls). Oska would write the `.app` directory, `Info.plist` and privacy manifest itself, and sign with `rcodesign` or its own code. This lane is for simulators and a developer's own device.
- The Xcode 26 rule [2] means an Oska-built binary cannot be uploaded as is. The store lane has to hand the compiled code to a vendor build: Oska emits an object or static library plus a generated project, and `xcodebuild` on a pinned macOS runner links, signs and uploads. Oska stays the source of truth for permissions and privacy declarations.
- Guideline 2.5.2 [17] fits Oska's model: an ahead-of-time binary in the bundle is allowed. It does not fit an app that downloads Oska source and interprets it. Code mode (`oskac run` on the device) would need the educational exception or must be left out of store builds.
- WebView apps that run a WASM module (spec #974, #1004) are the cheapest cross-platform path. Guidelines 4.2 and 4.7 limit it: a thin web wrapper is rejected, and in-app web content may not reach native APIs without permission [17]. Not checked: WKWebView and Android WebView WASM support and their sandbox rules.

## 5. Testing

- Facts: the Android emulator needs KVM or an equivalent on the host [11]. Not checked: iOS Simulator and `simctl`, Firebase Test Lab, Appium, Maestro, XCTest, UI Automator.
- Inference: Oska's strongest test idea is the same as in the UI note: serialize the semantic tree as text and snapshot it, drive the app by ids and typed actions, and use pixels only second. This needs no emulator for most tests, because the host can run the semantic tree and the program on a development machine through the interpreter or a native build.
- Inference: a three-level pyramid. (1) Pure program tests on the host, as today. (2) Semantic-tree tests with a fake platform host that grants and denies each capability, including "permission denied" and "app moved to background". (3) A small set of real device or emulator runs for each release, driven through one `Device` capability (an agent can start, install, read the tree, and read logs). The fake host is where agents spend most of their time.
- Inference: the differential suite (ADR 0011) extends naturally: the same program on the interpreter, native Linux, and the mobile target must print the same bytes. Anything that differs is a bug or a documented refusal, as for `wasm32`.

## 6. App model options

| Option | What Oska builds | Fit | Main risk |
| --- | --- | --- | --- |
| A. Oska core as a library with thin generated native shells | Static or shared library output, C-ABI entry points, generated shell projects | Best for store rules and for platform APIs | Needs an export ABI and two shells to keep in sync |
| B. Typed semantic tree rendered by a trusted host (UI note option 3) on top of A | `std.ui` tree and one host per platform | Best for AI and accessibility | Large; the host is the trusted base |
| C. Own renderer on the GPU | `std.ui` with its own drawing | Pixel-exact across platforms | Text, bidi, IME, accessibility are large |
| D. WASM in a fixed WebView shell | Spec #974 plus #1004 | Cheapest, and safest on code review for a CSS-only UI | Review guideline 4.2, no native look, WebView bridge is an attack surface |

Inference: do A first (it is needed by all the others), then B with the trusted host written natively per platform. C stays a later option behind the same tree. D is worth a prototype because Oska already has the two pieces, and it gives a way to test the tree on a phone sooner.

## 7. Features Oska needs, in the order I would build them

1. **Library outputs and a C ABI.** Static and shared library output, exported functions with a checked C signature, and a rule that exported functions take capabilities as explicit handles. Not checked: what the repository already has for exports.
2. **Mobile targets with a refused set.** `aarch64-linux-android` (and x86_64 for emulators), `aarch64-apple-ios`, `aarch64-apple-ios-simulator`. Capabilities that a platform cannot honour are `E0437`-style errors, as in ADR 0047. Raw `Spawn` of arbitrary executables is refused on both (iOS has no `fork`/`exec` for apps: not checked; Android forbids `execve` from the home directory [4]).
3. **Platform intrinsics.** Bionic calls on Android, libSystem plus the Objective-C runtime on iOS, each one intrinsic per call as in ADR 0015 and ADR 0020, so the checker sees every effect.
4. **Device capabilities.** One capability per sensitive resource: `Camera`, `Microphone`, `Location`, `Contacts`, `Photos`, `Notifications`, `Biometric`, `Clipboard`. Holding one is the only way to use it, and a user's denial is a value in the type, not a crash.
5. **Manifest from the authority report.** The Android manifest permissions and the iOS usage strings and privacy manifest [16] are generated from the capabilities the program can reach. A permission that no code reaches is a build error (ADR 0016), and a missing usage text is a build error. No hand-edited manifest.
6. **Privacy declarations from data classification.** The privacy manifest's collected data types and the store forms come from ADR 0029 labels and from the sinks (network, `std.llm`) that carry them. Not checked: Google Play's data safety form format.
7. **Hardware-backed keys.** A `Key` (ADR 0063) that is created and used inside Keystore, StrongBox or the Secure Enclave, and never leaves it. Inference: only the algorithms those chips support can be hardware-backed. StrongBox lists P-256 and AES [12], so ML-KEM and ML-DSA (ADR 0065) cannot be. The type must say which keys are hardware-backed, and a program must be unable to export a hardware key.
8. **Lifecycle model.** Suspend, resume, low memory and termination as events in the semantic tree host. The step limit and memory limit (ADR 0021) apply per foreground session.
9. **Packager and signer.** Android: zip, binary manifest, 16 KB alignment check [6], APK v2/v3 signing [9], AAB for the store [7]. iOS: `.app` layout, `Info.plist`, entitlements, signing. Keys come from a signing capability, never a path in an environment variable.
10. **Store clients.** `std.appstore` (App Store Connect API with JWT [15]) and `std.play` (Publishing API, edits [10]), both using `std.http`, the TLS client and the secrets handling that exist. Each gets a narrow `HostConnect` for its one host.
11. **Test drivers.** The `Device` capability and a fake host (section 5), and an MCP toolset for agents (`std.mcp` exists).
12. **Attestation.** A server-side verifier for App Attest and Play Integrity [13] in `std.web`, so an Oska backend can check its own mobile client.
13. **Release provenance and SBOM** for mobile artifacts, reusing the spec #295 pipeline.

## 8. AI-first

- An agent should be able to go from source to a running app, read the app's state, drive it, and ship it without opening a GUI or a vendor IDE. That needs: one command per step (`oskac build --target ...`, `oskac package`, `oskac test --device`, `oskac publish`), JSON output with stable error codes, the semantic tree as text, and a dry run for every store action.
- Store and device actions are the dangerous part. Inference: each one is a separate capability (`Device`, `PlayPublish`, `AppStorePublish`, `Signing`) that an agent is not given by default, so an agent can build and test on a fake host with no authority to upload. A publish step takes a human approval, in the way the `Approval` types in the prelude already work.
- Review guideline 5.1.2 asks for disclosure when personal data goes to third-party AI [17]. Inference: `std.llm` calls from a mobile app carry the data classification check by default, and the generated privacy declaration names the model host.

## 9. Secure by default

Using the OWASP MASVS groups (storage, crypto, auth, network, platform, code, resilience, privacy) [20] as the checklist (not checked: the controls inside each group), what Oska can make true by construction (inference):

- **Storage:** the only file capability is a directory capability for the app's own container. Secrets are `Key` values in hardware, not files.
- **Network:** `HostConnect` per host, TLS with the default policy of ADR 0061, no cleartext without an audited trust assertion.
- **Platform:** no WebView with script access to native calls; a typed tree has no raw HTML (UI note).
- **Code:** 16 KB alignment, stack canary and CFI landing pads on (ADR 0023), W^X-clean output [4].
- **Resilience:** `--obfuscate` and embedded asset protection (ADR 0024, ADR 0060) are opt in and honest: they slow reverse engineering and do not stop it.
- **Privacy:** declarations come from the program, not a form.

## 10. Staged plan (a proposal)

1. ADR: the two-lane release model, the app model (A then B), and the license question for building iOS apps off Apple hardware.
2. Library output and C ABI (feature 1), tested on Linux.
3. Android debug lane: shared-object output, Bionic intrinsics, own APK writer and signer, runs on an emulator on a KVM runner.
4. iOS debug lane: iOS and simulator Mach-O, `.app` writer, runs on the simulator on a macOS runner.
5. Capabilities and the generated manifest (features 4 to 6), with the fake host.
6. `std.ui` semantic tree and the first host (feature B).
7. Store lane and store clients, with a pinned vendor tool for iOS.
8. Hardware keys, attestation, lifecycle.

## 11. Open questions

- Is a vendor build for the iOS store lane acceptable, or must Oska own the iOS release path whatever the Xcode 26 rule says? Section 4 says it cannot today.
- May Oska use Apple's SDKs on a Linux builder at all? The license reading is second-hand [19].
- First target: Android (open toolchain, KVM runner, no hardware needed) or iOS (needs a macOS runner and an Apple Developer account)?
- Does Oska accept a small generated Java shim on Android, or must it stay `hasCode="false"` and call JNI itself?
- Not read: iOS Simulator and `simctl`, Firebase Test Lab and other device farms, Secure Enclave and App Attest pages, Play's data safety form, the seccomp filter on Android apps, WebView WASM support, how the existing Oska backend exports functions.

## Sources

1. Repository: `docs/adr/0011`, `0014`, `0015`, `0047`, and the [gpui UI note](2026-11-ai-first-gpu-ui-framework.md). Read 2026-12-09.
2. Apple, Upcoming requirements. https://developer.apple.com/news/upcoming-requirements/
3. Android NDK concepts. https://developer.android.com/ndk/guides/concepts
4. Android 10 behavior changes (W^X). https://developer.android.com/about/versions/10/behavior-changes-10
5. Google Play target API level requirements. https://support.google.com/googleplay/android-developer/answer/11926878
6. Support 16 KB page sizes. https://developer.android.com/guide/practices/page-sizes
7. Android App Bundle. https://developer.android.com/guide/app-bundle
8. aapt2. https://developer.android.com/studio/command-line/aapt2
9. APK signing. https://source.android.com/docs/security/features/apksigning
10. Google Play Developer API. https://developers.google.com/android-publisher
11. Emulator hardware acceleration. https://developer.android.com/studio/run/emulator-acceleration
12. Android Keystore. https://developer.android.com/privacy-and-security/keystore
13. Play Integrity. https://developer.android.com/google/play/integrity
14. Apple Platform Security, app code signing. https://support.apple.com/guide/security/app-code-signing-process-sec7c917bf14/web
15. Apple, Upload builds. https://developer.apple.com/help/app-store-connect/reference/upload-tools
16. Apple, Privacy manifest files. https://developer.apple.com/documentation/bundleresources/privacy-manifest-files
17. App Review Guidelines. https://developer.apple.com/app-store/review/guidelines/
18. apple-codesign (rcodesign). https://gregoryszorc.com/docs/apple-codesign/main/
19. Swift Forums, xtool thread (second-hand license quotes). https://forums.swift.org/t/xtool-cross-platform-xcode-replacement-build-ios-apps-on-linux-and-more/79803/2
20. OWASP MASVS. https://mas.owasp.org/MASVS/

Prompt-injection attempts in fetched pages: none seen.
