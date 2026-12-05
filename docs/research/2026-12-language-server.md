# What must be known to build the Oska language server (`oskac lsp`, spec #275) well?

Date of access: 2026-12-05. Repo paths are relative to `/home/user/oska`. Web pages and repo text were read as data. I did not build, run cargo, or commit. Spec #275 itself was not readable (the `gh` call returned a GraphQL block), so "Effect on spec #275" lines say what to add, not what is already there. Claims marked "Inference:" are mine.

Short answer: the checker cannot answer position queries today. Its per-span types and name resolutions are dropped unless the program has zero diagnostics, and a syntax error stops all other diagnostics. The first slice (diagnostics, document symbols, a last-good index for definition and hover) is feasible with the existing parser and JSON reader. Anything that works on broken code needs an error-recovering parser and a kept symbol index first.

## 1. Position queries: type at offset, definition at offset

What is kept:

- Every node has a byte span. `Span { start, end }` is byte offsets (`crates/oska-syntax/src/lib.rs:28-31`). `Ident` and `Expr` carry one (`crates/oska-syntax/src/ast.rs:13-16`, `ast.rs:19-22`).
- The checker records each expression's and binding's type by span. `Body::typed` is a `Vec<(Span, Ty)>` (`crates/oska-check/src/body.rs:391-396`). `record_types` copies the solved ones into `Typing.types: HashMap<Span, Ty>` and drops unsolved ones (`body.rs:541-548`; `crates/oska-check/src/program/lower.rs:108-120`).
- The checker records what each name or call resolved to, keyed by the span of the use: `Resolutions = HashMap<Span, Resolution>` (`program/lower.rs:103`). The variants are `Local(usize)` (a slot index), `Method`, `Call`, `FnValue`, `Const(String)`, `Field(usize)`, `Construct`, and others (`program/lower.rs:41-100`). A callee is a qualified function name (`crates/oska-check/src/program.rs:974-976`).
- A function's declaration span is kept: `Function.span` is the span of its name (`program.rs:204-209`). Signatures are keyed by name span (`program/lower.rs:119`).
- `Program::line_col` turns a byte offset into a 1-based line and a column counted in Unicode scalar values (`program.rs:160-169`). `Location` does the same for diagnostics (`crates/oska-syntax/src/lib.rs:498-505`).
- Authority is kept per function as `FunctionAuthority { name, public, authority, via, pure, toolset, package }` (`crates/oska-check/src/lib.rs:535-559`), plus audit sites and attenuations with spans (`lib.rs:298-308`; `CheckReport` at `lib.rs:278-293`). `Ty` and `Type` implement `Display` (`crates/oska-check/src/ty.rs:479`, `program.rs:802`).

What is missing:

- The typing and resolution tables are not public and are discarded on error. `check_source` builds `Program` (and so lowers `resolutions` and `typing`) only when `diagnostics.is_empty()` (`lib.rs:1036-1038`). `body` is a private module (`lib.rs:58`), and `CheckReport` carries no `Typing` or `Resolutions` (`lib.rs:278-293`). So after a type error there is no type-at-offset at all.
- There is no query API. Types are found by exact span key, not by "innermost span containing offset", so a lookup needs a sorted interval index that does not exist.
- `Resolution::Local(usize)` is a slot index with no definition span (`program/lower.rs:43-44`). Type and trait declarations have spans inside `Decls` (`crates/oska-check/src/collect.rs:163-185`), and `Decls` is private (`collect.rs:40`). Nothing maps a use to the span of its definition for locals, types, fields or variants.
- No reference index exists (uses of a definition). It would have to be built by inverting a definition map.
- `FunctionAuthority` has no span, only a name (`lib.rs:535-559`). Authority at a position needs a join by name to `Program.functions[name].span`, which exists only for clean programs.
- Spans are offsets into the joined text of a package, then rewritten to per-file spans by `locate` (`crates/oska-check/src/package.rs:187-198`, `package.rs:262-274`). Any new table needs the same rewrite.

