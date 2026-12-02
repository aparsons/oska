# What are gpui and gpui-component, and how could Oska offer an opinionated, AI-first, secure-by-default, GPU-accelerated UI framework and component set?

Date of access: 2026-11-30

Method: 20 public sources read (listed at the end). No code was cloned, downloaded or run. Oska ADRs and other files in this directory were not read. Facts carry a link; "Inference:" marks my own conclusions. Where a source did not say something, that is stated as "not stated".

## 1. gpui

### Identity and maturity
- gpui calls itself "a hybrid immediate and retained mode, GPU accelerated, UI framework for Rust". It is "still pre-1.0" and "there will often be breaking changes between versions" ([gpui README][s1]).
- It is published on crates.io. The latest version is 0.2.2, licensed Apache-2.0, with about 622k downloads. The 0.2.x line dates from October 2025 and the crate was last updated 2026-10-30 ([crates.io API][s8]).
- The crate manifest says `publish = true`, license Apache-2.0, version 0.2.2 ([gpui Cargo.toml][s2]).
- Inference: the 0.x version and the README's breaking-change warning mean Oska could not freeze an ABI or a language-level contract on gpui.

### Licensing
- The Zed repo is licensed "primarily under GPL-3.0-or-later, with Apache-2.0 components where marked" ([Zed README][s13]). The README does not say which crates are which.
- `gpui` (0.2.2) and `gpui_wgpu` (0.1.0) declare Apache-2.0 in their manifests ([gpui Cargo.toml][s2], [gpui_wgpu Cargo.toml][s10]).
- I did not check the licenses of the other `gpui_*` crates (`gpui_macos`, `gpui_linux`, `gpui_windows`, `gpui_platform`, `gpui_web`, `gpui_util` and so on). Open question.
- Inference: Apache-2.0 on the core crates is compatible with embedding in Oska, but a license audit of every transitive `gpui_*` crate is needed before any wrapping.

### Workspace layout and platforms
- The Zed workspace has these gpui crates: `gpui`, `gpui_apple`, `gpui_ios`, `gpui_linux`, `gpui_macos`, `gpui_macros`, `gpui_platform`, `gpui_shared_string`, `gpui_tokio`, `gpui_util`, `gpui_web`, `gpui_wgpu`, `gpui_windows` ([Zed workspace Cargo.toml][s5]).
- The README covers macOS (Metal), Linux and FreeBSD (needs the `wayland` or `x11` feature) and Windows (Win32 windowing, DirectWrite text) ([gpui README][s1]).
- The README states that macOS text needs the `font-kit` feature. Without it a placeholder text system lays out text but draws no glyphs ([gpui README][s1]).

### Rendering model
- Zed's blog describes a small set of specialized shaders, one per primitive: rectangles drawn with a signed-distance function, shadows, text glyphs, SVG icons and images. These are drawn with instanced calls ([Zed blog, "Leveraging Rust and the GPU"][s7]).
- Painting pushes primitives into a platform-neutral `Scene` organized in layers. The fixed draw order is shadows, rectangles, glyphs, icons, images ([Zed blog][s7]). Layout is Flutter-inspired, with constraints going down and sizes going up ([Zed blog][s7]).
- Text: the blog (an older article, which may be out of date) says the OS shapes text (CoreText on macOS) and glyphs are rasterized on the CPU into a GPU atlas ([Zed blog][s7]).
- The current workspace shows a newer path. `gpui_wgpu` depends on `wgpu` (Metal, GLES, Vulkan on Linux, WebGL for wasm) and on `cosmic-text` 0.19.0, `swash`, `etagere` and `unicode-bidi` ([gpui_wgpu Cargo.toml][s10]). The workspace pins wgpu to a git revision ([Zed workspace Cargo.toml][s5]).
- The `gpui` manifest depends on `taffy` for layout, `resvg`/`usvg` for SVG, `icu_segmenter` and `etagere` ([gpui Cargo.toml][s2]).
- Inference: gpui seems to be moving from per-platform native renderers (Metal, and DirectX via the Windows crate) toward a shared wgpu path, with the web as a target. No source I read says this outright, so I treat it as a hypothesis. Which backend is the default on each OS today is an open question.
- Source docs mention Vulkan only in `GpuSpecs` comments ([gpui.rs][s4]). I found no DirectX mention in the files I read.

