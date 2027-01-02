// SPDX-License-Identifier: Apache-2.0
//! The algorithm policy (ADR 0061, ticket #1370): which cryptographic
//! algorithms a program may reach, checked by `oskac check`.
//!
//! A `std` function that implements an algorithm says so with
//! `#[algorithm("ML-KEM", "768")]` (only `std` may write it), which the
//! checked program carries as [`Program::algorithms`]. The check follows
//! calls from the program's own functions and tests through `std` and
//! collects the algorithms it reaches. A call of a trait method counts as
//! a call of every impl of that method, unless the instance is known: a
//! generic function that needs a length is specialized first
//! ([`super::program::specialize`]), so `Hybrid(MlKem768, X25519)` reaches
//! those two and not `MlKem512`.
//!
//! The policy is the manifest's `[crypto] policy`, a [`Profile`]:
//!
//! - `default` follows NIST IR 8547. A quantum-vulnerable algorithm (RSA,
//!   ECDSA, Ed25519, X25519, ECDH) is deprecated after 2030, so the check
//!   notes it from 2031-01-01, and disallowed after 2035, so it is an error
//!   from 2036-01-01. ML-KEM-768 and -1024 and ML-DSA-65 and -87 are
//!   allowed; ML-KEM-512 and ML-DSA-44 are not.
//! - `cnsa-2.0` follows CNSA 2.0: only ML-KEM-1024 and ML-DSA-87, and the
//!   quantum-vulnerable algorithms noted from 2027-01-01 and refused from
//!   2031-01-01, after the 2030-12-31 date for retiring them.
//! - `compat` is `default` with ML-KEM-512 and ML-DSA-44 allowed too.
//!
//! The date is the system clock's, unless `--today` or `OSKA_TODAY` gives
//! one. There are no waivers: the profile is the only lever.
//!
//! - `E0458`: the program reaches a parameter set the profile does not
//!   allow.
//! - `E0459`: the program reaches a quantum-vulnerable algorithm past its
//!   date: a note from the warn date, an error from the fail date.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::ops::ControlFlow;

use oska_syntax::{Diagnostic, Severity, Span};

use crate::program::{walk, Algorithm, Callee, Program, Type, Visit};

/// The profile of `[crypto] policy`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Default,
    Cnsa20,
    Compat,
}

impl Profile {
    /// The profile `name` names: `default`, `cnsa-2.0` or `compat`.
    pub fn named(name: &str) -> Option<Profile> {
        match name {
            "default" => Some(Profile::Default),
            "cnsa-2.0" => Some(Profile::Cnsa20),
            "compat" => Some(Profile::Compat),
            _ => None,
        }
    }

    /// The name the manifest writes.
    pub fn name(self) -> &'static str {
        match self {
            Profile::Default => "default",
            Profile::Cnsa20 => "cnsa-2.0",
            Profile::Compat => "compat",
        }
    }
}

/// A calendar date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

impl Date {
    /// `YYYY-MM-DD`, a real date.
    pub fn parse(text: &str) -> Option<Date> {
        let mut parts = text.split('-');
        let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
        if parts.next().is_some() || year.len() != 4 || month.len() != 2 || day.len() != 2 {
            return None;
        }
        let date = Date {
            year: year.parse().ok()?,
            month: month.parse().ok()?,
            day: day.parse().ok()?,
        };
        let days = [
            31,
            if date.leap() { 29 } else { 28 },
            31,
            30,
            31,
            30,
            31,
            31,
            30,
            31,
            30,
            31,
        ];
        let in_month = usize::from(date.month)
            .checked_sub(1)
            .and_then(|m| days.get(m))?;
        (date.day >= 1 && date.day <= *in_month).then_some(date)
    }

    /// The date `days` after 1970-01-01 (negative before it).
    pub fn from_days(days: i64) -> Date {
        // Howard Hinnant's civil-from-days.
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = yoe + era * 400 + i64::from(month <= 2);
        Date {
            year: i32::try_from(year).unwrap_or(9999),
            month: u8::try_from(month).unwrap_or(1),
            day: u8::try_from(day).unwrap_or(1),
        }
    }

    fn leap(self) -> bool {
        self.year % 4 == 0 && (self.year % 100 != 0 || self.year % 400 == 0)
    }
}