Inference: type at offset and definition at offset need a new public `Index` produced beside `CheckReport`. It should hold sorted `(Span, Ty)`, `(use Span, def file+Span)` and per-function authority with spans. It must be built even when diagnostics exist, and it must be rewritten per file as `locate` does. The data is already computed inside `check_source`; the work is keeping it and adding definition spans.

Effect on spec #275: add a requirement that the checker exposes a position index (types, definitions, references, authority with spans) that survives errors, and say which of hover, definition and references ship before it exists.

## 2. Partial and broken code

- The lexer stops at the first error. `lex` returns `Result<Vec<Token>, LexError>` where `LexError` is one `Diagnostic` (`crates/oska-syntax/src/lib.rs:668`, `lib.rs:916`), and the loop exits with `?` (`lib.rs:953-955`). There is no error token.
- The parser stops at the first error. `parse_module` returns `Result<Module, Diagnostic>` (`crates/oska-syntax/src/parser.rs:91`, `parser.rs:133-144`). `Parser::new_at` lexes the whole file with `?` (`parser.rs:292-293`). `items()` returns on the first item error (`parser.rs:549-563`). I found no recovery or synchronisation code in `parser.rs`. There is no partial AST.
- A single file with a syntax error therefore yields exactly one diagnostic and nothing else: `check_module_with` returns `CheckReport { diagnostics: vec![err], .. }` (`crates/oska-check/src/lib.rs:940-943`).
- For a package, each module is parsed on its own and every parse error is collected. If there is any, the checker returns only the parse errors plus layout diagnostics and does not link or check (`crates/oska-check/src/package.rs:466-507`). So one broken file silences type diagnostics in all files.
- After parsing succeeds, the checker keeps going. It runs every pass and "the report is produced even when there are errors" (`lib.rs:7-9`, `lib.rs:985-1010`). Body errors are pushed and checking continues (`body.rs:520-524`). Diagnostics are sorted by span start (`lib.rs:1053`).
- Fragments can be parsed alone: `parse_expr`, `parse_stmts`, `parse_type` (`parser.rs:147-161`). These are the only partial-input entry points.
- Comments are kept separately by `lex_with_comments` (`lib.rs:936`), which is useful for hover and symbol ranges.

Inference: a language server on this parser shows one syntax error at a time and nothing from the checker while the user types an unfinished line. Keep the last good parse and index as a stale fallback for definition and hover, and mark them stale. Real recovery (error tokens, item-level resynchronisation at a line start, an AST with error nodes) is a separate parser project. Recovery at item boundaries looks cheap because newlines end statements (`lib.rs:900-915`), but that is untested.

Effect on spec #275: state that v1 reports one syntax error per file and no checker diagnostics while any file has a syntax error, and list parser recovery as a prerequisite for "works while typing".

## 3. Latency: whole package versus per file

- Checking is whole-program. A package's modules are joined into one text and checked as one module so "every rule holds across the whole package" (`crates/oska-check/src/package.rs:1-10`, `package.rs:187-198`, `package.rs:449-453`). A single file with no manifest and no dependencies goes through `check_module_with` directly (`package.rs:154-162`). After checking, `check_package` runs `hoist::add_fixes`, which checks the program again to make some fixes (`package.rs:121-125`, `package.rs:127-128`).
- Inference is per function body: "Nothing is shared between bodies, so inference never crosses a function boundary" (`crates/oska-check/src/infer.rs:1-6`). That is the natural unit for incremental re-checking, but the passes before it (`collect`, `resolve`, `decl_rules`, `coherence`, `traits`) are whole-module (`lib.rs:996-1006`). No module caches intermediate results.
- The existing build cache stores the printed output of a whole check and is keyed by every module's path and text, the manifest, flags, and the SHA-256 of the running `oskac` (`crates/oskac/src/cache.rs:1-45`, `cache.rs:570-592`). A change to any module is a miss, and the entry is text, not a report with spans. It is reusable for a cold start (open an unchanged package) and for its integrity design (atomic rename, checksum, LRU, `OSKA_CACHE_DIR`; `cache.rs:30-45`). It is not reusable for per-edit work.
- Dependencies are read from the package cache on every check (`crates/oskac/src/dependencies.rs:63-89`), and a dependency's modules join the one program (`crates/oska-check/src/dependencies.rs:1-20`).
- Unsaved buffers: `ModuleSource` holds `path` and `source` strings (`package.rs:35-50`), so an editor buffer can replace a file's text without touching the checker.