### Entity, view, element model
- Entities are GPUI-owned state held through a smart pointer like `Rc`. Views are entities that implement `Render`, and GPUI calls render on the window's root view each frame. Elements are the low-level imperative building blocks ([gpui README][s1]).

### State and async
- The README lists an async executor integrated with the platform event loop, plus platform services such as opening URLs ([gpui README][s1]).
- A `gpui_tokio` crate exists in the workspace ([Zed workspace Cargo.toml][s5]).
- Testing uses `#[gpui::test]` and `TestAppContext`, which "simulates platform input" ([gpui README][s1]).

### Actions and key bindings
- Actions are custom types defined with `#[gpui::action]` or `actions!`, attached via `on_action`. Elements declare a `key_context`. A keymap JSON file maps keys to fully qualified action names, with optional serialized arguments ([gpui key_dispatch docs][s6]).
- Inference: actions are already a typed, named command layer. It could be the basis for an agent-drivable command API, but they are keyboard-oriented and not documented as an external automation interface.

## 2. gpui-component

- The README says it "ships 75+ documented components and primitives". These cover forms, navigation, overlays, data display, editing, feedback and layout. It also lists virtualized data tables and lists, a code editor with Tree-sitter highlighting and LSP support, dock layout, Markdown and HTML rendering, charts and WebAssembly support ([gpui-component README][s3]).
- The README gives no full component list, only a pointer to the docs site. Open question.
- Theming: controls come with "semantic themes and multiple sizes". A `gpui-base` layer lets teams build their own design system ([gpui-component README][s3]).
- Accessibility: "AccessKit roles, names, states, relationships, and actions are built into the interaction layer and covered by tests" ([gpui-component README][s3]). This is a self-reported claim and I did not verify it against source.
- License: Apache-2.0 for code and examples, CC BY 4.0 for documentation prose and some illustrations ([gpui-component README][s3]). crates.io shows Apache-2.0 for the published `gpui-component` crate ([crates.io API][s8]).
- Maturity: the README says "Production Ready" and says it was used to build Longbridge Pro. crates.io shows `gpui-component` 0.12.0 published on 2026-11-30 with weekly releases since 2026-11-02, about 897k downloads ([crates.io API][s8]). The versions are 0.x.
- Dependencies: the workspace uses `gpui-pre` 0.3.1 aliased as `gpui`, plus `gpui-pre-platform`, `gpui-pre-web`, `gpui-pre-macros` and a forked `reqwest` (`gpui-pre-reqwest`, with rustls). It has an internal `gpui-wry` webview crate (`crates/webview`) and a `shell` crate ([gpui-component Cargo.toml][s11]).
- The README says `gpui-shell` lets a Rust host load panels and logic as scripts with "every capability granted explicitly" ([gpui-component README][s3]).
- The README says `gpui-kit` pins the matching GPUI release and re-exports GPUI and the component crates ([gpui-component README][s3]).
- Discrepancy: the README names a `gpui-kit = "0.7"` crate, while the workspace manifest lists `crates/kit`, `base`, `component` and others, and crates.io shows `gpui-component` at 0.12.0. I did not reconcile the crate names and versions.
- The workspace manifest I read has no `license` field and sets `publish = false` ([gpui-component Cargo.toml][s11]), so the license of each member crate needs checking. I could not read `crates/ui/Cargo.toml` (fetch failed).

## 3. Accessibility and agent-readability