impl std::fmt::Display for Date {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

const fn date(year: i32, month: u8, day: u8) -> Date {
    Date { year, month, day }
}

/// The families whose security a quantum computer breaks.
const VULNERABLE: &[&str] = &["RSA", "ECDSA", "Ed25519", "X25519", "ECDH P-256"];

/// The date from which a quantum-vulnerable algorithm is noted, and the
/// date from which it is an error.
fn dates(profile: Profile) -> (Date, Date) {
    match profile {
        Profile::Default | Profile::Compat => (date(2031, 1, 1), date(2036, 1, 1)),
        Profile::Cnsa20 => (date(2027, 1, 1), date(2031, 1, 1)),
    }
}

/// Whether `profile` allows the parameter set of a post-quantum algorithm,
/// and when it does not, the sets it does allow.
fn allowed(profile: Profile, algorithm: &Algorithm) -> Result<(), &'static str> {
    let set = algorithm.set.as_str();
    match (algorithm.family.as_str(), profile) {
        ("ML-KEM", Profile::Cnsa20) if set != "1024" => Err("ML-KEM-1024"),
        ("ML-KEM", Profile::Default) if set == "512" => Err("ML-KEM-768 or ML-KEM-1024"),
        ("ML-DSA", Profile::Cnsa20) if set != "87" => Err("ML-DSA-87"),
        ("ML-DSA", Profile::Default) if set == "44" => Err("ML-DSA-65 or ML-DSA-87"),
        _ => Ok(()),
    }
}

/// What a check holds a program to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    pub profile: Profile,
    /// The date the dates are compared with.
    pub today: Date,
}

/// The algorithm of `algorithm`, as a person writes it: `ML-KEM-768`,
/// `Ed25519`, `ECDSA`.
fn shown(algorithm: &Algorithm) -> String {
    if algorithm.set.is_empty() {
        algorithm.family.clone()
    } else {
        format!("{}-{}", algorithm.family, algorithm.set)
    }
}

/// What the policy finds in `program`: errors, and notes that refuse
/// nothing. `own` says whether an offset into the program's text is in
/// code the program owns, as opposed to `std`.
pub struct Findings {
    pub errors: Vec<Diagnostic>,
    pub notes: Vec<Diagnostic>,
}

/// Call `found` for each algorithm a call in the program's own code
/// reaches: the function (or test) it is called in, the call's span, the
/// algorithm and whether the function called takes `Random`, once per call
/// and algorithm.
fn each_reach(
    program: &Program,
    own: &dyn Fn(usize) -> bool,
    found: &mut dyn FnMut(&str, Span, &Algorithm, bool),
) {
    if program.algorithms.is_empty() {
        return;
    }
    let mut reach = Reach::new(program);
    let mut seen: HashSet<(Span, Algorithm)> = HashSet::new();
    let mut visit = |name: &str, root: &crate::program::Expr| {
        let _ = walk(root, &mut |v| {
            if let Visit::Callee(callee, span) = v {
                for algorithm in reach.of_callee(callee) {
                    if seen.insert((span, algorithm.clone())) {
                        let random = takes_random(program, callee, &algorithm);
                        found(name, span, &algorithm, random);
                    }
                }
            }
            ControlFlow::<()>::Continue(())
        });
    };
    for (name, function) in &program.functions {
        if own(function.span.start) {
            for code in function.code() {
                visit(name, code);
            }
        }
    }
    for test in &program.tests {
        visit(&format!("test \"{}\"", test.name), &test.body);
    }
}

/// Whether `callee` is the function that does `algorithm` and has a
/// `Random` parameter, as hedged signing does. A function that only passes
/// `Random` on to something else does not count.
fn takes_random(program: &Program, callee: &Callee, algorithm: &Algorithm) -> bool {
    let Callee::Function(name) = callee else {
        return false;
    };
    if program.algorithms.get(name) != Some(algorithm) {
        return false;
    }
    program.functions.get(name).is_some_and(|function| {
        function
            .params
            .iter()
            .any(|p| matches!(&p.ty, Type::Named { name, .. } if name == "Random"))
    })
}

/// Hold `program` to `policy`.
pub fn check(program: &Program, policy: Policy, own: &dyn Fn(usize) -> bool) -> Findings {
    let mut findings = Findings {
        errors: Vec::new(),
        notes: Vec::new(),
    };
    each_reach(program, own, &mut |name, span, algorithm, _| {
        judge(algorithm, name, span, policy, &mut findings);
    });
    findings
}