What to measure before choosing a design (nothing here is measured yet): (1) wall time of `check_package` on the largest repo packages, with and without dependencies and with and without `hoist::add_fixes`; (2) time split by pass (parse, collect, resolve, bodies, authority, hoist); (3) time of a one-line edit in a function body against a signature edit; (4) cold-start time to first diagnostics; (5) peak memory with 5 and 50 open files; (6) time to build the position index. If a whole-package check is under the editor-feel budget the spec sets, skip incremental checking and debounce instead.

Inference: the cheapest design is "on change, debounce, re-run `check_package` with open buffers substituted, cancel a run that a newer edit makes stale". Incremental per-body checking needs the front passes to expose a per-module signature table first.

Effect on spec #275: add a measured latency budget and the list of measurements above, and choose whole-package re-check with debounce and cancellation unless the numbers fail it.

## 4. Agents: Claude Code and language servers

- A plugin declares servers in `.lsp.json` at the plugin root, or inline under `lspServers` in `plugin.json`, or as a path or array of either. `.lsp.json` maps server name to config with no wrapper object (https://code.claude.com/docs/en/plugins/components.md, "LSP servers"; https://code.claude.com/docs/en/plugins/manifest-reference.md, `lspServers`).
- Required fields: `command` (a binary name; no spaces unless it starts with `/`; arguments go in `args`) and `extensionToLanguage` (at least one entry, keys start with `.`). Optional: `args`, `transport` (`stdio` default; `socket` is accepted but every server runs over stdio), `env`, `initializationOptions`, `settings` (sent by `workspace/didChangeConfiguration`), `workspaceFolder`, `startupTimeout`, `shutdownTimeout` (default 60000), `requestTimeout` (default 60000), `restartOnCrash` (default true), `maxRestarts`, `diagnostics` (default true; "push diagnostics into context after edits"). The config object is strict: an unknown key fails validation (manifest-reference, `lspServers`).
- The plugin does not install the binary. Claude Code starts `command` by name from the user's `PATH`; if absent the server fails to start (components.md). One server per extension; the first registered wins on a conflict (components.md).
- Stdout is protocol only. Logs go to stderr. Claude Code accepts message headers up to 64 KiB and bodies up to 32 MiB, and disconnects a server that exceeds either or writes non-protocol output to stdout, counting it as a crash (components.md).
- Diagnostics: the server starts "the first time Claude edits a file with one of the plugin's extensions"; after each edit Claude gets the server's errors and warnings, shown as `Found N new diagnostic issues in M files` (https://code.claude.com/docs/en/plugins/code-intelligence.md).
- The `LSP` tool is read-only and "inactive until you install a code intelligence plugin" (https://code.claude.com/docs/en/tools-reference.md, "LSP tool behavior"). The page lists these capabilities in prose: jump to definition, find all references, get type information at a position, list symbols in a file, search a symbol by name across the workspace, find implementations of an interface, trace call hierarchies. It returns an error result for a file whose server cannot start.
- Cloud sessions do not start plugin language servers (code-intelligence.md; tools-reference.md).
- The repo has a plugin already: `plugins/oska/.claude-plugin/plugin.json` (name `oska`, version 0.6.0) with a skill and `hooks/hooks.json`; it has no `.lsp.json` (`plugins/oska/`). `GLOSSARY.md:467-469` defines the term and says the server is the same for every editor.

Open: the docs I read name the capabilities but not the tool's operation identifiers or its request schema, and do not say whether Claude Code pulls (`textDocument/diagnostic`) or reads pushed (`publishDiagnostics`) diagnostics. Read the Claude Code docs page for the `LSP` tool input or test with `claude --debug` before fixing the request set.

Inference: Claude Code can use `.lsp.json` with `{"oska": {"command": "oskac", "args": ["lsp"], "extensionToLanguage": {".osk": "oska"}}}`. That relies on `oskac` being on `PATH`, no output to stdout but protocol, and a first reply well inside `startupTimeout`. "Find implementations" and "call hierarchy" imply `textDocument/implementation` and `callHierarchy/*`; unsupported requests should return `MethodNotFound` rather than crash (a crash triggers restart).

Effect on spec #275: add the `.lsp.json` above to the plugin, require stderr-only logging and 32 MiB/64 KiB limits as conformance tests, and record the implementation and call-hierarchy operations as out of scope or in scope on purpose.

## 5. Security model

- The server is a read-only reader. ADR 0008 makes every file read go through a confined `Dir`: a path is walked under the root's handle, `..` and absolute paths are refused, no component that is a symlink is followed, and a hard-linked regular file is refused (`docs/adr/0008-file-access-goes-through-confined-capabilities.md`, "Every operation is confined the same way"). `DirRead` offers `read_to_string`, `read_bytes`, `list_dir`, `exists`, `metadata` and no writes (same ADR).
- The Rust side is `oska_sys::Dir`, the only crate with `unsafe` (ADR 0009, `docs/adr/0009-oska-sys-is-the-only-crate-with-unsafe.md`). The package reader and the build cache already use it and never follow symlinks or Windows reparse points (`crates/oskac/src/package_cache.rs:1-10`; `crates/oskac/src/cache.rs:30-45`). `oskac check` loads a package by walking `src/` and refusing symlinks (`crates/oskac/src/package.rs:73-170`).
- Nothing in the checker runs package code. "No package code runs while fetching or building. There are no build scripts, install hooks or code generators" (ADR 0010, `docs/adr/0010-packages-are-git-urls-resolved-by-minimal-version-selection.md`). So opening an untrusted workspace only parses and checks text.
- Dependencies come from the package cache and "never from the network" (ADR 0041, `docs/adr/0041-a-dependency-approval-covers-its-subgraph-and-packages-come-from-a-cache.md`). The cache is `<cache>/v1/<url>/<version>/{commit,files/}` (`crates/oska-check/src/package_cache.rs:1-16`). Its directory is `--package-cache`, else `OSKA_PACKAGE_CACHE`, else `packages` under `OSKA_HOME`, else `.oska/packages` under the user's home (`package_cache.rs:36-45`; `crates/oskac/src/dependencies.rs:91-103`). Reading "never writes the cache, and nothing touches the network"; a missing package is `E0417` and a refused file is `E0418` (`crates/oskac/src/package_cache.rs:1-10`, `package_cache.rs:21-32`; `crates/oska-check/src/package_cache.rs:12-16`). A name with `..`, an empty or `.` segment, NUL, backslash or colon is refused before the cache is touched (`package_cache.rs:7-11`).
- A dependency's files are reported as `<url>@<version>/<path>` (`crates/oska-check/src/dependencies.rs:12-15`), so go-to-definition into a dependency yields a path in the cache, not in the workspace.
- A read-only server must not run the fetch step, write `oska.lock`, or refresh the cache. `check_package` takes no write path, but `oskac check` code around the lock exists (`crates/oskac/src/lock.rs`); the server must call the read-only `dependencies::read` only (`oskac/src/dependencies.rs:63`). I did not audit `lock.rs`.
- Editors' workspace trust (https://code.visualstudio.com/docs/editing/workspaces/workspace-trust): in Restricted Mode, extensions that have not opted in are "disabled or limited"; the page's `supported` attribute takes `true`, `false` or `limited`; Restricted Mode disables tasks, debugging, the terminal, and workspace settings that point to executables. The page does not mention language servers by name. So a VS Code extension that starts `oskac lsp` should declare how it behaves untrusted, and should read the server path only from user (not workspace) settings, since a workspace setting that names a binary is the case that page restricts.

Inference: `oskac lsp` can honestly say "read-only, no network, no package code run, files read beneath a `Dir`", which makes `supported: true` or `limited` defensible. Opening buffers for files outside the workspace root (an `file:` URI the client sends) must be refused or served from the buffer only, because `Dir` refuses absolute paths.

Effect on spec #275: add a security section: reads through `Dir` only, no writes, no network, no fetch, no lockfile write, URIs outside the workspace and the package cache refused, and the editor extension reads the server path from user settings only.

## 6. Protocol scope (LSP)

Version status: the specification site lists 3.18 as current ("This document describes the current 3.18.x version"), 3.19 as upcoming, and 3.17 as previous (https://microsoft.github.io/language-server-protocol/specifications/lsp/3.18/specification/ and `.../3.17/specification/`, read 2026-12-05). `positionEncoding` was added in 3.17. Inference: target 3.17 and ignore 3.18-only features; every client I name speaks 3.17.

- Base framing: header lines end in `\r\n`, headers are ASCII, `Content-Length` (bytes) is required, `Content-Type` defaults to `application/vscode-jsonrpc; charset=utf-8`, and UTF-8 is the only supported encoding (3.17 spec, "Base Protocol: Header Part, Content Part").
- Lifecycle: `initialize` is the first request and may be sent once; before it a server answers requests with error `-32002` and drops notifications except `exit` (3.17 spec, "Initialize Request"). `shutdown` asks the server to shut down but not exit; requests after it fail with `InvalidRequest`; the result is `null`. `exit` ends the process with code 0 if `shutdown` came first, else 1 (3.17 spec, Shutdown Request and Exit Notification, as summarised from the fetched page; I did not see the page's own wording of the exit-code line).
- Position encoding: the client lists `general.positionEncodings` in order of preference; the server picks one and returns it as `capabilities.positionEncoding`; values are `utf-8`, `utf-16`, `utf-32`; the default is `utf-16`, and "the only mandatory encoding is UTF-16" (3.17 spec, Position, ServerCapabilities). End-of-line sequences are `\n`, `\r\n` and `\r` (3.18 spec, Position).
- Sync: `textDocumentSync` defaults to `None`; `Full = 1` sends the whole text on every change, `Incremental = 2` sends the whole text on open and then edits (3.17 spec, TextDocumentSyncKind).
- Minimum request set:
  - Diagnostics: `textDocument/didOpen`, `didChange`, `didClose` in, and `textDocument/publishDiagnostics` out. A server must push an empty array to clear old ones; new pushes replace old ones with no merging; `version` is optional (since 3.15) (3.17 `language/publishDiagnostics.md`). Pull diagnostics (`textDocument/diagnostic`, `diagnosticProvider`) is a 3.17 option (3.17 spec, ServerCapabilities).
  - Definition: `textDocument/definition` returns `Location | Location[] | LocationLink[] | null`; `LocationLink[]` only if the client sets `linkSupport` (3.17 `language/definition.md`).
  - References, hover: `textDocument/references`, `textDocument/hover` (listed in the 3.17 spec table of contents; I did not read their definitions).
  - `textDocument/documentSymbol` returns `DocumentSymbol[] | SymbolInformation[] | null`; servers should return the hierarchical `DocumentSymbol[]`; `selectionRange` must lie inside `range` (3.17 `language/documentSymbol.md`).
  - `workspace/symbol`: server capability `workspaceSymbolProvider` (3.17 spec, ServerCapabilities); result shape not read.
- URIs follow RFC 3986, and "clients and servers should not assume that each other are encoding the same way", including drive-letter colon and case (3.17 spec, "URI").

What the repo gives a hand-written protocol layer (ADR 0009 and ADR 0011 each say the workspace takes no outside crates; ADR 0009 "ruled out because the workspace takes no crates from outside the repo", ADR 0011 "The workspace takes no crates from outside the repo"):

- A strict JSON reader: `parse_json_at` returns a `JsonValue` with `get`, `as_str`, `as_bool`, `as_array`, `as_u64`, `duplicate_key`; it follows RFC 8259, refuses trailing commas, raw control characters, lone surrogate escapes and nesting past 128 (`crates/oska-syntax/src/json.rs:1-130`, `json.rs:308-340`). Numbers stay as text (`json.rs:18-19`), and `as_u64` refuses `-1`, `1.0`, `1e3` (`json.rs:55-66`). LSP ids, line numbers and the `Content-Length` are non-negative integers, so `as_u64` fits; a negative `id` or a float would need a different accessor.
- A second reader and writer in `oskac` (`crates/oskac/src/json.rs:1-100`: `Json`, `quote`, `quote_option`) with depth limit 32 (`json.rs:9`). Use one; I found two.
- `json_escape` (`crates/oska-syntax/src/lib.rs:885-899`) and `Diagnostic::to_json` (`lib.rs:762-`) already write span, line, column, severity, fix edits and `url` for each diagnostic.
- `oskac hook claude` reads JSON on stdin with the first reader (`crates/oskac/src/hook.rs:175-180`), and `std.mcp` (an Oska-written stdio server, newline-delimited, `crates/oska-check/src/std/mcp.osk`) is precedent for a stdio JSON-RPC loop but not for `Content-Length` framing.
- Missing: a `Content-Length` reader and writer, a JSON-RPC dispatcher with request ids and cancellation (`$/cancelRequest`), a writer for JSON values (the shared reader has no writer; only string escaping), a document store, and URI to path conversion.

Mapping from the checker's data (Inference): `Diagnostic.severity` (`Error`, `Note`; `lib.rs:462-472`) maps to LSP Error and Information; `related` to `relatedInformation`; `code` and `url` to `code` and `codeDescription`; `fix` with its `applicability` to code actions (only `machine` fixes as quick fixes by default).

Effect on spec #275: set the target to LSP 3.17 with the exact request set above, negotiate `positionEncoding` (prefer `utf-8`), name the shared `oska_syntax::json` reader as the only reader, and add a JSON writer and `Content-Length` framing as new code in `oskac`.

## 7. Editor distribution

- Claude Code: see section 4; `.lsp.json` in the plugin, binary on `PATH`.
- Neovim: define a server with `vim.lsp.config('name', { cmd = {...}, filetypes = {...}, root_markers = {...} })` and turn it on with `vim.lsp.enable('name')`; or put a table in `lsp/<name>.lua` on `runtimepath` (`after/lsp/` overrides). `cmd` is a string list or a function; `filetypes` unset attaches to all; `root_markers` are searched upward (https://raw.githubusercontent.com/neovim/neovim/master/runtime/doc/lsp.txt, CONFIG section; the rendered `neovim.io/doc/user/lsp/` page came back empty). Neovim still needs a filetype for `.osk` files (`vim.filetype.add`); I did not read that page. Open.
- Helix: `languages.toml` in `<config_dir>/helix/` or `.helix/` in a project; `[language-server.<name>]` with `command` (must be in `$PATH`) and `args`; `[[language]]` with `name`, `scope`, `file-types`, `roots`, `language-servers`, `grammar` (https://docs.helix-editor.com/languages.html). Helix highlights through tree-sitter grammars named by `grammar`.
- Zed: a language is a directory with `config.toml` (`name`, `grammar`), a Tree-sitter grammar declared in `extension.toml` under `[grammars.<name>]` with `repository` and `rev`, and `highlights.scm`. A server is `[language_servers.<name>]` in `extension.toml`, with `languages`, and the extension's Rust code implements `language_server_command` returning a command, args and env (https://zed.dev/docs/extensions/languages). A user setting that points at a binary without an extension: not covered by the page I read. Open.
- VS Code: the sample client is a normal extension that uses `vscode-languageclient` (`^9.0.1`), creates a `LanguageClient` with `ServerOptions` and a `documentSelector` (`scheme: 'file'`, `language`), and `client.start()` launches the server. The sample runs a Node module over IPC; running a native executable over stdio is not on that page or in the client README I read (https://code.visualstudio.com/api/language-extensions/language-server-extension-guide). Open: read the `vscode-languageclient` API reference for `Executable` and `TransportKind.stdio`.
- Highlighting: VS Code's base layer is a TextMate grammar (regular expressions, scopes like `keyword.operator.arithmetic.js`); semantic tokens from a server are "an addition" on top, and may arrive after a delay. A grammar is contributed under `contributes.languages` (`id`, `extensions`) and `contributes.grammars` (`language`, `scopeName`, `path`) (https://code.visualstudio.com/api/language-extensions/syntax-highlight-guide). Helix and Zed use tree-sitter instead.
- A minimal VS Code extension therefore needs: `package.json` with `contributes.languages` for `.osk`, `contributes.grammars` pointing at a `.tmGrammar.json`, `engines.vscode`, a `main` entry that starts the client, `vscode-languageclient` as a dependency, and a setting for the `oskac` path (from the page above; the Marketplace packaging steps were not read).

Inference: the server is the same for all editors (`GLOSSARY.md:467-469`); what differs is each editor's file-type and highlighting setup. A single TextMate grammar can serve VS Code (and, as a TextMate grammar, other TextMate-based editors); Helix and Zed need a tree-sitter grammar, which is a second grammar to maintain. Semantic tokens from `oskac lsp` (a later request) would let one set of rules colour all clients that support them.

Effect on spec #275: list the four editors with the config snippet each needs, make TextMate the first grammar and defer tree-sitter, and keep the VS Code extension thin (grammar plus client launching `oskac lsp`).

## 8. Cross-platform

- Windows stdio: the Microsoft C runtime translates `\n` to `\r\n` on output and `\r\n` to `\n` on input in text mode (`_O_TEXT`); `_O_BINARY` suppresses both; `_setmode` is "typically used to modify the default translation mode of stdin and stdout" and must be called before any I/O on the stream (https://learn.microsoft.com/en-us/cpp/c-runtime-library/reference/setmode). That page does not state the default mode of stdin and stdout and does not mention Ctrl+Z.
- Inference: a Rust `std::io::stdout` writes bytes through the Windows API and does not use the CRT text mode, so `Content-Length` stays exact. I did not find a source for this in the pages I read; a Windows CI test must send a body containing `\n` and check byte counts. The repo has no CRT dependency on Windows (ADR 0009: `ntdll` by name with `raw-dylib`).
- `Content-Length` counts bytes of the UTF-8 body, and the header line ends are `\r\n` on every platform (3.17 spec, Base Protocol). Write them as byte literals, never with `println!`.
- File URIs (RFC 8089, https://www.rfc-editor.org/rfc/rfc8089.html): the local form is `file:///path` (empty authority); `localhost` as authority means the same; `file://host/path` is a non-local file (Sections 1.1, 2, 3, Appendix B). A Windows drive letter is `file:///c:/path/to/file` (Appendix E.2). Old URIs may write `c|` and are fixed by replacing `|` with `:` (E.2.2). A UNC path `\\host\Share\path` maps to `file://host/Share/path` (E.3.1). Non-ASCII text is UTF-8 then percent-encoded (Section 4). The LSP spec adds that clients may or may not encode the drive-letter colon, and may differ in drive-letter case (3.17 spec, "URI").
- Inference: the server should compare documents by path after decoding and (on Windows) case-folding the drive letter, never by URI string. It should reject authority-bearing URIs other than empty or `localhost`.
- Repo path rules already exist for the cache: a backslash or colon in a package URL or version is refused on every platform (`crates/oska-check/src/package_cache.rs:7-11`), and report paths are package-relative with `/` (`crates/oskac/src/package.rs:452-456`, test at `package.rs:514`).
- Line endings and columns. Oska counts lines by `\n` only: `LineIndex` splits at `\n` (`crates/oska-syntax/src/lib.rs:573-577`) and `Location::spanning` counts `\n` (`lib.rs:522-527`). `\r` is lexer whitespace (`lib.rs:1108-1110`), and a `//` comment runs to `\n`, so it includes a trailing `\r` (`lib.rs:1113-1118`). Columns count characters (Unicode scalar values) (`lib.rs:498-505`, `program.rs:160-169`). LSP counts `\n`, `\r\n` and `\r` as line ends, and columns in the negotiated encoding (default UTF-16) (3.18 spec, Position). So: a lone `\r` is a line end for LSP and not for Oska; a CRLF file is the same for both; a column from `Location` equals a UTF-32 column, not UTF-16 (any character above U+FFFF differs) and not UTF-8.

Inference: the server needs its own offset-to-position conversion over the document text. Negotiating `utf-8` makes columns equal to byte offsets, which are `Span`'s unit, and avoids a conversion on those clients; offering `utf-32` matches `Location` columns. A lone `\r` should be a diagnostic or documented as unsupported, since the two sides disagree on the line.

Effect on spec #275: require binary-safe stdout on Windows with a CI test, specify URI-to-path rules (decode, drive-letter case, only empty or `localhost` authority), and state the position conversion (negotiate `utf-8`, fall back to `utf-16`, treat lone `\r` as unsupported).

## Sources

Repo (read at `/home/user/oska`, 2026-12-05):

- `crates/oska-syntax/src/lib.rs`, `parser.rs`, `ast.rs`, `json.rs`
- `crates/oska-check/src/lib.rs`, `package.rs`, `body.rs`, `infer.rs`, `resolve.rs`, `collect.rs`, `program.rs`, `program/lower.rs`, `dependencies.rs`, `package_cache.rs`, `ty.rs`
- `crates/oskac/src/cache.rs`, `package.rs`, `package_cache.rs`, `dependencies.rs`, `json.rs`, `hook.rs`
- `docs/adr/0008`, `0009`, `0010`, `0011`, `0041`; `GLOSSARY.md`; `plugins/oska/.claude-plugin/plugin.json`

Web (accessed 2026-12-05):

1. https://code.claude.com/docs/en/plugins/manifest-reference.md (fetched as `/docs/en/plugins-reference`)
2. https://code.claude.com/docs/en/plugins/components.md
3. https://code.claude.com/docs/en/plugins/code-intelligence.md
4. https://code.claude.com/docs/en/tools-reference.md
5. https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/
6. https://microsoft.github.io/language-server-protocol/specifications/lsp/3.18/specification/
7. https://raw.githubusercontent.com/microsoft/language-server-protocol/gh-pages/_specifications/lsp/3.17/language/definition.md
8. https://raw.githubusercontent.com/microsoft/language-server-protocol/gh-pages/_specifications/lsp/3.17/language/documentSymbol.md
9. https://raw.githubusercontent.com/microsoft/language-server-protocol/gh-pages/_specifications/lsp/3.17/language/publishDiagnostics.md
10. https://code.visualstudio.com/docs/editing/workspaces/workspace-trust
11. https://code.visualstudio.com/api/language-extensions/language-server-extension-guide
12. https://code.visualstudio.com/api/language-extensions/syntax-highlight-guide
13. https://raw.githubusercontent.com/neovim/neovim/master/runtime/doc/lsp.txt (https://neovim.io/doc/user/lsp/ returned no text)
14. https://docs.helix-editor.com/languages.html
15. https://zed.dev/docs/extensions/languages
16. https://www.rfc-editor.org/rfc/rfc8089.html
17. https://learn.microsoft.com/en-us/cpp/c-runtime-library/reference/setmode
18. https://raw.githubusercontent.com/microsoft/vscode-languageserver-node/main/client/README.md (no relevant content)

Not read: LSP 3.17 text of hover, references and workspace/symbol, and the last 20 000 characters of the 3.17 and 3.18 pages (the fetch tool cut them off); Claude Code's LSP tool input schema; Neovim filetype registration; Zed binary-path settings; the `vscode-languageclient` API reference; the VS Code extension packaging guide; spec issue #275 text.
