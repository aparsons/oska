// SPDX-License-Identifier: Apache-2.0
//! Type checker for the Oska programming language.
//!
//! [`check_module`] checks one source file against the embedded
//! **prelude** (`src/prelude.osk`) and returns a [`CheckReport`]: every
//! diagnostic, the **authority** of every function, every **audit
//! site** (a call a reviewer must see, such as `.assume_trusted()`:
//! `body/audit.rs`), and every **attenuation** (a call that narrows a
//! capability, such as `.restrict_to("docs")`: `body/attenuation.rs`).
//! The report is
//! produced even when there are errors. [`CheckReport::to_json`] is what
//! `oskac check --format=json` prints; `docs/checker.md` describes it.
//! A report with no diagnostics also carries the **checked program**
//! ([`program`]) that backends such as `oska-run` execute (ADR 0007);
//! [`builtins`] tells them what the prelude's built-in types are.
//! A `use std.*` adds that module's declarations (`src/std/*.osk`) to
//! the prelude the file sees.
//!
//! [`check_package`] checks a [`Package`], every module of a program
//! with its manifest, and returns one report in which every diagnostic,
//! audit site and attenuation names its file (`package.rs`).
//! [`check_file`], what `oskac check <file.osk>` runs, is a package of
//! one module. [`check_module`] checks a source string alone, naming no
//! file.
//!
//! The pipeline runs in order: collect declarations, resolve names, check
//! declarations (`cap`, `main`, capitalization, recursive types, where
//! `Scope` may appear: `decl_rules.rs`), check that functions, methods,
//! and impls are unique and that inherent impls are for the module's own
//! types (`coherence.rs`), check trait impls, check function, test, and
//! contract bodies (`body.rs`, with local bidirectional inference), then
//! compute authority. A test body sees `t: TestContext` from the prelude.
//! Under `--release`, bodies are also scanned for `dbg(...)` and
//! `todo()`, every capability-bearing parameter must be used, and every
//! capability-bearing field of a `cap struct` must be read (**unused
//! authority**, `unused_authority.rs`).
//!
//! # Diagnostic codes
//!
//! Checker codes are `E02xx` and `E03xx`, defined in the `codes` module
//! below. The canonical table of what each means, what it spans, and
//! which carry a machine-applicable fix is in `docs/checker.md`; a
//! conformance test keeps it in step with `codes`.

use oska_syntax::ast::Module;
use oska_syntax::{json_escape, Diagnostic, Location, ParseResult, Span};

pub mod api;
mod authority;
pub mod authority_diff;
mod body;
pub mod builtins;
mod coherence;
mod collect;
mod const_cycles;
pub mod context;
pub mod contracts;
mod contradiction;
pub mod core_ir;
pub mod coverage;
pub mod crypto_policy;
mod decl_rules;
mod dependencies;
mod dependency_authority;
mod effects;
#[cfg(test)]
mod error_node_tests;
pub mod explain_type;
pub mod foreign_names;
pub mod guard;
pub mod hashing;
mod hoist;
mod hole;
mod infer;
mod instantiation;
mod items;
mod length;
pub mod limits;
mod link;
mod lockfile;
mod manifest;
mod moves;
pub mod obligations;
mod package;
mod package_cache;
mod parallel_sites;
pub mod position;
mod prelude;
pub mod program;
mod recursion;
mod release;
mod resolution;
mod resolve;
mod suggest;
mod toolchain;
mod traits;
mod ty;
mod unused_authority;
mod usefulness;
mod vacuous;
pub mod wasm_refusal;

pub use coverage::{CoverableFunction, CoverageTable, FunctionHits};
pub use dependencies::{is_dependency_path, Dependencies, DependencyPackage};
pub use dependency_authority::{
    audit_dependencies, check_approvals, lock_entries, package_authorities, AuditApproval,
    AuditEntry,
};
pub use lockfile::{
    canonical_listing, hex as hex_digest, listing_hash, lock_unwritable, lock_would_change,
    lockfile_unreadable, LockEntry, Lockfile, Sha256, FORMAT as LOCKFILE_FORMAT, LOCKFILE_PATH,
    MODE as LISTING_MODE,
};
pub use manifest::{
    check_alias_clashes, compare_semver, decode_manifest, parse_manifest, parse_manifest_for,
    Approval, CryptoSettings, Dependency, EmbedEntry, Manifest, CURRENT_EDITION, EDITIONS,
};
pub use package::{
    check_file, check_package, not_a_package, run_of_library, symlink_refused, Locator,
    ModuleSource, Package, ENTRY_MODULE, MANIFEST_PATH,
};
/// Every diagnostic code that only the release check
/// (`CheckOptions { release: true }`) reports.
pub use package_cache::{
    is_plain as is_plain_cache_name, package_cache_dir, parse_commit, CachedFile, PackageCache,
    PackageFiles, LAYOUT as PACKAGE_CACHE_LAYOUT, MAX_COMMIT_BYTES,
    MAX_DEPTH as PACKAGE_CACHE_MAX_DEPTH,
};
pub use release::CODES as RELEASE_CODES;
pub use resolution::{resolve, PackageManifests, Resolution, ResolvedDependency, ResolvedPackage};
pub use toolchain::{
    debug_escapes, declared_intrinsics as std_rt_intrinsics, is_intrinsic,
    RT_SOURCE as STD_RT_SOURCE,
};
/// The name of the prelude's fixed-size array type, `Array` (ADR 0071).
pub use ty::ARRAY as ARRAY_TYPE_NAME;
/// The classification levels (ADR 0029) and the capability types that
/// carry one as a ceiling, for `oskac`'s signed policy.
pub use ty::{carries_ceiling, Class};

/// The IANA time zone database release that `std.time`'s zone data was
/// generated from, such as `2026e`. It is what `time.zone_data_version()`
/// returns and what `oskac --version` prints (ADR 0043).
pub fn zone_data_version() -> &'static str {
    const SOURCE: &str = include_str!("std/tzdata.osk");
    // The line `"2026e"` after `pub fn version() -> String {`.
    let after = SOURCE
        .split("pub fn version() -> String {")
        .nth(1)
        .unwrap_or("");
    after.split('"').nth(1).unwrap_or("")
}

/// Whether `path` names a `std` module written in Oska, such as
/// `std.json`: a program that imports it runs the module's code as its
/// own, on every backend.
pub fn std_module_written_in_oska(path: &str) -> bool {
    link::is_std_path(path)
}

/// Whether `report` says the package needs a newer `oskac` (`E0407`). The
/// one place that decides it: such a package is refused for that alone, by
/// every command.
pub fn needs_newer_oskac(report: &CheckReport) -> bool {
    report
        .diagnostics
        .iter()
        .any(|d| d.code == codes::MANIFEST_TOOLCHAIN)
}

/// Whether the related places of a diagnostic with `code` are a **flow
/// path**, which the human report prints.
pub fn has_flow_path(code: &str) -> bool {
    matches!(
        code,
        codes::UNTRUSTED_TEXT
            | codes::CLASSIFICATION_LOST
            | codes::SINK_CEILING
            | codes::HOST_CEILING
    ) || is_secret_use(code)
}