/// FIPS mode (ticket #1374): the call sites in the program's own code that
/// reach X25519 and no ML-KEM, which the mode refuses (`E0460`); with the
/// TLS hybrid off (`tls_hybrid = false`), every call that reaches X25519
/// is one, because TLS then offers X25519 alone. A call that reaches the
/// hybrid reaches ML-KEM too, so it passes.
pub fn fips_findings(
    program: &Program,
    tls_hybrid: bool,
    own: &dyn Fn(usize) -> bool,
) -> Vec<Diagnostic> {
    let mut sites: BTreeMap<(usize, usize), (String, Span, bool, bool)> = BTreeMap::new();
    each_reach(program, own, &mut |name, span, algorithm, _| {
        let entry = sites
            .entry((span.start, span.end))
            .or_insert_with(|| (name.to_string(), span, false, false));
        match algorithm.family.as_str() {
            "X25519" => entry.2 = true,
            "ML-KEM" => entry.3 = true,
            _ => {}
        }
    });
    sites
        .into_values()
        .filter(|(_, _, x25519, ml_kem)| *x25519 && (!*ml_kem || !tls_hybrid))
        .map(|(name, span, _, _)| {
            let why = if tls_hybrid {
                "with no ML-KEM beside it"
            } else {
                "because `[crypto] tls_hybrid = false` leaves it alone"
            };
            Diagnostic::new(
                crate::codes::FIPS_X25519_ALONE,
                format!(
                    "`{name}` reaches X25519 {why}, and FIPS mode refuses X25519 alone; fix: use the hybrid X25519MLKEM768 (`std.hybrid`, or `tls_hybrid = true`) or ML-KEM-768 or ML-KEM-1024. FIPS mode uses only approved algorithms, implemented in Oska: Oska is not FIPS 140-3 validated"
                ),
                span,
            )
        })
        .collect()
}

/// What the policy says of one algorithm.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Allowed, and no date has passed.
    Allowed,
    /// A note: deprecated, not yet disallowed.
    Note,
    /// An error: not allowed, or disallowed.
    Error,
}

impl Verdict {
    /// The word a report writes.
    pub fn word(self) -> &'static str {
        match self {
            Verdict::Allowed => "allowed",
            Verdict::Note => "deprecated",
            Verdict::Error => "disallowed",
        }
    }
}

/// An algorithm the program's own code reaches, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reached {
    pub algorithm: Algorithm,
    /// The function or test the call is in.
    pub function: String,
    /// The call.
    pub span: Span,
    /// Whether the function called takes the `Random` capability.
    pub random: bool,
    pub verdict: Verdict,
}

/// Every algorithm the program's own code reaches, in call order, with
/// the policy's verdict on each (ticket #1371).
pub fn reached(program: &Program, policy: Policy, own: &dyn Fn(usize) -> bool) -> Vec<Reached> {
    let mut all = Vec::new();
    each_reach(program, own, &mut |name, span, algorithm, random| {
        all.push(Reached {
            algorithm: algorithm.clone(),
            function: name.to_string(),
            span,
            random,
            verdict: verdict(algorithm, policy),
        });
    });
    all.sort_by_key(|r| r.span.start);
    all
}

/// The policy's verdict on `algorithm`.
pub fn verdict(algorithm: &Algorithm, policy: Policy) -> Verdict {
    if allowed(policy.profile, algorithm).is_err() {
        return Verdict::Error;
    }
    if !VULNERABLE.contains(&algorithm.family.as_str()) {
        return Verdict::Allowed;
    }
    let (warn, fail) = dates(policy.profile);
    if policy.today >= fail {
        Verdict::Error
    } else if policy.today >= warn {
        Verdict::Note
    } else {
        Verdict::Allowed
    }
}

/// The NIST post-quantum security level of a post-quantum algorithm (FIPS
/// 203 and 204): 1, 3 or 5 for ML-KEM-512, -768 and -1024; 2, 3 or 5 for
/// ML-DSA-44, -65 and -87. `0` for an algorithm a quantum computer breaks.
pub fn nist_level(algorithm: &Algorithm) -> u8 {
    match (algorithm.family.as_str(), algorithm.set.as_str()) {
        ("ML-KEM", "512") => 1,
        ("ML-KEM", "768") | ("ML-DSA", "65") => 3,
        ("ML-KEM", "1024") | ("ML-DSA", "87") => 5,
        ("ML-DSA", "44") => 2,
        _ => 0,
    }
}