- gpui re-exports `accesskit`, and the manifest depends on it ([gpui.rs][s4], [gpui Cargo.toml][s2]). The Zed workspace pins `accesskit_macos`, `accesskit_unix` and `accesskit_windows` ([Zed workspace Cargo.toml][s5]).
- The gpui accessibility guide says:
  - An element is reported to assistive technology only if it has a role set with `.role()`.
  - Elements with ids get global ids built from their ancestors. Nodes with the same global id across frames count as the same node.
  - Duplicate global ids "will likely cause bugs", and in release builds some nodes may be silently dropped.
  - Assistive technology can send AccessKit actions to nodes via `on_a11y_action()`, and `on_click()` registers the Click action automatically.
  - Custom elements can expose synthetic child nodes.
  - ([gpui accessibility guide][s9])
- The guide does not state the feature's maturity. It covers only programmatic accessibility and mentions but does not address contrast, reduced motion or text scaling ([gpui accessibility guide][s9]).
- AccessKit is a tree schema pushed by the toolkit to platform adapters (Windows UI Automation, macOS NSAccessibility, Unix AT-SPI, Android, iOS), with a full tree first and incremental updates after. Assistive technology actions are routed back to the toolkit ([AccessKit README][s12]).
- Inference: for an AI agent that drives a desktop UI, a per-node role, name, state and action tree is far better than screenshots and pixel clicking. In gpui it is opt-in per element (role required), so coverage depends on discipline. Nothing I read says gpui exposes that tree to a non-OS-assistive-technology client, such as a local agent socket. Open question.
- Inference: the gpui rule that duplicate ids are only "likely" a bug and may be silently dropped in release is what a typed framework should turn into a compile-time or load-time error.

## 4. Security-relevant facts

- Sandboxing: I found no statement in the gpui sources I read about process or capability sandboxing. The README lists platform services such as opening URLs ([gpui README][s1]). Not stated: whether clipboard or file access is gated.
- Linux portals: Zed pins `ashpd` with `open_uri`, `file_chooser`, `inhibit` and `settings` features ([Zed workspace Cargo.toml][s5]). This means gpui can use XDG desktop portals on Linux, but I did not read how.
- Webview: I found no webview or wry dependency in the Zed workspace manifest ([Zed workspace Cargo.toml][s5]). gpui-component has a separate `gpui-wry` webview crate and example ([gpui-component Cargo.toml][s11]). I did not read its behavior.
- Native HTML and Markdown rendering is advertised by gpui-component ([gpui-component README][s3]). I did not check URL, link or script handling in that renderer. Open question.
- Optional JS runtime: `gpui-shell` loads scripts with explicit capability grants ([gpui-component README][s3]). Dev-profile overrides mention QuickJS crates ([gpui-component Cargo.toml][s11]). The capability design is unexamined.
- `unsafe` use: not measured. A graphics and platform framework that calls Objective-C, Win32 and Wayland and X11 APIs is expected to contain a lot of it, but I did not count. Open question.
- Dependencies: gpui pulls in many third-party crates (see the lists above), plus git-pinned `wgpu` and a forked `font-kit` ([Zed workspace Cargo.toml][s5]). Zed runs `cargo-about` in CI to check licenses ([Zed README][s13]), which is a license check and not a vulnerability audit.
- wgpu is described as "safe", without detail on validation ([wgpu README][a1]).

## 5. Alternatives, briefly

| Project | Facts from primary sources |
|---|---|
| wgpu | Cross-platform "safe, pure-Rust graphics API" based on WebGPU. It runs on Vulkan, Metal, D3D12 and OpenGL, plus WebGL2 and WebGPU on the web. The WebGPU and WGSL specs are still working drafts. It is used in Firefox, Servo and Deno. License not stated in the README ([wgpu README][a1]). |
| Vello | 2D vector renderer with three renderers: Vello CPU (most mature), Vello GPU (intended future primary, wgpu and WebGL2 backends) and an experimental compute renderer. Apache-2.0 or MIT ([Vello README][a2]). |
| Masonry / Xilem | Masonry is a retained widget-tree toolkit for building frameworks. Xilem is a reactive framework on top, described as "An experimental Rust architecture for reactive UI". Built on AccessKit. Apache-2.0 ([Xilem README][a3]). |
| Slint | Declarative `.slint` DSL compiled ahead of time. Renderers: femtovg (OpenGL ES 2.0), Skia, software. Triple license: royalty-free, GPLv3 or commercial. Targets embedded, desktop, mobile and web. Accessibility not covered in the README ([Slint README][a4]). |
| egui | Immediate-mode, MIT or Apache-2.0. Optional AccessKit support, on by default in eframe, but "currently" native only on Windows and macOS. Interfaces still in flux ([egui README][a5]). |
| iced | Elm architecture, "currently experimental software". `iced_wgpu` and a `tiny-skia` software renderer. The README does not mention accessibility or a license ([iced README][a6]). |
| Dioxus Blitz | HTML/CSS engine (Stylo, Taffy, Parley, Vello). Beta. Accessibility is a goal through AccessKit. Apache-2.0 and MIT. Not a full browser: networking and similar features are left to other crates ([Blitz README][a7]). |