/// Whether `code` refuses a use of a secret, whose flow path is of secrecy.
fn is_secret_use(code: &str) -> bool {
    matches!(
        code,
        codes::SECRET_INTERPOLATED
            | codes::SECRET_COMPARED
            | codes::SECRET_DISPLAYED
            | codes::SECRET_BRANCH
            | codes::SECRET_ADDRESS
            | codes::SECRET_VARIABLE_TIME
            | codes::SECRET_ORDERED
    )
}

/// The diagnostic codes this crate reports.
pub(crate) mod codes {
    pub const UNKNOWN_NAME: &str = "E0200";
    pub const WRONG_NAMESPACE: &str = "E0201";
    pub const DUPLICATE_NAME: &str = "E0202";
    pub const PKG_OUTSIDE_PACKAGE: &str = "E0203";
    pub const UNKNOWN_PKG_MODULE: &str = "E0204";
    pub const NOT_IN_MODULE: &str = "E0205";
    pub const PRIVATE_ITEM: &str = "E0206";
    pub const IMPORT_CYCLE: &str = "E0207";
    pub const NAME_BOUND_TWICE: &str = "E0208";
    pub const TOOLCHAIN_ONLY: &str = "E0209";
    pub const CAP_REQUIRED: &str = "E0210";
    pub const MAIN_PARAM: &str = "E0211";
    pub const MAIN_RETURN: &str = "E0212";
    pub const NOT_UPPERCASE: &str = "E0213";
    pub const NOT_LOWERCASE: &str = "E0214";
    pub const NO_BASE_CASE: &str = "E0215";
    pub const DBG_IN_RELEASE: &str = "E0216";
    pub const MAIN_CONFINED: &str = "E0217";
    pub const IMPL_CONTRACT: &str = "E0218";
    pub const MAIN_CONTRACT: &str = "E0219";
    pub const MISMATCH: &str = "E0220";
    pub const UNKNOWN_VALUE: &str = "E0221";
    pub const LITERAL_OUT_OF_RANGE: &str = "E0222";
    pub const BAD_OPERAND: &str = "E0223";
    pub const ARGUMENT_COUNT: &str = "E0224";
    pub const BAD_LABEL: &str = "E0225";
    pub const MISSING_LABEL: &str = "E0226";
    pub const NO_FIELD: &str = "E0227";
    pub const NO_MEMBER: &str = "E0228";
    pub const ASSIGN_TO_LET: &str = "E0229";
    pub const MUTATING_CALL_ON_LET: &str = "E0230";
    pub const NOT_CALLABLE: &str = "E0231";
    pub const OUTSIDE_LOOP: &str = "E0232";
    pub const CANNOT_INFER: &str = "E0233";
    pub const NOT_A_VALUE: &str = "E0234";
    pub const NOT_ITERABLE: &str = "E0235";
    pub const CONST_CYCLE: &str = "E0236";
    pub const IMPLICIT_INT_TO_FLOAT: &str = "E0237";
    pub const ARRAY_LENGTH: &str = "E0238";
    pub const ARRAY_INDEX: &str = "E0239";
    pub const IGNORED_RESULT: &str = "E0240";
    pub const TRY_OPERAND: &str = "E0241";
    pub const TRY_ERROR_TYPE: &str = "E0242";
    pub const TRY_KIND: &str = "E0243";
    pub const UNKNOWN_VARIANT: &str = "E0250";
    pub const PATTERN_FIELD_COUNT: &str = "E0251";
    pub const PATTERN_LABEL: &str = "E0252";
    pub const NOT_EXHAUSTIVE: &str = "E0253";
    pub const UNREACHABLE_ARM: &str = "E0254";
    pub const NOT_IN_BOUNDS: &str = "E0260";
    pub const MISSING_METHOD: &str = "E0261";
    pub const IMPL_SIGNATURE: &str = "E0262";
    pub const NOT_IN_TRAIT: &str = "E0263";
    pub const AMBIGUOUS_METHOD: &str = "E0264";
    pub const NOT_IMPLEMENTED: &str = "E0265";
    pub const NOT_A_MAP_KEY: &str = "E0266";
    pub const CAPTURING_CLOSURE: &str = "E0270";
    pub const FORGED: &str = "E0271";
    pub const PRIVATE_FIELD: &str = "E0272";
    pub const PATH_METHOD_ON_FS: &str = "E0273";
    pub const BREAKS_TYPE_PARAMETER: &str = "E0274";
    pub const IMPURE_IN_CONTRACT: &str = "E0280";
    pub const CONTRACT_NOT_BOOL: &str = "E0281";
    pub const LEAVES_CONTRACT: &str = "E0282";
    pub const CONFLICTING_IMPL: &str = "E0290";
    pub const FOREIGN_INHERENT_IMPL: &str = "E0291";
    pub const SCOPE_ESCAPES: &str = "E0292";
    pub const TODO_IN_RELEASE: &str = "E0293";
    pub const USE_OUTSIDE_STD: &str = "E0294";
    pub const UNKNOWN_MODULE: &str = "E0295";
    pub const UNUSED_AUTHORITY: &str = "E0296";
    pub const UNUSED_FIELD_AUTHORITY: &str = "E0297";
    pub const HOLE: &str = "E0298";
    pub const UNTRUSTED_TEXT: &str = "E0300";
    pub const SINK_NOT_IMPORTED: &str = "E0310";
    pub const UNKNOWN_SINK_TAG: &str = "E0311";
    pub const NOT_EXPORTED: &str = "E0312";
    pub const UNTRUSTED_WITHOUT_TRUST_FLAG: &str = "E0320";
    pub const CLASSIFICATION_LOST: &str = "E0321";
    pub const CLASSIFIED_MISUSE: &str = "E0322";
    pub const SINK_CEILING: &str = "E0323";
    pub const LOWER_LEVEL_NOT_WRITTEN: &str = "E0325";
    pub const LOWER_NOTHING: &str = "E0326";
    pub const HOST_CEILING: &str = "E0328";
    pub const CEILING_ATTENUATION: &str = "E0329";
    pub const CEILING_RAISED: &str = "E0330";
    pub const QUALIFIED_ONLY: &str = "E0340";
    pub const TEXT_AS_SINK_LITERAL: &str = "E0341";
    pub const SECRET_INTERPOLATED: &str = "E0350";
    pub const SECRET_COMPARED: &str = "E0351";
    pub const SECRET_DISPLAYED: &str = "E0352";
    pub const SECRET_BRANCH: &str = "E0353";
    pub const SECRET_ADDRESS: &str = "E0354";
    pub const SECRET_VARIABLE_TIME: &str = "E0355";
    pub const SECRET_ORDERED: &str = "E0356";
    pub const SECRET_FLOAT: &str = "E0357";
    pub const PRIVATE_TO_MODULE: &str = "E0360";
    pub const CONSTANT_CONTRACT: &str = "E0361";
    pub const SELF_COMPARISON_CONTRACT: &str = "E0362";
    pub const ENSURES_IGNORES_RESULT: &str = "E0363";
    pub const CONTRADICTORY_REQUIRES: &str = "E0364";
    pub const MANIFEST_SYNTAX: &str = "E0400";
    pub const MANIFEST_UNSUPPORTED: &str = "E0401";
    pub const MANIFEST_UNKNOWN: &str = "E0402";
    pub const MANIFEST_MISSING: &str = "E0404";
    pub const MANIFEST_VALUE: &str = "E0405";
    pub const MANIFEST_DUPLICATE: &str = "E0406";
    pub const MANIFEST_TOOLCHAIN: &str = "E0407";
    pub const MANIFEST_ALIAS: &str = "E0408";
    pub const MANIFEST_DEPENDENCY: &str = "E0409";
    pub const BAD_MODULE_NAME: &str = "E0410";
    pub const SYMLINK_IN_SOURCE: &str = "E0411";
    pub const MAIN_OUTSIDE_ENTRY: &str = "E0412";
    pub const NOT_A_PACKAGE: &str = "E0413";
    pub const RUN_OF_LIBRARY: &str = "E0414";
    pub const MANIFEST_APPROVAL: &str = "E0415";
    pub const PACKAGE_NOT_CACHED: &str = "E0417";
    pub const PACKAGE_CACHE_REFUSED: &str = "E0418";
    pub const DEPENDENCY_CYCLE: &str = "E0419";
    pub const DEPENDENCY_UNSATISFIED: &str = "E0420";
    pub const DEPENDENCY_WRONG_VERSION: &str = "E0421";
    pub const LOCKFILE_MALFORMED: &str = "E0426";
    pub const LOCKFILE_FORMAT: &str = "E0427";
    pub const LOCK_MISMATCH: &str = "E0428";
    pub const LISTING_REFUSED: &str = "E0429";
    pub const DEPENDENCY_AUTHORITY: &str = "E0430";
    pub const LOCK_WOULD_CHANGE: &str = "E0435";
    pub const LOCK_UNWRITABLE: &str = "E0436";
    pub const WASM_REFUSED: &str = "E0437";
    pub const MANIFEST_EDITION: &str = "E0439";
    pub const EMBEDDED_ASSET_NOT_LITERAL: &str = "E0440";
    pub const EMBEDDED_ASSET_UNKNOWN: &str = "E0441";
    pub const ARRAY_TYPE: &str = "E0443";
    pub const LENGTH_EXPRESSION: &str = "E0446";
    pub const USE_ONCE_COPIED: &str = "E0447";
    pub const USED_AFTER_MOVE: &str = "E0448";
    pub const USE_ONCE_CAPTURED: &str = "E0449";
    pub const USE_ONCE_IN_LOOP: &str = "E0450";
    pub const LINEAR_NOT_CONSUMED: &str = "E0451";
    pub const MARKER_TOO_WEAK: &str = "E0452";
    pub const REF_PARAMETER_MOVED: &str = "E0453";
    pub const MOVED_WHILE_BORROWED: &str = "E0454";
    pub const ASSOCIATED_LENGTH: &str = "E0455";
    pub const IMPL_LENGTHS: &str = "E0456";
    pub const IMPL_LENGTH_VALUE: &str = "E0457";
    pub const PARAMETER_SET_NOT_ALLOWED: &str = "E0458";
    pub const QUANTUM_VULNERABLE: &str = "E0459";
    pub const FIPS_X25519_ALONE: &str = "E0460";
}