/// Whether a quantum computer breaks `algorithm`.
pub fn quantum_vulnerable(algorithm: &Algorithm) -> bool {
    VULNERABLE.contains(&algorithm.family.as_str())
}

/// `algorithm` as a person writes it: `ML-KEM-768`, `Ed25519`.
pub fn name_of(algorithm: &Algorithm) -> String {
    shown(algorithm)
}

/// Say what the policy thinks of `algorithm`, reached by a call at `span`
/// in `function`.
fn judge(algorithm: &Algorithm, function: &str, span: Span, policy: Policy, out: &mut Findings) {
    let name = shown(algorithm);
    if let Err(instead) = allowed(policy.profile, algorithm) {
        let hint = if policy.profile == Profile::Default {
            format!("use {instead}, or set `[crypto] policy = \"compat\"` in oska.toml to allow it")
        } else {
            format!("use {instead}, which `{}` requires", policy.profile.name())
        };
        out.errors.push(Diagnostic::new(
            crate::codes::PARAMETER_SET_NOT_ALLOWED,
            format!(
                "`{function}` reaches {name}, which the `{}` policy does not allow; fix: {hint}",
                policy.profile.name()
            ),
            span,
        ));
        return;
    }
    if !VULNERABLE.contains(&algorithm.family.as_str()) {
        return;
    }
    let (warn, fail) = dates(policy.profile);
    let (is_error, label) = if policy.today >= fail {
        (true, format!("disallowed since {fail}"))
    } else if policy.today >= warn {
        (
            false,
            format!("deprecated since {warn}, disallowed from {fail}"),
        )
    } else {
        return;
    };
    let mut diagnostic = Diagnostic::new(
        crate::codes::QUANTUM_VULNERABLE,
        format!(
            "`{function}` reaches {name}, which a quantum computer breaks: under the `{}` policy it is {label} (today is {}); fix: move to ML-KEM or ML-DSA, with the hybrid until peers support it",
            policy.profile.name(),
            policy.today
        ),
        span,
    );
    if is_error {
        out.errors.push(diagnostic);
    } else {
        diagnostic.severity = Severity::Note;
        out.notes.push(diagnostic);
    }
}

/// The type arguments a copy of a generic function was made for: `A` and
/// `B` of `name<A, B>`, split at the commas outside nested `<..>`.
fn instance_args(name: &str) -> Vec<&str> {
    let Some(open) = name
        .find(">.")
        .and_then(|at| name[at + 2..].find('<').map(|i| at + 2 + i))
    else {
        return plain_instance_args(name);
    };
    split_args(&name[open + 1..name.len().saturating_sub(1)])
}

/// The arguments of a copy of a plain function, `path.name<A, B>`.
fn plain_instance_args(name: &str) -> Vec<&str> {
    match (name.find('<'), name.ends_with('>')) {
        (Some(open), true) if !name.starts_with('<') => split_args(&name[open + 1..name.len() - 1]),
        _ => Vec::new(),
    }
}

fn split_args(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut depth, mut from) = (0usize, 0usize);
    for (at, c) in text.char_indices() {
        match c {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(text[from..at].trim());
                from = at + 1;
            }
            _ => {}
        }
    }
    if !text.trim().is_empty() {
        parts.push(text[from..].trim());
    }
    parts
}

/// Whether a trait call in `caller` may reach the impl method `target`.
/// A copy of a generic function was made for known type arguments, so its
/// trait calls reach only the impls of those types (a hybrid's calls on
/// `A` reach ML-KEM-768, not ML-KEM-512); a function with none may reach
/// every impl.
fn fits(caller: &str, target: &str) -> bool {
    let args = instance_args(caller);
    if args.is_empty() {
        return true;
    }
    let Some((self_type, _)) = target.strip_prefix('<').and_then(|t| t.split_once(" as ")) else {
        return true;
    };
    let wanted = instance_args(target);
    args.iter().any(|arg| {
        let (base, inner) = match arg.find('<') {
            Some(open) if arg.ends_with('>') => {
                (&arg[..open], split_args(&arg[open + 1..arg.len() - 1]))
            }
            _ => (*arg, Vec::new()),
        };
        base == self_type && (inner.is_empty() || wanted.is_empty() || inner == wanted)
    })
}

/// The algorithms each callee reaches, found once per callee name.
struct Reach<'p> {
    program: &'p Program,
    /// The impl methods a trait call may reach, by `Trait>.method`.
    impls: HashMap<String, Vec<&'p str>>,
    memo: HashMap<String, BTreeSet<Algorithm>>,
}