Inference: the Rust-native options converge on AccessKit as the accessibility schema and on wgpu or Vello for drawing. This makes AccessKit's node schema a reasonable reference for an Oska semantic tree whichever renderer Oska picks.

## 6. Evaluation for Oska

All of this section is Inference. I did not read Oska's ADRs, so the constraints below are those stated in the task: Oska has its own native code generation and backends, an authority/capability model, and a style of compiled programs with no Rust dependencies at runtime.

### Constraints
- Inference: a compiled Oska program that links a Rust UI stack at runtime would break the "no Rust dependencies at runtime" style, and would drag in gpui's 0.x API churn and its large third-party dependency tree (see sections 1 and 4).
- Inference: gpui and gpui-component both break often (0.x, weekly releases for gpui-component). Anything Oska exposes to users as stable must not be a thin re-export of them.
- Inference: gpui's security posture is "not stated" in the sources I read, so Oska cannot inherit a capability story from it. Oska would have to supply the gates (clipboard, files, network, open-URL) itself.

### Options
1. Wrap gpui from the compiler runtime.
   - Inference: cheapest path to a polished component set on three OSes. The cost is the dependency, churn and license-audit burden above. It also ties the typed tree to gpui's `Render` and element model.
   - Inference: it could still work as a development-time or optional host, with Oska code only describing UI and never linking gpui directly.
2. Build a small `std.ui` in Oska on wgpu-like syscalls.
   - Inference: this fits Oska's native-backend and capability model best. The GPU becomes a capability, and the program has no Rust at runtime.
   - Inference: the cost is high. Text shaping, bidi, IME and accessibility adapters are large, and gpui itself leans on cosmic-text, swash and platform text APIs ([gpui_wgpu Cargo.toml][s10]). A first version might draw with a CPU renderer.
3. A declarative, typed UI description rendered by a fixed host.
   - Inference: the Oska program emits a typed semantic tree plus action handlers. A separate trusted host (which could be built on gpui, Vello/Xilem or AccessKit-over-winit) renders it and enforces capabilities. This keeps the Oska program free of Rust dependencies and swaps renderers without changing user programs. It resembles Slint's compiled DSL ([Slint README][a4]), and the `gpui-shell` idea of a host with explicit capability grants ([gpui-component README][s3]).
   - Inference: this is the best fit for AI-first and secure-by-default. The host is a small trusted base, and the tree is exactly what an agent needs to read.
- Inference: a staged plan is option 3 first, with gpui or Vello/Xilem as the first host, and a native `std.ui` renderer later behind the same tree format.