/// Options that change what is checked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckOptions {
    /// Checking for a release build: `--release`.
    pub release: bool,
    /// The manifest's `[crypto]` (ADR 0061): `tls_hybrid` changes the
    /// program, and the profile is the policy `policy_date` enforces.
    pub crypto: CryptoSettings,
    /// Hold the program to the algorithm policy as of this date
    /// (`oskac check`): `None` checks nothing against it.
    pub policy_date: Option<crypto_policy::Date>,
    /// The build's embedded-asset names (ADR 0060, `--embed` and
    /// `[[embed]]`, ticket #1172), which `std.embedded.asset`'s literal
    /// argument is checked against. Empty when the build embeds nothing.
    pub embedded_assets: Vec<String>,
}

/// The result of checking a module.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CheckReport {
    /// Every diagnostic, in source order.
    pub diagnostics: Vec<Diagnostic>,
    /// Informational notes, in source order: the hole note of each
    /// `todo()` in a normal check (`hole.rs`). A note refuses nothing, so
    /// it is no diagnostic: the exit code, the checked program and every
    /// caller that tests `diagnostics` are as they were without it. Empty
    /// under `--release`.
    pub notes: Vec<Diagnostic>,
    /// One entry per function and `impl` method, in source order.
    pub functions: Vec<FunctionAuthority>,
    /// Every audit site, in source order.
    pub audit: Vec<AuditSite>,
    /// Every attenuation of a capability, in source order.
    pub attenuations: Vec<Attenuation>,
    /// Every `requires` and `ensures` clause with its status, in source
    /// order (ADR 0045).
    pub contracts: Vec<contracts::Contract>,
    /// The **checked program** a backend runs (`program.rs`): present
    /// only when there are no diagnostics.
    pub program: Option<program::Program>,
    /// Every name in the source, with its type and where it is defined
    /// (spec #275): built whether or not the program has diagnostics.
    /// `None` for a report of a manifest or dependency error. A file with
    /// syntax errors has one too, for its intact code (`recovered`).
    pub index: Option<position::PositionIndex>,
    /// Whether the checked tree had syntax errors and was checked from its
    /// recovered form (ADR 0066, spec #1222): the diagnostics hold them,
    /// and `index` covers only the intact code.
    pub recovered: bool,
    /// The algorithms the program's own code reaches, with the policy's
    /// verdict on each (ticket #1371). Filled when the options give a
    /// `policy_date`, empty otherwise.
    pub crypto: Vec<crypto_policy::Reached>,
    /// The policy that checked `crypto`: the manifest's profile and the
    /// date. `None` when the options gave no `policy_date`.
    pub policy: Option<crypto_policy::Policy>,
}

impl CheckReport {
    /// The program a backend may run: present only when the report has no
    /// diagnostics. `oskac build`, `run` and `test` take their program
    /// from here, so a tree with an error node (`E0171`, ADR 0066) never
    /// reaches a backend.
    pub fn runnable(&self) -> Option<&program::Program> {
        self.program
            .as_ref()
            .filter(|_| self.diagnostics.is_empty())
    }
}

/// Check a tree built by hand, or parsed elsewhere from `src`, as
/// [`check_module`] checks a parsed file. The tree may hold an error node
/// (`E0171`): a tree the parser recovered from a syntax error holds
/// one, and so does a tree a test builds.
pub fn check_tree(src: &str, module: &Module, options: CheckOptions) -> CheckReport {
    check_parsed(src, module, options, link::Modules::default(), false)
}