impl<'p> Reach<'p> {
    fn new(program: &'p Program) -> Reach<'p> {
        let mut impls: HashMap<String, Vec<&'p str>> = HashMap::new();
        for name in program.functions.keys() {
            // `<Type as Trait>.method`, or a copy of it made for type
            // arguments, `<Type as Trait>.method<Args>`.
            if let Some((_, rest)) = name.strip_prefix('<').and_then(|n| n.split_once(" as ")) {
                if let Some((trait_name, after)) = rest.split_once(">.") {
                    let method = after.split('<').next().unwrap_or(after);
                    impls
                        .entry(format!("{trait_name}>.{method}"))
                        .or_default()
                        .push(name);
                }
            }
        }
        Reach {
            program,
            impls,
            memo: HashMap::new(),
        }
    }

    /// The algorithms a call of `callee` reaches.
    fn of_callee(&mut self, callee: &Callee) -> Vec<Algorithm> {
        let starts: Vec<String> = match callee {
            Callee::Function(name) => vec![name.clone()],
            Callee::Trait { trait_name, method } => self
                .impls
                .get(&format!("{trait_name}>.{method}"))
                .map(|names| names.iter().map(|n| (*n).to_string()).collect())
                .unwrap_or_default(),
            Callee::Intrinsic(_) => Vec::new(),
        };
        let mut found = BTreeSet::new();
        for start in starts {
            found.extend(self.of_function(&start));
        }
        found.into_iter().collect()
    }

    /// The algorithms `start` reaches, itself included.
    fn of_function(&mut self, start: &str) -> BTreeSet<Algorithm> {
        if let Some(known) = self.memo.get(start) {
            return known.clone();
        }
        let mut found = BTreeSet::new();
        let mut visited: HashSet<String> = HashSet::new();
        let mut queue: VecDeque<String> = VecDeque::from([start.to_string()]);
        while let Some(name) = queue.pop_front() {
            if !visited.insert(name.clone()) {
                continue;
            }
            if let Some(algorithm) = self.program.algorithms.get(&name) {
                found.insert(algorithm.clone());
            }
            let Some(function) = self.program.functions.get(&name) else {
                continue;
            };
            for code in function.code() {
                let _ = walk(code, &mut |v| {
                    if let Visit::Callee(callee, _) = v {
                        match callee {
                            Callee::Function(next) => queue.push_back(next.clone()),
                            Callee::Trait { trait_name, method } => {
                                if let Some(names) =
                                    self.impls.get(&format!("{trait_name}>.{method}"))
                                {
                                    queue.extend(
                                        names
                                            .iter()
                                            .filter(|n| fits(&name, n))
                                            .map(|n| (*n).to_string()),
                                    );
                                }
                            }
                            Callee::Intrinsic(_) => {}
                        }
                    }
                    ControlFlow::<()>::Continue(())
                });
            }
        }
        self.memo.insert(start.to_string(), found.clone());
        found
    }
}

/// Give a program the manifest's `tls_hybrid`: when it is `false`,
/// `TlsConfig.default()` does not offer the hybrid. Returns whether
/// anything changed.
pub fn apply_tls_hybrid(program: &mut Program, tls_hybrid: bool) -> bool {
    if tls_hybrid {
        return false;
    }
    let mut changed = false;
    for (name, function) in &mut program.functions {
        if name.ends_with("TlsConfig.default") {
            changed |= turn_off(&mut function.body);
        }
    }
    changed
}

/// The `hybrid: true` argument of the `TlsConfig` the function builds, made
/// `false`: the last field of its construction.
fn turn_off(expr: &mut crate::program::Expr) -> bool {
    use crate::program::ExprKind;
    match &mut expr.kind {
        ExprKind::Construct { fields, .. } => match fields.last_mut() {
            Some(last) if matches!(last.kind, ExprKind::Bool(true)) => {
                last.kind = ExprKind::Bool(false);
                true
            }
            _ => false,
        },
        ExprKind::Block {
            value: Some(value), ..
        } => turn_off(value),
        _ => false,
    }
}

/// The algorithm of each tagged function, for the report (#1371).
pub fn tagged(program: &Program) -> BTreeMap<&str, &Algorithm> {
    program
        .algorithms
        .iter()
        .map(|(name, algorithm)| (name.as_str(), algorithm))
        .collect()
}