### What "opinionated, AI-first, secure-by-default" could concretely mean
- Typed semantic tree: the program's UI is data with a closed set of node kinds, each with a required role and name, shaped like the AccessKit schema ([AccessKit README][s12]).
- Stable ids: every element has a stable id, and a duplicate id is a compile-time or load-time error. This contrasts with gpui, where duplicates "will likely cause bugs" and release builds may drop nodes silently ([gpui accessibility guide][s9]).
- Mandatory roles: no element exists without a role. gpui reports an element only if it has a role ([gpui accessibility guide][s9]).
- Agent-drivable action API: the same actions that handle mouse and keys are exposed to agents by id and typed arguments, like gpui actions and `on_a11y_action` ([key_dispatch][s6], [gpui accessibility guide][s9]), over a local capability-gated channel. An agent reads the tree as text and invokes actions, with no pixel clicking.
- Capabilities for clipboard, file chooser, network and open-URL, granted explicitly to the program and mapped to Oska's authority model. The Linux portal approach ([Zed workspace Cargo.toml][s5]) and `gpui-shell`'s "every capability granted explicitly" ([gpui-component README][s3]) are precedents.
- No raw HTML or script: rich text is a typed node tree (spans, links with allow-listed schemes). Blitz and gpui-component render HTML ([Blitz README][a7], [gpui-component README][s3]), which makes them the wrong layer for untrusted content.
- Deterministic snapshot testing: the semantic tree serialized as text is the primary snapshot, with pixel snapshots secondary. gpui already offers `TestAppContext` that simulates platform input ([gpui README][s1]), and Vello CPU is described as suitable for "predictable CPU rendering" ([Vello README][a2]), which would help reproducible pixels.
- Theming: semantic tokens and sizes, as in gpui-component ([gpui-component README][s3]), with contrast checking built in. gpui's guide leaves contrast, reduced motion and text scaling unaddressed ([gpui accessibility guide][s9]).

## Open questions
- Current default renderer per OS in gpui, and whether `gpui_wgpu` is production-ready.
- Licenses of all `gpui_*` and gpui-component member crates.
- How complete gpui's and gpui-component's AccessKit coverage is, and whether the tree can be read by a non-assistive-technology client.
- Clipboard, URL, link and HTML handling in gpui-component, and the `gpui-wry` webview behavior.
- `unsafe` counts and a dependency vulnerability audit.
- Reconciling the gpui-component README crate names (`gpui-kit` 0.7) with the manifest and crates.io (`gpui-component` 0.12.0, `gpui-pre` 0.3.1).
- Source limits: the older Zed blog may not describe the current renderer. The crates.io HTML page and `crates/ui/Cargo.toml` of gpui-component could not be fetched. The Oska side was not checked against its own ADRs, by instruction.

## Sources

[s1]: https://raw.githubusercontent.com/zed-industries/zed/main/crates/gpui/README.md
[s2]: https://raw.githubusercontent.com/zed-industries/zed/main/crates/gpui/Cargo.toml
[s3]: https://raw.githubusercontent.com/longbridge/gpui-component/main/README.md
[s4]: https://raw.githubusercontent.com/zed-industries/zed/main/crates/gpui/src/gpui.rs
[s5]: https://raw.githubusercontent.com/zed-industries/zed/main/Cargo.toml
[s6]: https://raw.githubusercontent.com/zed-industries/zed/main/crates/gpui/docs/key_dispatch.md
[s7]: https://zed.dev/blog/videogame
[s8]: https://crates.io/api/v1/crates/gpui and https://crates.io/api/v1/crates/gpui-component
[s9]: https://raw.githubusercontent.com/zed-industries/zed/main/crates/gpui/src/_accessibility.rs
[s10]: https://raw.githubusercontent.com/zed-industries/zed/main/crates/gpui_wgpu/Cargo.toml
[s11]: https://raw.githubusercontent.com/longbridge/gpui-component/main/Cargo.toml
[s12]: https://raw.githubusercontent.com/AccessKit/accesskit/main/README.md
[s13]: https://raw.githubusercontent.com/zed-industries/zed/main/README.md
[a1]: https://raw.githubusercontent.com/gfx-rs/wgpu/trunk/README.md
[a2]: https://raw.githubusercontent.com/linebender/vello/main/README.md
[a3]: https://raw.githubusercontent.com/linebender/xilem/main/README.md
[a4]: https://raw.githubusercontent.com/slint-ui/slint/master/README.md
[a5]: https://raw.githubusercontent.com/emilk/egui/main/README.md
[a6]: https://raw.githubusercontent.com/iced-rs/iced/master/README.md
[a7]: https://raw.githubusercontent.com/DioxusLabs/blitz/main/README.md