/// A call a reviewer must see: one that vouches for untrusted text, or
/// exposes a secret. `body/audit.rs` decides which calls these are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditSite {
    /// The function the call is in, named as in `functions`, or the test
    /// it is in, labelled as an [`Attenuation`]'s is ([`FnOrTest::label`]).
    pub function: String,
    /// What the call does.
    pub kind: AuditKind,
    /// The whole call expression.
    pub span: Span,
    /// The file the call is in, named by a package check.
    pub location: Option<Location>,
    /// The text of the function, method or test that holds the call, one
    /// space between tokens and no comments, as a package check reads it.
    /// An authority policy signs its digest, so a changed site is seen.
    pub item: Option<String>,
}

/// What an audit site does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditKind {
    /// Vouches for untrusted text: `.assume_trusted()`.
    TrustAssertion,
    /// Reads a secret's value: `.expose()`.
    SecretExposure,
    /// Lowers a classification: `Declassify.lower` (ADR 0029).
    Declassification,
    /// A `scope(sched)`: where `Sched` is held, so tasks that hold a
    /// capability may run in parallel (ADR 0046).
    SchedScope,
    /// A `scope` with no `Sched` that spawns a task that holds a
    /// capability: that task runs in spawn order, not in parallel. A note
    /// for the author; nothing is refused.
    OrderedScope,
    /// A call of `store.open_with_mode` (or `open_retaining_with_mode`) with the literal mode `Sealed`:
    /// the records are sealed under the store key (ADR 0055).
    StoreModeSealed,
    /// A call of `store.open_with_mode` (or `open_retaining_with_mode`) with the literal mode
    /// `Authenticated`: records in the clear, tamper-evident, no
    /// confidentiality.
    StoreModeAuthenticated,
    /// A call of `store.open_with_mode` (or `open_retaining_with_mode`) with the literal mode `Plain`:
    /// records in the clear, no key, no confidentiality.
    StoreModePlain,
    /// A call of `store.open_with_mode` (or `open_retaining_with_mode`) whose mode is not a literal, so the
    /// report cannot say what it is; `describe` says at run time.
    StoreModeComputed,
}

impl AuditKind {
    /// The kind as the report names it: the method's name, such as
    /// `assume_trusted`.
    pub fn as_str(self) -> &'static str {
        match self {
            AuditKind::TrustAssertion => "assume_trusted",
            AuditKind::SecretExposure => "expose",
            AuditKind::Declassification => "lower",
            AuditKind::SchedScope => "scope_sched",
            AuditKind::OrderedScope => "scope_in_order",
            AuditKind::StoreModeSealed => "store_mode_sealed",
            AuditKind::StoreModeAuthenticated => "store_mode_authenticated",
            AuditKind::StoreModePlain => "store_mode_plain",
            AuditKind::StoreModeComputed => "store_mode_computed",
        }
    }
}

/// Renders as `audit: assume_trusted (bytes 52..73)`, as the
/// human-readable report lists it.
impl std::fmt::Display for AuditSite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "audit: {} (bytes {}..{})",
            self.kind.as_str(),
            self.span.start,
            self.span.end
        )
    }
}

impl AuditSite {
    /// Render as a single-line JSON object, with a `path` before `span`
    /// when the site names its file.
    pub fn to_json(&self) -> String {
        format!(
            "{{\"function\":\"{}\",\"kind\":\"{}\",{}\"span\":{{\"start\":{},\"end\":{}}}}}",
            json_escape(&self.function),
            self.kind.as_str(),
            path_json(&self.location),
            self.span.start,
            self.span.end
        )
    }
}

/// One attenuation: a call of a prelude method that narrows a
/// capability, such as `read.restrict_to("docs")` or `dir.read_only()`.
/// `body/attenuation.rs` decides which calls these are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attenuation {
    /// The function the call is in, named as in `functions`, or the test
    /// it is in. A closure's attenuations belong to the function around
    /// it.
    pub function: FnOrTest,
    /// The method: `restrict_to`, `restrict_to_file`, `read_only` or
    /// `write_only`.
    pub method: String,
    /// The whole call expression.
    pub span: Span,
    /// The capability kind the method is called on, such as `FsRead`.
    pub source: String,
    /// The capability kind it returns, such as `DirRead`.
    pub result: String,
    /// The root it narrows to.
    pub root: AttenuationRoot,
    /// The file the call is in, named by a package check.
    pub location: Option<Location>,
}

/// What an attenuation is in: a function, or a `test` block (#150).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FnOrTest {
    /// A function or method, named as in the report's `functions`. The
    /// empty name stands for none: a module constant's initializer.
    Fn(String),
    Test(TestName),
}

impl Default for FnOrTest {
    fn default() -> FnOrTest {
        FnOrTest::Fn(String::new())
    }
}

/// How the report names a `test` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TestName {
    /// The name the test is written with.
    Named(String),
    /// A test written with no name text: told by its line (from 1) in
    /// its file.
    Unnamed { line: usize },
}

impl FnOrTest {
    /// The name the JSON report's `function` carries: a function's own
    /// name, `test "<name>"` for a test, with the name written as an Oska
    /// string, or `test at line <n>` for a test with no name text.
    pub fn label(&self) -> String {
        match self {
            FnOrTest::Fn(name) => name.clone(),
            FnOrTest::Test(TestName::Named(name)) => format!("test {}", oska_string(name)),
            FnOrTest::Test(TestName::Unnamed { line }) => format!("test at line {line}"),
        }
    }

    /// What heads the function's attenuations in the human report: `fn
    /// <name>`, or the test's label.
    fn heading(&self) -> String {
        match self {
            FnOrTest::Fn(name) => format!("fn {name}"),
            FnOrTest::Test(_) => self.label(),
        }
    }
}

impl std::fmt::Display for FnOrTest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label())
    }
}

/// `text` as an Oska string literal. A quote, a backslash and a brace are
/// escaped as Oska spells them, and so are a newline, a tab, a carriage
/// return and NUL. Any other control character is written `\u{..}`, which
/// Oska has no escape for, so that it cannot move or split a line of the
/// report. Everything else, including text outside ASCII, is as written.
fn oska_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' | '\\' | '{' | '}' => {
                out.push('\\');
                out.push(c);
            }
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\0' => out.push_str("\\0"),
            c if c.is_control() => out.push_str(&format!("\\u{{{:x}}}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The root an attenuation narrows to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttenuationRoot {
    /// The method takes no root: `read_only` and `write_only`.
    Absent,
    /// A string literal or a module constant, with its text. Narrowing a
    /// directory capability gives the path relative to its own root, as
    /// written.
    Literal(String),
    /// Anything else: only known when the program runs.
    Computed,
}

impl Attenuation {
    /// The root as the JSON report names it: its text, or `None` when the
    /// method takes none or the root is computed at runtime.
    pub fn root_text(&self) -> Option<&str> {
        match &self.root {
            AttenuationRoot::Literal(text) => Some(text),
            AttenuationRoot::Absent | AttenuationRoot::Computed => None,
        }
    }

    /// One line of the human-readable report, such as
    /// `FsRead -> DirRead: restrict_to "docs" (bytes 52..73)`, after
    /// `path:line:col: ` when the attenuation names its file.
    pub fn to_human(&self) -> String {
        let root = match &self.root {
            AttenuationRoot::Absent => String::new(),
            AttenuationRoot::Literal(text) => format!(" {text:?}"),
            AttenuationRoot::Computed => " computed at runtime".to_string(),
        };
        let location = self
            .location
            .as_ref()
            .map_or_else(String::new, |l| format!("{l}: "));
        format!(
            "{location}{} -> {}: {}{root} (bytes {}..{})",
            self.source, self.result, self.method, self.span.start, self.span.end
        )
    }

    /// Render as a single-line JSON object, with a `path` before `span`
    /// when the attenuation names its file.
    pub fn to_json(&self) -> String {
        let root = self.root_text().map_or_else(
            || "null".to_string(),
            |text| format!("\"{}\"", json_escape(text)),
        );
        format!(
            "{{\"function\":\"{}\",\"method\":\"{}\",{}\"span\":{{\"start\":{},\"end\":{}}},\"source\":\"{}\",\"result\":\"{}\",\"root\":{root}}}",
            json_escape(&self.function.label()),
            json_escape(&self.method),
            path_json(&self.location),
            self.span.start,
            self.span.end,
            json_escape(&self.source),
            json_escape(&self.result)
        )
    }
}

/// One function's entry in the authority report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionAuthority {
    /// The function's name, `Type.method` for a method of an inherent
    /// `impl`, or `<Type as Trait>.method` for one of `impl Trait for
    /// Type`. In a package, `pkg.` and the module path come first, as in
    /// `pkg.util.text.shout` (see `link::Modules::function_name` and
    /// `trait_method_name`). No two functions share a name.
    pub name: String,
    /// Declared `pub`: part of its package's API.
    pub public: bool,
    /// The built-in capabilities the function can reach, in order of first
    /// appearance. Attenuated capabilities keep their names, such as
    /// `FsRead`.
    pub authority: Vec<String>,
    /// The capability-bearing parameters, the receiver (`self`) included,
    /// and what each supplies.
    pub via: Vec<Via>,
    /// No parameter is capability-bearing.
    pub pure: bool,
    /// For `call` of an implementation of `std.mcp`'s `Toolset`: what
    /// each tool reaches (`authority/tools.rs`).
    pub toolset: Option<ToolsetAuthority>,
    /// The dependency the function is in, as `<url>@<version>`: `None` for
    /// a function of the package itself.
    pub package: Option<String>,
}

/// The tools of an implementation of `std.mcp`'s `Toolset`, listed under
/// its `call` method in the authority report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolsetAuthority {
    /// The implementing type, as the checked program names it
    /// ([`program::Program::types`]).
    pub implementation: String,
    /// `call` is a `match` on the tool's name whose arms are string
    /// literals, so each tool has its own entry. When not, `tools` is one
    /// entry, with no name, for the whole toolset.
    pub split: bool,
    /// One entry per literal arm, in order, then one per name that
    /// `specs` gives a tool with no arm, which runs the default arm.
    pub tools: Vec<ToolAuthority>,
    /// The names of the literal arms that no spec names, when `specs`
    /// names its tools with literals.
    pub arms_without_spec: Vec<String>,
    /// The default arm of a split `call`, which runs every name with no
    /// literal arm: its entry has no name. `None` when not split.
    pub default: Option<ToolAuthority>,
    /// `specs` names its tools with literals, so its names were checked
    /// against the arms of a split `call`.
    pub specs_checked: bool,
}

/// One tool's entry in the authority report: what the code that runs it
/// reaches, through the fields of `self`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolAuthority {
    /// The tool's name; `None` for the entry of a toolset not split per
    /// tool.
    pub name: Option<String>,
    /// The tool has its own arm; false for a spec that runs the default
    /// arm.
    pub arm: bool,
    /// The built-in capabilities the tool can reach, in order of first
    /// appearance.
    pub authority: Vec<String>,
    /// What supplies them: `self`, or a field such as `self.notes`.
    pub via: Vec<Via>,
    /// The tool reaches nothing capability-bearing.
    pub pure: bool,
}

impl ToolAuthority {
    /// The tool writes to standard output, which an MCP server's protocol
    /// owns.
    pub fn writes_protocol_stream(&self) -> bool {
        self.authority.iter().any(|c| c == "Stdout")
    }

    /// One indented line of the human-readable report, such as
    /// `  tool "read_note": DirRead (self.notes)`.
    pub fn to_human(&self) -> String {
        let label = match &self.name {
            Some(name) => format!("tool {}", quoted(name)),
            None => "tools (not split per tool)".to_string(),
        };
        let note = if self.arm {
            ""
        } else {
            "; no arm: runs the default arm"
        };
        self.labelled(&label, note)
    }

    /// `label`, then what the entry reaches, `note`, and the protocol
    /// stream note when it reaches `Stdout`, on one indented line.
    fn labelled(&self, label: &str, note: &str) -> String {
        let mut line = format!("  {label}: {}{note}", words(self.pure, &self.via));
        if self.writes_protocol_stream() {
            line.push_str("; writes to the protocol stream (Stdout)");
        }
        line
    }

    /// Render as a single-line JSON object.
    pub fn to_json(&self) -> String {
        let name = self
            .name
            .as_ref()
            .map_or_else(|| "null".to_string(), |n| format!("\"{}\"", json_escape(n)));
        format!(
            "{{\"name\":{name},\"arm\":{},\"authority\":{},\"via\":[{}],\"pure\":{},\"protocol_stream\":{}}}",
            self.arm,
            json_strings(&self.authority),
            via_json(&self.via),
            self.pure,
            self.writes_protocol_stream()
        )
    }
}

impl ToolsetAuthority {
    /// The lines the human-readable report gives the toolset, each
    /// indented and ending in a newline.
    pub fn to_human(&self) -> String {
        let mut out = String::new();
        for tool in &self.tools {
            out.push_str(&tool.to_human());
            out.push('\n');
        }
        if let Some(default) = &self.default {
            out.push_str(&default.labelled("default arm", ""));
            out.push('\n');
        }
        for name in &self.arms_without_spec {
            out.push_str(&format!("  note: arm {} has no spec\n", quoted(name)));
        }
        if self.split && !self.specs_checked {
            out.push_str(
                "  note: `specs` is not a list of `mcp.ToolSpec.new` calls with literal names, \
                 so its names are not checked against the arms\n",
            );
        }
        out
    }

    /// Render as a single-line JSON object.
    pub fn to_json(&self) -> String {
        let tools: Vec<String> = self.tools.iter().map(ToolAuthority::to_json).collect();
        let default = self
            .default
            .as_ref()
            .map_or_else(|| "null".to_string(), ToolAuthority::to_json);
        format!(
            "{{\"split\":{},\"tools\":[{}],\"default\":{default},\"arms_without_spec\":{},\"specs_checked\":{}}}",
            self.split,
            tools.join(","),
            json_strings(&self.arms_without_spec),
            self.specs_checked
        )
    }
}

/// `text` in double quotes, as the report shows a tool's name.
fn quoted(text: &str) -> String {
    format!("\"{}\"", text.escape_default())
}

/// What a function or a tool can reach, as its line of the report says
/// it: `pure`, or each capability-bearing source with what it supplies,
/// as `Stdout (io), FsRead (fs)`.
fn words(pure: bool, via: &[Via]) -> String {
    if pure {
        return "pure".to_string();
    }
    let sources: Vec<String> = via
        .iter()
        .map(|via| {
            let mut kinds = via.capabilities.clone();
            kinds.extend(via.generics.iter().map(|g| format!("generic {g}")));
            if kinds.is_empty() {
                format!("cap fn ({})", via.param)
            } else {
                format!("{} ({})", kinds.join(", "), via.param)
            }
        })
        .collect();
    sources.join(", ")
}

/// The `via` entries of a function or a tool, as JSON objects joined by
/// commas.
fn via_json(via: &[Via]) -> String {
    let via: Vec<String> = via
        .iter()
        .map(|v| {
            let generics = if v.generics.is_empty() {
                String::new()
            } else {
                format!(",\"generics\":{}", json_strings(&v.generics))
            };
            format!(
                "{{\"param\":\"{}\",\"capabilities\":{}{generics}}}",
                json_escape(&v.param),
                json_strings(&v.capabilities)
            )
        })
        .collect();
    via.join(",")
}

/// A capability-bearing parameter and the capabilities it supplies. A
/// `cap fn` parameter is capability-bearing but names no capabilities.
/// A parameter whose type is or holds a bounded type parameter names the
/// parameter in `generics`: its type argument may be capability-bearing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Via {
    pub param: String,
    pub capabilities: Vec<String>,
    /// The bounded type parameters the parameter's type is or holds, in
    /// order of first appearance.
    pub generics: Vec<String>,
}

impl CheckReport {
    /// Render as `{"diagnostics": [...], "functions": [...], "audit":
    /// [...], "attenuations": [...]}`, with one diagnostic, function,
    /// audit site, or attenuation per line. Every array is present, even
    /// when empty.
    pub fn to_json(&self) -> String {
        self.to_json_with(&[])
    }

    /// [`CheckReport::to_json`], with `extra`, keys and their JSON values,
    /// in order, after the report's own keys: `oskac check` adds
    /// `verdict`, and `--baseline` puts `authority_diff` before it.
    pub fn to_json_with(&self, extra: &[(&str, &str)]) -> String {
        let extra: String = extra
            .iter()
            .map(|(key, value)| format!(",\n  \"{}\": {value}", json_escape(key)))
            .collect();
        let diagnostics: Vec<String> = self.diagnostics.iter().map(Diagnostic::to_json).collect();
        let authority = effects::section(
            &self.functions.iter().collect::<Vec<_>>(),
            &self.audit.iter().collect::<Vec<_>>(),
            &self.attenuations.iter().collect::<Vec<_>>(),
        );
        let contract_lines: Vec<String> = self
            .contracts
            .iter()
            .map(contracts::Contract::to_json)
            .collect();
        // Present only when a note exists, so a report without one is as
        // it always was.
        let notes = if self.notes.is_empty() {
            String::new()
        } else {
            let notes: Vec<String> = self.notes.iter().map(Diagnostic::to_json).collect();
            format!(",\n  \"notes\": {}", json_lines(&notes))
        };
        let extra = format!("{notes}{extra}");
        format!(
            "{{\n  \"diagnostics\": {},\n{authority},\n  \"contracts\": {},\n  \"contract_counts\": {}{extra}\n}}\n",
            json_lines(&diagnostics),
            json_lines(&contract_lines),
            contracts::counts_json(&self.contracts)
        )
    }

    /// The authority report as `oskac check <path>` prints it on standard
    /// output: one line per function and method, each followed by its
    /// attenuations (indented), then one line per audit site, each ending
    /// in a newline. Diagnostics are not part of it. An audit line starts
    /// with its location, `path:line:col`, when the report names its file
    /// (a package check), and with `path` otherwise.
    pub fn authority_to_human(&self, path: &str) -> String {
        let mut out = String::new();
        let mut listed = vec![false; self.attenuations.len()];
        for function in &self.functions {
            out.push_str(&function.to_human());
            out.push('\n');
            if let Some(toolset) = &function.toolset {
                out.push_str(&toolset.to_human());
            }
            let owner = FnOrTest::Fn(function.name.clone());
            self.list_attenuations(&owner, &mut listed, &mut out);
        }
        // A function the report has no line for, such as a trait's
        // default method, or a test, still shows what it attenuates.
        for i in 0..listed.len() {
            if !listed[i] {
                let owner = &self.attenuations[i].function;
                out.push_str(&format!("{}:\n", owner.heading()));
                self.list_attenuations(owner, &mut listed, &mut out);
            }
        }
        for site in &self.audit {
            match &site.location {
                Some(location) => out.push_str(&format!("{location}: {site}\n")),
                None => out.push_str(&format!("{path}: {site}\n")),
            }
        }
        out
    }
}

impl CheckReport {
    /// Append the attenuations in `owner` that are not yet `listed`, one
    /// indented line each, and mark them listed.
    fn list_attenuations(&self, owner: &FnOrTest, listed: &mut [bool], out: &mut String) {
        for (i, attenuation) in self.attenuations.iter().enumerate() {
            if !listed[i] && attenuation.function == *owner {
                listed[i] = true;
                out.push_str(&format!("  {}\n", attenuation.to_human()));
            }
        }
    }
}

impl FunctionAuthority {
    /// One line of the human-readable authority report, such as
    /// `fn main: Stdout (io), FsRead (fs)` or `fn add: pure`.
    pub fn to_human(&self) -> String {
        let package = self
            .package
            .as_ref()
            .map_or_else(String::new, |p| format!(" [{p}]"));
        format!(
            "{}fn {}: {}{package}",
            self.pub_marker(),
            self.name,
            self.authority_words()
        )
    }

    /// What the function can reach, as its line of the report says it
    /// after the name: `pure`, or each capability-bearing parameter with
    /// what it supplies, as `Stdout (io), FsRead (fs)`.
    pub fn authority_words(&self) -> String {
        words(self.pure, &self.via)
    }

    fn pub_marker(&self) -> &'static str {
        if self.public {
            "pub "
        } else {
            ""
        }
    }

    /// Render as a single-line JSON object, with a `toolset` for the
    /// `call` of an implementation of `std.mcp`'s `Toolset`.
    pub fn to_json(&self) -> String {
        let toolset = self
            .toolset
            .as_ref()
            .map_or_else(String::new, |t| format!(",\"toolset\":{}", t.to_json()));
        let package = self.package.as_ref().map_or_else(String::new, |p| {
            format!("\"package\":\"{}\",", json_escape(p))
        });
        format!(
            "{{\"name\":\"{}\",{package}{}\"authority\":{},\"via\":[{}],\"pure\":{}{toolset}}}",
            json_escape(&self.name),
            if self.public { "\"pub\":true," } else { "" },
            json_strings(&self.authority),
            via_json(&self.via),
            self.pure
        )
    }
}

/// `"path":"...",` for an entry that names its file, and nothing for one
/// that does not.
fn path_json(location: &Option<Location>) -> String {
    location.as_ref().map_or_else(String::new, |l| {
        format!("\"path\":\"{}\",", json_escape(&l.path))
    })
}

fn json_strings(items: &[String]) -> String {
    let quoted: Vec<String> = items
        .iter()
        .map(|s| format!("\"{}\"", json_escape(s)))
        .collect();
    format!("[{}]", quoted.join(","))
}

/// A JSON array with one element per line.
fn json_lines(items: &[String]) -> String {
    if items.is_empty() {
        return "[]".to_string();
    }
    format!("[\n    {}\n  ]", items.join(",\n    "))
}

/// `src` without its std-only `#[algorithm(..)]` lines. A `std` module
/// that is checked as user code, to hold it to user rules, needs them
/// gone: user code may not write them (ADR 0061).
#[doc(hidden)]
pub fn without_std_attributes(src: &str) -> String {
    src.lines()
        .filter(|line| !line.trim_start().starts_with("#[algorithm("))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Check `src` as a module, with default options.
pub fn check_module(src: &str) -> CheckReport {
    check_module_with(src, CheckOptions::default())
}

/// Check `src` as a module. A file with syntax errors reports them with
/// the diagnostics of the code outside every error node, and no program
/// (`recovered`, ADR 0066).
pub fn check_module_with(src: &str, options: CheckOptions) -> CheckReport {
    let ParseResult { module, errors } = oska_syntax::parse_module_result(src);
    if !errors.is_empty() || module.has_error_node() {
        return check_broken(src, module, errors, options);
    }
    // A `std` module written in Oska is checked with the file, as one
    // more module of the program (`link.rs`).
    if !prelude::oska_std_imports(&module, src).is_empty() {
        return package::check_single_with_std(src, options);
    }
    check_parsed(src, &module, options, link::Modules::default(), false)
}

/// Check a file with syntax errors: the syntax errors, with the type
/// errors of the code that touches no error node (ADR 0066).
fn check_broken(
    src: &str,
    module: Module,
    errors: Vec<Diagnostic>,
    options: CheckOptions,
) -> CheckReport {
    if !prelude::oska_std_imports(&module, src).is_empty() {
        // A file that imports `std` modules is linked from its source,
        // which parses it again and recovers the same way.
        return package::check_single_with_std(src, options);
    }
    let report = check_parsed(src, &module, options, link::Modules::default(), false);
    with_syntax_errors(report, &module, errors)
}

/// `report`, checked from a tree that holds error nodes, as the report of
/// a broken file: the syntax errors and the diagnostics outside every
/// error node, and no program (ADR 0066). The tree's own `E0171` is left
/// out when a syntax error says it, and kept when `errors` is empty, so
/// the report is never silent. The position index stays: it was built
/// for the intact code.
pub(crate) fn with_syntax_errors(
    mut report: CheckReport,
    module: &Module,
    errors: Vec<Diagnostic>,
) -> CheckReport {
    let broken = module.error_node_spans();
    let says_it = !errors.is_empty();
    report.diagnostics.retain(|d| {
        if d.code == "E0171" {
            return !says_it;
        }
        !broken
            .iter()
            .any(|b| d.span.start < b.end && b.start <= d.span.end)
    });
    report.diagnostics.extend(errors);
    report.diagnostics.sort_by_key(|d| d.span.start);
    report.program = None;
    report.recovered = true;
    report
}

/// Check `module`, parsed from `src`, whose spans are offsets into `src`:
/// one source file, or the module that joins a package's modules
/// (`link.rs`), whose `modules` say which module each part of `src` is.
/// `toolchain` says it is the toolchain's own `std.rt`, joined with the
/// modules it imports, which may name intrinsics.
pub(crate) fn check_parsed(
    src: &str,
    module: &Module,
    options: CheckOptions,
    modules: link::Modules,
    toolchain: bool,
) -> CheckReport {
    check_source(src, module, options, modules, toolchain)
}

/// Check the toolchain's own `std.rt` source, the one text that may name
/// the intrinsics it declares. There is no way to ask for this on any
/// other source.
pub fn check_toolchain_rt() -> CheckReport {
    match oska_syntax::parse_prelude(toolchain::RT_SOURCE) {
        // The `std` modules the runtime imports are checked with it, as
        // one more module of the program (`link.rs`).
        Ok(module) if !prelude::oska_std_imports(&module, toolchain::RT_SOURCE).is_empty() => {
            package::check_toolchain_with_std(toolchain::RT_SOURCE)
        }
        Ok(module) => check_source(
            toolchain::RT_SOURCE,
            &module,
            CheckOptions::default(),
            link::Modules::default(),
            true,
        ),
        Err(err) => CheckReport {
            diagnostics: vec![err],
            ..CheckReport::default()
        },
    }
}

/// `E0171`: a tree that holds an error node is for reading only (ADR
/// 0066). Reporting it leaves the report with a diagnostic, so it carries
/// no checked program and `oskac build`, `run` and `test` refuse it. The
/// checker never reports it for a recovered tree (the syntax error says
/// it), so it fires for a tree that reaches `check_tree` with an error node.
fn refuse_error_nodes(module: &Module, diagnostics: &mut Vec<Diagnostic>) {
    for span in module.error_node_spans() {
        diagnostics.push(Diagnostic::new(
            "E0171",
            "the syntax tree holds text the parser could not read, so it cannot be built or run",
            span,
        ));
    }
}

fn check_source(
    src: &str,
    module: &Module,
    options: CheckOptions,
    modules: link::Modules,
    toolchain_rt: bool,
) -> CheckReport {
    let mut diagnostics = Vec::new();
    refuse_error_nodes(module, &mut diagnostics);
    if !toolchain_rt {
        toolchain::module(src, &mut diagnostics);
    }
    let decls = collect::Decls::collect(module, &mut diagnostics);
    resolve::module(module, &decls, &mut diagnostics);
    decl_rules::module(src, module, &decls, &mut diagnostics);
    coherence::module(module, &decls, &mut diagnostics);
    recursion::module(module, &decls, &mut diagnostics);
    if options.release {
        release::module(module, &mut diagnostics);
    }
    let items = items::Items::collect(module, &decls);
    traits::module(src, module, &decls, &items, &mut diagnostics);
    if options.release {
        unused_authority::module(src, module, &decls, &mut diagnostics);
    }
    let mut findings = body::Findings {
        diagnostics,
        modules,
        embedded_assets: options.embedded_assets.clone(),
        ..body::Findings::default()
    };
    body::module(src, module, &decls, &items, &mut findings);
    let body::Findings {
        mut diagnostics,
        mut audit,
        mut attenuations,
        resolutions,
        typing,
        assumed,
        instances,
        modules,
        field_reads,
        ..
    } = findings;
    instantiation::module(module, &decls, &items, assumed, instances, &mut diagnostics);
    const_cycles::module(module, &resolutions, &mut diagnostics);
    if options.release {
        vacuous::module(module, &items, &typing.types, &mut diagnostics);
    }
    // Fields are judged only on an otherwise clean program: a body that
    // failed to check may read a field the checker could not resolve.
    if options.release && diagnostics.iter().all(|d| release::CODES.contains(&d.code)) {
        unused_authority::fields(src, module, &decls, &field_reads, &mut diagnostics);
    }
    let contracts = contracts::report(module, &items, &modules);
    let index = position::build(module, &resolutions, &typing, &decls, &modules);
    let notes = if options.release {
        Vec::new()
    } else {
        hole::notes(&index, &modules)
    };
    let index = Some(index);
    let program = diagnostics
        .is_empty()
        .then(|| program::lower::module(src, module, &items, &resolutions, &typing));
    let functions = authority::report(module, &decls, &items, &modules);
    if let Some(program) = &program {
        audit.extend(parallel_sites::of(program));
    }
    let mut program = program.map(|mut program| {
        program.toolsets = toolsets(&functions);
        program::specialize::run(&mut program);
        fill_reached(&mut program);
        crypto_policy::apply_tls_hybrid(&mut program, options.crypto.tls_hybrid);
        program
    });
    // The algorithm policy: the program's reach into `std`'s algorithms.
    let mut notes = notes;
    let mut crypto = Vec::new();
    let policy_used = options.policy_date.map(|today| crypto_policy::Policy {
        profile: options.crypto.profile,
        today,
    });
    if let (Some(today), Some(checked)) = (options.policy_date, &program) {
        let policy = crypto_policy::Policy {
            profile: options.crypto.profile,
            today,
        };
        crypto = crypto_policy::reached(checked, policy, &|offset| !modules.in_std(offset));
        let found = crypto_policy::check(checked, policy, &|offset| !modules.in_std(offset));
        if !found.errors.is_empty() {
            program = None;
        }
        diagnostics.extend(found.errors);
        notes.extend(found.notes);
    }
    // FIPS mode: X25519 used alone is refused (ticket #1374).
    if options.crypto.fips {
        if let Some(checked) = &program {
            let found =
                crypto_policy::fips_findings(checked, options.crypto.tls_hybrid, &|offset| {
                    !modules.in_std(offset)
                });
            if !found.is_empty() {
                program = None;
            }
            diagnostics.extend(found);
        }
    }
    // An intrinsic name is also an unknown name; E0209 says it better.
    let refused: Vec<_> = diagnostics
        .iter()
        .filter(|d| d.code == codes::TOOLCHAIN_ONLY)
        .map(|d| d.span)
        .collect();
    diagnostics.retain(|d| d.code == codes::TOOLCHAIN_ONLY || !refused.contains(&d.span));
    diagnostics.sort_by_key(|d| d.span.start);
    // A `std` module written in Oska is the toolchain's code, its trust
    // assertions reviewed there (`tests/std_json.rs` lists them): the
    // report is about the program's own.
    audit.retain(|site| !modules.in_std(site.span.start));
    attenuations.retain(|a| !modules.in_std(a.span.start));
    audit.sort_by_key(|site| site.span.start);
    // A chain shares its start: the inner call, which ends first, is first.
    attenuations.sort_by_key(|a| (a.span.start, a.span.end));
    CheckReport {
        diagnostics,
        notes,
        functions,
        audit,
        attenuations,
        contracts,
        program,
        index,
        recovered: false,
        crypto,
        policy: policy_used,
    }
}

/// The implementations of `std.mcp`'s `Toolset` among `functions`, as the
/// checked program carries them.
fn toolsets(functions: &[FunctionAuthority]) -> Vec<program::Toolset> {
    functions
        .iter()
        .filter_map(|function| {
            let toolset = function.toolset.as_ref()?;
            let tools = if toolset.split {
                toolset
                    .tools
                    .iter()
                    .filter_map(|t| Some((t.name.clone()?, kinds(&t.authority, &t.via))))
                    .collect()
            } else {
                Vec::new()
            };
            Some(program::Toolset {
                implementation: toolset.implementation.clone(),
                tools,
                whole: kinds(&function.authority, &function.via),
            })
        })
        .collect()
}

/// The capability kinds of something that reaches `authority`, through
/// `via`: a capability held by a type parameter could be any, so one that
/// reaches a bounded type parameter also reaches [`program::UNKNOWN_KIND`].
fn kinds(authority: &[String], via: &[Via]) -> Vec<String> {
    let mut kinds = authority.to_vec();
    if via.iter().any(|v| !v.generics.is_empty()) {
        kinds.push(program::UNKNOWN_KIND.to_string());
    }
    kinds
}

/// Give each implementation of `Toolset` its `reached` method: the
/// capability kinds of the tool it is asked about, as the report
/// computes them. `std.mcp`'s `serve` calls it to derive a tool's
/// annotations, so a program cannot claim them: the body is replaced
/// whatever the program wrote.
fn fill_reached(program: &mut program::Program) {
    for carried in program.toolsets.clone() {
        let stem = &carried.implementation;
        let Some(key) = [
            format!("<{stem} as pkg.std.mcp.Toolset>.reached"),
            format!("<{stem} as std.mcp.Toolset>.reached"),
        ]
        .into_iter()
        .find(|key| program.functions.contains_key(key)) else {
            continue;
        };
        #[expect(
            clippy::expect_used,
            reason = "`key` was found in `program.functions` by the `find` just above"
        )]
        let reached = program.functions.get_mut(&key).expect("found above");
        let span = reached.body.span;
        let list = program::Type::Named {
            name: "List".to_string(),
            args: vec![program::Type::String],
        };
        let expr = |kind, ty: &program::Type| program::Expr {
            kind,
            ty: ty.clone(),
            span,
        };
        let names = |kinds: &[String]| {
            let items = kinds
                .iter()
                .map(|k| expr(program::ExprKind::Str(k.clone()), &program::Type::String))
                .collect();
            expr(
                program::ExprKind::Block {
                    stmts: Vec::new(),
                    value: Some(Box::new(expr(program::ExprKind::List(items), &list))),
                },
                &list,
            )
        };
        // `if name == "a" { [...] } else if name == "b" { [...] } else { whole }`
        let mut body = names(&carried.whole);
        for (tool, kinds) in carried.tools.iter().rev() {
            let name = expr(program::ExprKind::Local(0), &program::Type::String);
            let literal = expr(program::ExprKind::Str(tool.clone()), &program::Type::String);
            let cond = expr(
                program::ExprKind::Binary {
                    op: oska_syntax::ast::BinaryOp::Eq,
                    lhs: Box::new(name),
                    rhs: Box::new(literal),
                    int: None,
                },
                &program::Type::Bool,
            );
            body = expr(
                program::ExprKind::If {
                    cond: Box::new(cond),
                    then_branch: Box::new(names(kinds)),
                    else_branch: Some(Box::new(body)),
                },
                &list,
            );
        }
        reached.body = body;
    }
}
