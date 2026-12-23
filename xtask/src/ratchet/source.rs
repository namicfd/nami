//! What the base reads from the head's source as data, with `syn`.
//!
//! It runs no head code (ADR-0022) and reads the rule tables, the `check_*` calls of the rule
//! modules, and the lint declarations and registrations. Each file is first held to the dialect of
//! [`super::dialect`], in which these readings are what the compiler builds.
//!
//! Mutation testing makes no mutant for a changed table row. These checks cover the registry's
//! tables as data: every base row must be in the head unchanged or narrowed in what it permits,
//! and every base `check_*` call site must still be there. That is a statement about the
//! tables and the call sites, not about what tidy enforces. How the rule modules apply a row is
//! code: an additive diff leaves that code as it is ([`super::class`]), and a diff that edits it
//! needs the reviewer app's approval, or a code owner's. Only the fields these checks compare,
//! and those that only document, are covered: a change to any other field of a row makes the
//! diff an edit ([`super::dialect::registry::unproven_rows`]). A table in a form this module
//! does not read is no verdict, never a pass.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::{fs, io};

use syn::{Expr, ExprArray, Lit};

use super::cuts::Cut;
use super::{Check, Finding, Reason, Step, Tools, Verdict, dialect};
use crate::tidy::lints::DylintLint;
use crate::tidy::nesting;

/// The rule registry, relative to the root.
pub const REGISTRY: &str = "xtask/src/tidy/registry.rs";

/// The lint library's root module, where lints are registered.
const LINT_LIBRARY: &str = "lints/src/lib.rs";

/// The rule-path modules whose `check_*` call sites must stay (the registry has none).
///
/// Their rule ids need cases. `workspace.rs` and `rules_doc.rs` call no `check_*` outside their
/// tests: their rules are called from `check_tree` in `tidy.rs`, which is core
/// (ADR-20261204-0428). `naming.rs` calls none either: `rust_source.rs` calls its `naming`.
pub const RULE_MODULES: [&str; 10] = [
    "xtask/src/tidy/docs.rs",
    "xtask/src/tidy/lints.rs",
    "xtask/src/tidy/manifest.rs",
    "xtask/src/tidy/naming.rs",
    "xtask/src/tidy/rules_doc.rs",
    "xtask/src/tidy/rust_source.rs",
    "xtask/src/tidy/style_guide.rs",
    "xtask/src/tidy/text.rs",
    "xtask/src/tidy/tokens.rs",
    "xtask/src/tidy/workspace.rs",
];

/// The scope of a ban that applies everywhere; any other scope is narrower.
const SCOPE_EVERYWHERE: &str = "Everywhere";

/// The scopes the judge knows. A ban in any other scope gives no verdict.
const SCOPES: [&str; 2] = [SCOPE_EVERYWHERE, "NamiCrates"];

/// One row of `PATH_BANS`, `MACRO_BANS` or `NAME_BANS`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ban {
    /// The id of the rule that reports a use of what is banned.
    pub identifier: String,
    /// What is banned: the path segment, the macro names, or the identifiers.
    pub banned: Vec<String>,
    /// The files or directories, relative to the root, where it is allowed.
    pub allowed: Vec<String>,
    /// The name of its `BanScope` variant; the judge knows only those in `SCOPES`.
    pub scope: String,
    /// The table it is a row of: `PATH_BANS`, `MACRO_BANS` or `NAME_BANS`.
    pub table: String,
}

/// The tables of tidy's registry, read as data from its source, so that the base's and the
/// head's can be compared.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Registry {
    /// `(id, kind)` of every row of `RULES`.
    pub rules: Vec<(String, String)>,
    /// The rows of `PATH_BANS`, `MACRO_BANS` and `NAME_BANS`.
    pub bans: Vec<Ban>,
}

impl Registry {
    /// Every rule id, from every table.
    #[must_use]
    pub fn ids(&self) -> BTreeSet<String> {
        let rules = self.rules.iter().map(|(rule_id, _)| rule_id.clone());
        rules.chain(self.bans.iter().map(|ban| ban.identifier.clone())).collect()
    }
}

/// Reads the registry's tables from its source.
///
/// # Errors
///
/// Returns what is unreadable: a file that does not parse, a missing table, a row that is not
/// written as a literal, or a row with neither or both of `id` and `identifier`.
pub fn parse_registry(text: &str) -> Result<Registry, String> {
    let file =
        nesting::parse_file(text).map_err(|error| format!("{REGISTRY} does not parse: {error}"))?;
    let mut registry = Registry::default();
    let mut tables = 0_u32;
    for item in &file.items {
        let syn::Item::Const(constant) = item else {
            continue;
        };
        let name = constant.ident.to_string();
        let parsed = match name.as_str() {
            "RULES" => rows(&constant.expr)?
                .into_iter()
                .map(rule_row)
                .collect::<Result<Vec<_>, _>>()
                .map(|rules| registry.rules = rules),
            "PATH_BANS" | "MACRO_BANS" | "NAME_BANS" => {
                let bans = rows(&constant.expr)?
                    .into_iter()
                    .map(|row| ban_row(row, &name))
                    .collect::<Result<Vec<_>, _>>()?;
                registry.bans.extend(bans);
                Ok(())
            }
            _ => continue,
        };
        parsed?;
        tables += 1;
    }
    if tables != 4 {
        return Err(format!(
            "{REGISTRY} must hold RULES, PATH_BANS, MACRO_BANS and NAME_BANS once each"
        ));
    }
    Ok(registry)
}

/// Parses `text` as a file whose spans index the text it returns: `text` with any shebang line
/// as spaces of the same byte length. Slice and lex that text by the spans, never `text`.
///
/// `syn::parse_file` strips a leading byte order mark or shebang line before it lexes, so its
/// spans count from after it. So it only finds the shebang line, which rustc ignores, and
/// [`nesting::parse_spanned`] parses the blanked text: it skips a byte order mark but counts
/// from the start of the text.
///
/// # Errors
///
/// The text does not parse.
pub fn parse_spanned(text: &str) -> Result<(String, syn::File), syn::Error> {
    let shebang = nesting::parse_file(text)?.shebang;
    let spanned = blank_shebang(text, shebang.as_deref());
    // `parse_file` leaves out a `#!` before a line comment that `syn` reads as an inner
    // attribute's start, which is not blanked, so this parse measures a level more and may
    // refuse a text that `parse_file` accepted.
    let file = nesting::parse_spanned(&spanned)?;
    assert_eq!(spanned.len(), text.len(), "the spanned text keeps every byte offset");
    Ok((spanned, file))
}

/// `text` with its `shebang` line, which `syn::parse_file` reported, as spaces of the same byte
/// length.
fn blank_shebang(text: &str, shebang: Option<&str>) -> String {
    let Some(line) = shebang else {
        return text.to_owned();
    };
    assert!(!line.contains('\n'), "a shebang is one line");
    let start = if text.starts_with('\u{feff}') { '\u{feff}'.len_utf8() } else { 0 };
    let (mark, rest) = text.split_at(start);
    let body = rest.strip_prefix(line).expect("the shebang line follows any byte order mark");
    let blanked = format!("{mark}{}{body}", " ".repeat(line.len()));
    assert_eq!(blanked.len(), text.len(), "blanking keeps every byte offset");
    blanked
}

/// The rows of a table of the registry; an error unless it is written as `&[..]`.
fn rows(expr: &Expr) -> Result<Vec<&Expr>, String> {
    let Expr::Reference(reference) = expr else {
        return Err(format!("a table in {REGISTRY} is not written as `&[..]`"));
    };
    let Expr::Array(ExprArray { elems, .. }) = &*reference.expr else {
        return Err(format!("a table in {REGISTRY} is not written as `&[..]`"));
    };
    Ok(elems.iter().collect())
}

/// The fields of a struct literal, by name.
fn fields(row: &Expr) -> Result<BTreeMap<String, &Expr>, String> {
    let Expr::Struct(literal) = row else {
        return Err(format!("a row in {REGISTRY} is not a struct literal"));
    };
    if literal.rest.is_some() {
        return Err(format!("a row in {REGISTRY} uses `..`"));
    }
    let mut found = BTreeMap::new();
    for field in &literal.fields {
        let syn::Member::Named(name) = &field.member else {
            return Err(format!("a row in {REGISTRY} has an unnamed field"));
        };
        let _replaced = found.insert(name.to_string(), &field.expr);
    }
    Ok(found)
}

/// The expression of the field `name` of a row, which every row must have.
fn field<'a>(fields: &BTreeMap<String, &'a Expr>, name: &str) -> Result<&'a Expr, String> {
    fields.get(name).copied().ok_or_else(|| format!("a row in {REGISTRY} has no `{name}`"))
}

/// The expression of a row's identifier field, `id` or `identifier`, which every row of
/// `RULES`, `PATH_BANS`, `MACRO_BANS` and `NAME_BANS` has once
/// ([`dialect::registry::IDENTIFIER_FIELDS`]).
fn identifier<'a>(fields: &BTreeMap<String, &'a Expr>) -> Result<&'a Expr, String> {
    let what = format!("a row in {REGISTRY}");
    dialect::registry::identifier_of(fields, &what).copied()
}

/// The value of a field written as a string literal.
fn string(expr: &Expr) -> Result<String, String> {
    if let Expr::Lit(literal) = expr
        && let Lit::Str(text) = &literal.lit
    {
        return Ok(text.value());
    }
    Err(format!("a field in {REGISTRY} is not a string literal"))
}

/// The value of a field written as `&[..]` of string literals.
fn strings(expr: &Expr) -> Result<Vec<String>, String> {
    rows(expr)?.into_iter().map(string).collect()
}

/// The variant of `expected` that a field names, written as `Enum::Variant` in full.
fn variant(expr: &Expr, expected: &str) -> Result<String, String> {
    let named = if let Expr::Path(path) = expr
        && path.qself.is_none()
    {
        dialect::registry::variant_of(&path.path)
    } else {
        None
    };
    match named {
        Some((name, variant)) if name == expected => Ok(variant),
        _ => Err(format!("a field in {REGISTRY} is not written as `{expected}::<variant>`")),
    }
}

/// Reads a row of the rule table into its id and the variant of its `RuleKind`.
fn rule_row(row: &Expr) -> Result<(String, String), String> {
    let fields = fields(row)?;
    let rule_id = identifier(&fields)?;
    Ok((string(rule_id)?, variant(field(&fields, "kind")?, "RuleKind")?))
}

/// Reads a row of the ban table `table`, `PATH_BANS`, `MACRO_BANS` or `NAME_BANS`: a path ban
/// bans its `segment`, the others their `names`.
fn ban_row(row: &Expr, table: &str) -> Result<Ban, String> {
    let fields = fields(row)?;
    let rule_id = string(identifier(&fields)?)?;
    let allowed = strings(field(&fields, "allowed")?)?;
    let scope = variant(field(&fields, "scope")?, "BanScope")
        .map_err(|problem| format!("ban `{rule_id}`: {problem}, with a scope the ratchet knows"))?;
    assert!(SCOPES.contains(&scope.as_str()), "the dialect knows only these scopes");
    let banned = if table == "PATH_BANS" {
        vec![string(field(&fields, "segment")?)?]
    } else {
        strings(field(&fields, "names")?)?
    };
    Ok(Ban { identifier: rule_id, banned, allowed, scope, table: table.to_owned() })
}

/// How a loosening that a finding names merges if it is meant, for the end of its message.
const ON_PURPOSE: &str = "a loosening on purpose needs its cut listed in a policy ADR and a code \
                          owner's approval of the head (ADR-20261222-1448, point 2)";

/// One finding for each base row that the head loosens: a rule that is gone or changed kind, a
/// ban that is gone, bans less, applies in a narrower scope, or is allowed in more places.
///
/// A ban that is looser in several ways gives a finding and a cut for each, so that no line
/// stands for a loosening it does not name. An id that is in no table of the head is the cut that
/// removes its rule.
#[must_use]
pub fn loosened_rows(base: &Registry, head: &Registry) -> Vec<Finding> {
    let mut findings = Vec::new();
    let head_ids = head.ids();
    let gone = |rule_id: &str, table: &str| {
        if head_ids.contains(rule_id) {
            Cut::of_rule(rule_id, format!("no row in {table}"))
        } else {
            Cut::removed_rule(rule_id)
        }
    };
    let mut report = |cut: Cut, message: String| {
        findings.push(Finding::new(REGISTRY, Check::RuleSet, message).with_cuts([cut]));
    };
    for (rule_id, kind) in &base.rules {
        match head.rules.iter().find(|(head_id, _)| head_id == rule_id) {
            None => report(
                gone(rule_id, "RULES"),
                format!(
                    "tidy rule `{rule_id}` is registered in the base and not in the head; \
                     {ON_PURPOSE}"
                ),
            ),
            Some((_, head_kind)) if head_kind != kind => report(
                Cut::of_rule(rule_id, format!("kind changed from {kind} to {head_kind}")),
                format!(
                    "tidy rule `{rule_id}` changes kind from {kind} to {head_kind}; \
                     {ON_PURPOSE}"
                ),
            ),
            Some(_) => {}
        }
    }
    for ban in &base.bans {
        let Some(head_ban) =
            head.bans.iter().find(|candidate| candidate.identifier == ban.identifier)
        else {
            report(
                gone(&ban.identifier, &ban.table),
                format!(
                    "ban `{}` is in the base and not in the head; {ON_PURPOSE}",
                    ban.identifier
                ),
            );
            continue;
        };
        for problem in ban_problems(ban, head_ban) {
            report(
                Cut::of_rule(&ban.identifier, &problem),
                format!("ban `{}` {problem}; {ON_PURPOSE}", ban.identifier),
            );
        }
    }
    findings
}

/// Everything that makes `head` looser than `base`: its table, its names, its scope and its
/// exceptions, each on its own.
fn ban_problems(base: &Ban, head: &Ban) -> Vec<String> {
    let mut problems = Vec::new();
    if head.table != base.table {
        problems.push(format!(
            "moved from {} to {}, which bans something else",
            base.table, head.table
        ));
    }
    let dropped: Vec<&String> =
        base.banned.iter().filter(|name| !head.banned.contains(name)).collect();
    if !dropped.is_empty() {
        problems.push(format!("no longer bans {dropped:?}"));
    }
    if head.scope != base.scope && head.scope != SCOPE_EVERYWHERE {
        problems.push(format!("narrows its scope from {} to {}", base.scope, head.scope));
    }
    let covered =
        |entry: &String| base.allowed.iter().any(|allowed| Path::new(entry).starts_with(allowed));
    let widened: Vec<&String> = head.allowed.iter().filter(|entry| !covered(entry)).collect();
    if !widened.is_empty() {
        problems.push(format!("is allowed in {widened:?} as well"));
    }
    assert!(problems.len() <= 4, "at most one problem a field");
    problems
}

/// The `check_*` call sites of one module, keyed as in [`dialect::rules`].
///
/// # Errors
///
/// No verdict: the module does not parse, or is outside the dialect.
pub fn check_calls(relative: &str, text: &str) -> Result<BTreeSet<(String, String)>, String> {
    dialect::rules::call_sites(relative, text)
}

/// Compares what the base reads from both trees, into `verdict`.
///
/// This is part of the step [`Step::RuleSet`]. It compares the registry, the `check_*` calls of
/// each rule module, and the lints declared and registered. Each reading holds its own files of the
/// head to the dialect, as [`dialect::check_head`] does for all of them, and fails alone: a file
/// that cannot be read, or that is outside the dialect, leaves out only the readings of that file,
/// and the others' findings are recorded. A head file that cannot be read so is a form the ratchet
/// refuses ([`Reason::Refused`]); a base file that cannot be read is missing evidence
/// ([`Reason::Evidence`]).
pub fn check(base: &Path, head: &Path, tools: &Tools<'_>, verdict: &mut Verdict) {
    let readings = [registry_findings(base, head)]
        .into_iter()
        .chain(RULE_MODULES.iter().map(|module| call_findings(base, head, module)))
        .chain([lint_findings(base, head)]);
    for reading in readings {
        let injected = verdict.inject(Step::RuleSet, tools, Ok::<_, String>(()));
        match (injected, reading) {
            (Err(reason), _) => verdict.fail(Step::RuleSet, reason),
            (Ok(()), Ok(findings)) => {
                for finding in findings {
                    verdict.record(finding);
                }
            }
            (Ok(()), Err((why, reason))) => verdict.fail_for(Step::RuleSet, why, reason),
        }
    }
}

/// What one reading of [`check`] found, or why it could not read: the kind and the reason.
type Reading = Result<Vec<Finding>, (Reason, String)>;

/// A failure to read the head as the dialect allows.
fn refused(reason: String) -> (Reason, String) {
    (Reason::Refused, reason)
}

/// A failure to read the base.
fn unread(reason: String) -> (Reason, String) {
    (Reason::Evidence, reason)
}

/// The registry's rows that the head loosens.
///
/// # Errors
///
/// No verdict: either registry is missing or does not parse, or the head's is outside the
/// dialect.
fn registry_findings(base: &Path, head: &Path) -> Reading {
    let read = |root: &Path| -> Result<String, String> {
        read_optional(root, REGISTRY)?.ok_or_else(|| format!("{REGISTRY} is missing"))
    };
    let head_text = read(head).map_err(refused)?;
    dialect::registry::check(&head_text).map_err(refused)?;
    let after = parse_registry(&head_text).map_err(refused)?;
    let before = read(base).and_then(|text| parse_registry(&text)).map_err(unread)?;
    Ok(loosened_rows(&before, &after))
}

/// The `check_*` calls of the rule module `module` that the base makes and the head does not.
///
/// # Errors
///
/// No verdict: the module cannot be read, or either side is outside the dialect.
fn call_findings(base: &Path, head: &Path, module: &str) -> Reading {
    let after = match read_optional(head, module).map_err(refused)? {
        Some(text) => check_calls(module, &text).map_err(refused)?,
        None => BTreeSet::new(),
    };
    let Some(base_text) = read_optional(base, module).map_err(unread)? else {
        return Ok(Vec::new());
    };
    let before = check_calls(module, &base_text).map_err(unread)?;
    let findings: Vec<Finding> = before
        .difference(&after)
        .map(|(function, call)| {
            let message = format!("`{function}` no longer calls `{call}(..)`; {ON_PURPOSE}");
            let cut = Cut::of_module(module, format!("{function} no longer calls {call}"));
            Finding::new(module, Check::RuleSet, message).with_cuts([cut])
        })
        .collect();
    assert!(findings.len() <= before.len(), "at most one finding per base call");
    Ok(findings)
}

/// Lints: every lint the base enforces is declared exactly once in the head, still enforced,
/// and still registered.
fn lint_findings(base: &Path, head: &Path) -> Reading {
    let before =
        dialect::lints::library(base).map_err(|problem| unread(format!("the base: {problem}")))?;
    let after = dialect::lints::library(head).map_err(refused)?;
    let mut findings = weakened_lints(&before.declarations, &after.declarations);
    for lint in before.registered.difference(&after.registered) {
        let message = format!(
            "dylint lint `{lint}` is registered in the base and not in the head; a lint that is \
             not registered never runs; {ON_PURPOSE}"
        );
        let cut = Cut::of_lint(lint, "not registered");
        findings.push(Finding::new(LINT_LIBRARY, Check::RuleSet, message).with_cuts([cut]));
    }
    Ok(findings)
}

/// One finding for each lint that the base enforces and the head does not declare exactly
/// once, or declares at a level that does not fail `just dylint`. A second declaration is a
/// mistake to fix, not a cut.
#[must_use]
pub fn weakened_lints(base: &[DylintLint], head: &[DylintLint]) -> Vec<Finding> {
    let mut findings = Vec::new();
    for lint in base.iter().filter(|lint| lint.is_enforced()) {
        let declarations: Vec<&DylintLint> =
            head.iter().filter(|candidate| candidate.name == lint.name).collect();
        let (problem, cut) = match declarations.as_slice() {
            [] => (
                format!("is not declared in the head; {ON_PURPOSE}"),
                Some(Cut::removed_lint(&lint.name)),
            ),
            [found] if !found.is_enforced() => (
                format!(
                    "is no longer `Deny` or `Forbid` in the head, and `just dylint` lets a \
                     warning pass; {ON_PURPOSE}"
                ),
                Some(Cut::of_lint(&lint.name, "no longer Deny or Forbid")),
            ),
            [_] => continue,
            many => {
                (format!("is declared {} times in the head; declare it once", many.len()), None)
            }
        };
        let message = format!("dylint lint `{}` is enforced in the base and {problem}", lint.name);
        findings.push(Finding::new(LINT_LIBRARY, Check::RuleSet, message).with_cuts(cut));
    }
    findings
}

/// The file at `relative` below `root`, or `None` if there is none. It must be a regular file
/// reached through no symbolic link, so that the judge reads what the compiler compiles.
///
/// # Errors
///
/// No verdict: a link anywhere on the path, something that is not a regular file, or a read
/// error.
pub fn read_optional(root: &Path, relative: &str) -> Result<Option<String>, String> {
    let mut path = root.to_path_buf();
    for part in Path::new(relative).components() {
        path.push(part);
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("cannot read {relative}: {error}")),
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(format!(
                    "{relative} goes through a symbolic link, which the judge never follows"
                ));
            }
            Ok(_) => {}
        }
    }
    if !fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file()) {
        return Err(format!("{relative} is not a regular file"));
    }
    fs::read_to_string(&path).map(Some).map_err(|error| format!("cannot read {relative}: {error}"))
}

/// The base's rules whose code sits in a rule path and that have no firing case in the base:
/// neither a firing fixture nor a workspace case (ADR-20261204-0428).
///
/// A rule's code sits in a rule path when its id is a string literal there, read from the module's
/// tokens outside its tests. Each needs a case before the ratchet can vouch for a change to it
/// (ADR-0022).
///
/// # Errors
///
/// Returns what is unreadable.
pub fn rules_without_cases(base: &Path, tree: &Path) -> Result<Vec<String>, String> {
    let registry_text = read_optional(base, REGISTRY)?.ok_or("the base has no rule registry")?;
    let registry = parse_registry(&registry_text)?;
    let mut uncovered = Vec::new();
    for module in RULE_MODULES {
        let Some(text) = read_optional(tree, module)? else {
            continue;
        };
        let literals = dialect::rules::literals(module, &text)?;
        for rule_id in registry.ids().into_iter().filter(|rule_id| literals.contains(rule_id)) {
            let fixture = base
                .join(super::corpus::FIXTURE_DIRECTORY)
                .join(format!("{rule_id}.fires.fixture"));
            if !fixture.is_file() && !super::workspace_cases::has_case(base, &rule_id)? {
                uncovered.push(format!("{rule_id} ({module})"));
            }
        }
    }
    Ok(uncovered)
}

/// The head's new rules that have no firing case in the head: neither a firing fixture nor a
/// workspace case.
///
/// A new rule is registered in the head and not in the base, and its code sits in a rule path of
/// the head. A new rule's case comes with the head, which the canonical new rule shows; without
/// one, nothing but the head's own tests would say that it fires.
///
/// # Errors
///
/// Returns what is unreadable, a symbolic link among it.
pub fn new_rules_without_cases(base: &Path, head: &Path) -> Result<Vec<String>, String> {
    let base_text = read_optional(base, REGISTRY)?.ok_or("the base has no rule registry")?;
    let Some(head_text) = read_optional(head, REGISTRY)? else {
        return Ok(Vec::new());
    };
    let known = parse_registry(&base_text)?.ids();
    let added: Vec<String> =
        parse_registry(&head_text)?.ids().difference(&known).cloned().collect();
    let mut uncovered = Vec::new();
    for module in RULE_MODULES {
        let Some(text) = read_optional(head, module)? else {
            continue;
        };
        let literals = dialect::rules::literals(module, &text)?;
        for rule_id in added.iter().filter(|rule_id| literals.contains(*rule_id)) {
            let fixture = format!("{}/{rule_id}.fires.fixture", super::corpus::FIXTURE_DIRECTORY);
            let has_case = super::workspace_cases::has_case(head, rule_id)?;
            if read_optional(head, &fixture)?.is_none() && !has_case {
                uncovered.push(format!("{rule_id} ({module})"));
            }
        }
    }
    Ok(uncovered)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;
    use std::os::unix;

    use super::{
        Ban, Registry, check_calls, loosened_rows, parse_registry, read_optional,
        rules_without_cases, weakened_lints,
    };
    use crate::ratchet;
    use crate::ratchet::canonical::TEXT_RULE;
    use crate::ratchet::{Verdict, class};
    use crate::tidy::lints::DylintLint;
    use crate::tidy::nesting;
    use crate::tidy::scratch::Scratch;

    // Goal: the judge reads a regular file, `None` for a missing one, and no verdict for a path
    // through a symbolic link, to a file or a directory, or for something that is not a file.
    #[test]
    fn the_judge_never_follows_a_link() {
        let scratch = Scratch::new("ratchet-read-optional");
        scratch.write("lints/src/lib.rs", "a");
        let root = scratch.root();
        assert_eq!(read_optional(root, "lints/src/lib.rs"), Ok(Some("a".to_owned())));
        assert_eq!(read_optional(root, "lints/src/gone.rs"), Ok(None));
        assert_eq!(read_optional(root, "gone/src/lib.rs"), Ok(None));
        unix::fs::symlink(root.join("lints/src/lib.rs"), root.join("lints/src/a.rs")).unwrap();
        unix::fs::symlink(root.join("lints"), root.join("linked")).unwrap();
        for linked in ["lints/src/a.rs", "linked/src/lib.rs"] {
            let error = read_optional(root, linked).unwrap_err();
            assert!(error.contains("symbolic link"), "{error}");
        }
        assert!(read_optional(root, "lints/src").unwrap_err().contains("not a regular file"));
        let below_a_file = read_optional(root, "lints/src/lib.rs/a.rs").unwrap_err();
        assert!(below_a_file.contains("cannot read"), "only a missing file is none");
    }

    /// The frozen copy of the registry ([`crate::ratchet::frozen`]).
    fn real_registry() -> String {
        ratchet::frozen(super::REGISTRY)
    }

    fn messages(base: &str, head: &str) -> Vec<String> {
        let findings =
            loosened_rows(&parse_registry(base).unwrap(), &parse_registry(head).unwrap());
        findings.into_iter().map(|finding| finding.message).collect()
    }

    // Goal: the real registry is read in full: every id its text spells out, and both bans
    // with their scope and allowed paths. The registry is the frozen copy, so the ids come from
    // its text, not from the compiled registry, which an additive diff grows.
    #[test]
    fn the_real_registry_is_read() {
        let text = real_registry();
        let registry = parse_registry(&text).unwrap();
        let spelled: BTreeSet<String> = text
            .lines()
            .filter_map(|line| line.trim().strip_prefix("identifier: \""))
            .map(|rest| rest.trim_end_matches("\",").to_owned())
            .collect();
        assert!(spelled.len() > 30, "the frozen registry holds every rule of its day");
        assert_eq!(registry.ids(), spelled);
        let libm = registry.bans.iter().find(|ban| ban.identifier == "direct-libm").unwrap();
        let ban = Ban {
            identifier: "direct-libm".to_owned(),
            banned: vec!["libm".to_owned()],
            allowed: vec!["crates/kernels/src/math.rs".to_owned()],
            scope: "Everywhere".to_owned(),
            table: "PATH_BANS".to_owned(),
        };
        assert_eq!(*libm, ban);
        let debug =
            registry.bans.iter().find(|row| row.identifier == "debug-assert-placement").unwrap();
        assert_eq!((debug.table.as_str(), debug.scope.as_str()), ("MACRO_BANS", "Everywhere"));
        assert!(
            registry
                .rules
                .iter()
                .any(|(rule_id, kind)| rule_id == "assertion-density" && kind == "Workspace")
        );
    }

    // Goal: a row's identifier field is read as `id` or as `identifier`, so the registry reads
    // the same rows either way and renaming the field loosens nothing; a row with both or with
    // neither is unreadable.
    #[test]
    fn rows_are_read_by_either_identifier_field() {
        let base = real_registry();
        let renamed = base.replace(" identifier: \"", " id: \"");
        assert!(renamed.contains("    id: \"direct-libm\","), "the rows are renamed");
        assert!(!renamed.contains(" identifier: \""), "no row keeps `identifier`");
        assert_eq!(parse_registry(&renamed), parse_registry(&base), "the same rows");
        assert_eq!(messages(&base, &renamed), Vec::<String>::new(), "nothing loosens");
        let row = "    identifier: \"direct-libm\",\n";
        let both = base.replacen(row, &format!("{row}    id: \"direct-libm\",\n"), 1);
        let twice = parse_registry(&both).unwrap_err();
        assert!(twice.contains("has both `id` and `identifier`"), "{twice}");
        let neither = parse_registry(&base.replacen(row, "", 1)).unwrap_err();
        assert!(neither.contains("has no id: neither `id` nor `identifier`"), "{neither}");
    }

    // Goal: a registry whose rows mix the spellings, some `id` and some `identifier`, reads the
    // same rows as either spelling throughout, for the rule-set reader and the row matcher alike.
    #[test]
    fn rows_that_mix_the_identifier_spellings_are_read() {
        let base = real_registry();
        let mixed = base.replacen(" identifier: \"", " id: \"", 5);
        assert!(mixed.contains(" identifier: \""), "some rows keep `identifier`");
        assert_eq!(mixed.matches(" id: \"").count(), 5, "five rows are renamed");
        let renamed = base.replace(" identifier: \"", " id: \"");
        assert_eq!(parse_registry(&mixed), parse_registry(&base), "the same rows as `identifier`");
        assert_eq!(messages(&base, &mixed), Vec::<String>::new(), "nothing loosens");
        let unproven = |base_text: &str, head_text: &str| {
            ratchet::dialect::registry::unproven_rows(base_text, head_text)
        };
        assert_eq!(unproven(&base, &mixed), Ok(Vec::new()), "from `identifier` to the mix");
        assert_eq!(unproven(&mixed, &renamed), Ok(Vec::new()), "from the mix to `id`");
    }

    // Goal: the review's exploits are findings: a narrowed scope, a wider allowed list, a ban
    // that bans less, a removed rule or ban, a changed kind. Unchanged rows, a narrower allowed
    // entry and a new row are not.
    #[test]
    fn loosened_rows_are_found() {
        let base = real_registry();
        assert_eq!(messages(&base, &base), Vec::<String>::new());
        let path_ban = "PathBan {\n    identifier: \"direct-libm\",\n    segment: \"libm\",";
        let as_macro = "MacroBan {\n    identifier: \"direct-libm\",\n    names: &[\"libm\"],";
        let emptied = base.replacen(
            "pub const PATH_BANS: &[PathBan] = &[",
            "pub const PATH_BANS: &[PathBan] = &[];\nconst UNUSED: &[PathBan] = &[",
            1,
        );
        let row = format!(
            "{as_macro}\n    allowed: &[\"crates/kernels/src/math.rs\"],\n    \
             scope: BanScope::Everywhere,\n    message: \"m\",\n}}, "
        );
        let table = "pub const MACRO_BANS: &[MacroBan] = &[";
        let moved = emptied.replace(table, &format!("{table}{row}"));
        assert!(base.contains(path_ban), "the fixture text of the probe");
        let found = messages(&base, &moved);
        assert!(
            found.iter().any(|message| message.contains("moved from PATH_BANS to MACRO_BANS")),
            "{found:?}"
        );
        let unknown = base.replacen("scope: BanScope::Everywhere", "scope: BanScope::Somewhere", 1);
        assert!(parse_registry(&unknown).unwrap_err().contains("a scope the ratchet knows"));
        let wider = base.replacen("scope: BanScope::Everywhere", "scope: BanScope::NamiCrates", 1);
        assert_eq!(
            messages(&wider, &base),
            Vec::<String>::new(),
            "NamiCrates to Everywhere widens"
        );
        let narrowed = base.replace("scope: BanScope::Everywhere", "scope: BanScope::NamiCrates");
        assert!(
            messages(&base, &narrowed)[0]
                .contains("narrows its scope from Everywhere to NamiCrates")
        );
        let allowed = base.replace(
            "allowed: &[\"crates/kernels\"]",
            "allowed: &[\"crates/kernels\", \"crates/solver\"]",
        );
        assert!(messages(&base, &allowed)[0].contains("is allowed in [\"crates/solver\"] as well"));
        let fewer = base.replace("names: &[\"debug_assert\", ", "names: &[");
        assert!(messages(&base, &fewer)[0].contains("no longer bans [\"debug_assert\"]"));
        let removed =
            base.replace("identifier: \"line-length\"", "identifier: \"line-length-renamed\"");
        assert!(
            messages(&base, &removed)[0]
                .contains("tidy rule `line-length` is registered in the base and not")
        );
        let kind = base.replacen("kind: RuleKind::Source", "kind: RuleKind::Workspace", 1);
        assert!(messages(&base, &kind)[0].contains("changes kind from Source to Workspace"));
        let tighter = base.replace(
            "allowed: &[\"crates/kernels\"]",
            "allowed: &[\"crates/kernels/src/reduce.rs\"]",
        );
        assert_eq!(messages(&base, &tighter), Vec::<String>::new(), "an exception narrowed");
        let gone = base.replace("allowed: &[\"crates/kernels/src/math.rs\"]", "allowed: &[]");
        assert_eq!(messages(&gone, &base).len(), 1, "an exception added back is a loosening");
    }

    // Goal: a ban that is looser in every field at once gives a finding and a cut for each
    // field: its table, a dropped name, its scope and a wider allowed list.
    #[test]
    fn every_loosened_field_of_a_ban_is_a_cut() {
        let ban = |table: &str, banned: &str, scope: &str, allowed: &str| Ban {
            identifier: "some-ban".to_owned(),
            banned: vec![banned.to_owned()],
            allowed: vec![allowed.to_owned()],
            scope: scope.to_owned(),
            table: table.to_owned(),
        };
        let registry = |row: Ban| Registry { rules: Vec::new(), bans: vec![row] };
        let base = registry(ban("PATH_BANS", "a", "Everywhere", "crates/base"));
        let head = registry(ban("NAME_BANS", "b", "NamiCrates", "crates/solver"));
        let findings = loosened_rows(&base, &head);
        let cuts: Vec<Vec<String>> = findings
            .iter()
            .map(|finding| finding.cuts.iter().map(ToString::to_string).collect())
            .collect();
        let expected = [
            ["tidy rule some-ban: moved from PATH_BANS to NAME_BANS, which bans something else"],
            ["tidy rule some-ban: no longer bans [\"a\"]"],
            ["tidy rule some-ban: narrows its scope from Everywhere to NamiCrates"],
            ["tidy rule some-ban: is allowed in [\"crates/solver\"] as well"],
        ];
        assert_eq!(cuts, expected, "a finding and a cut for each field");
        let way = "listed in a policy ADR";
        assert!(findings.iter().all(|finding| finding.message.contains(way)), "{findings:?}");
        assert_eq!(loosened_rows(&base, &base), [], "an unchanged ban");
    }

    // Goal: a row of `NAME_BANS` is read with its names, and each of its compared fields loosens
    // as a path ban's does: a removed id, a dropped name, a wider allowed list, a narrowed scope
    // and a move to or from `MACRO_BANS` are findings; a new name and a narrower allowed entry
    // are not.
    #[test]
    fn loosened_name_bans_are_found() {
        let base = real_registry();
        let registry = parse_registry(&base).unwrap();
        let cell = registry.bans.iter().find(|ban| ban.identifier == "shared-state-cell").unwrap();
        let ban = Ban {
            identifier: "shared-state-cell".to_owned(),
            banned: vec!["Cell".to_owned()],
            allowed: vec!["crates/alloc-guard".to_owned()],
            scope: "NamiCrates".to_owned(),
            table: "NAME_BANS".to_owned(),
        };
        assert_eq!(*cell, ban);
        let replaced = |from: &str, target: &str| {
            assert_eq!(base.matches(from).count(), 1, "the probe's anchor `{from}`");
            base.replacen(from, target, 1)
        };
        let removed = replaced("identifier: \"shared-state-cell\"", "identifier: \"cell-ban\"");
        let found = messages(&base, &removed);
        assert!(found[0].contains("ban `shared-state-cell` is in the base and not"), "{found:?}");
        let fewer = replaced("names: &[\"Arc\", ", "names: &[");
        assert!(messages(&base, &fewer)[0].contains("no longer bans [\"Arc\"]"));
        let allowed = "allowed: &[\"crates/alloc-guard\"]";
        let wider = replaced(allowed, "allowed: &[\"crates/alloc-guard\", \"crates/solver\"]");
        assert!(messages(&base, &wider)[0].contains("is allowed in [\"crates/solver\"] as well"));
        let cell_scope = "\"crates/alloc-guard\"],\n        scope: BanScope::NamiCrates,";
        let everywhere = replaced(cell_scope, &cell_scope.replace("NamiCrates", "Everywhere"));
        let narrowed = messages(&everywhere, &base);
        assert!(narrowed[0].contains("narrows its scope from Everywhere to NamiCrates"));
        let macros = "pub const MACRO_BANS: &[MacroBan] = &[";
        let as_macro = format!(
            "{macros}MacroBan {{ identifier: \"shared-state-cell\", names: &[\"Cell\"], allowed: \
             &[\"crates/alloc-guard\"], scope: BanScope::NamiCrates, message: \"m\" }}, "
        );
        let moved = removed.replacen(macros, &as_macro, 1);
        assert_ne!(moved, removed, "the probe's anchor `{macros}`");
        for (before, after, message) in [
            (&base, &moved, "moved from NAME_BANS to MACRO_BANS"),
            (&moved, &base, "moved from MACRO_BANS to NAME_BANS"),
        ] {
            let reported = messages(before, after);
            assert!(reported.iter().any(|text| text.contains(message)), "{reported:?}");
        }
        let more = replaced("names: &[\"Cell\"]", "names: &[\"Cell\", \"UnsafeCell\"]");
        let tighter = replaced(allowed, "allowed: &[\"crates/alloc-guard/src/lib.rs\"]");
        for probe in [&more, &tighter] {
            assert_eq!(messages(&base, probe), Vec::<String>::new(), "a tightened name ban");
        }
    }

    // Goal: a field names a variant of its own enum, and the rule-set check holds the head's
    // registry to the dialect: an attribute inside a table is no verdict. A change outside the
    // tables reads the same tables, so the rule-set check finds nothing, and the diff is an
    // edit, which the reviewer app or a code owner approves.
    #[test]
    fn the_registry_is_read_in_the_dialect() {
        let base = real_registry();
        let wrong_enum = base.replacen("kind: RuleKind::Source", "kind: BanScope::Everywhere", 1);
        assert!(parse_registry(&wrong_enum).unwrap_err().contains("`RuleKind::<variant>`"));
        let trees = Scratch::new("ratchet-source-dialect");
        let (base_root, head_root) = (trees.root().join("base"), trees.root().join("head"));
        trees.write(&format!("base/{}", super::REGISTRY), &base);
        let hidden = base.replacen("    Rule {", "    #[cfg(any())]\n    Rule {", 1);
        trees.write(&format!("head/{}", super::REGISTRY), &hidden);
        let checked = || {
            let mut verdict = Verdict::default();
            super::check(&base_root, &head_root, &ratchet::plain_tools(), &mut verdict);
            let settleable = verdict.is_settleable();
            (verdict.findings, verdict.failed, settleable)
        };
        let (found, failed, settleable) = checked();
        assert!(found.is_empty(), "{found:?}");
        assert_eq!(failed.len(), 1, "{failed:?}");
        assert!(failed[0].contains("outside the dialect"), "{failed:?}");
        assert!(settleable, "a head outside the dialect is a form the ratchet refuses");
        let narrowed =
            base.replace("self == Self::Everywhere || scope.is_nami()", "scope.is_nami()");
        trees.write(&format!("head/{}", super::REGISTRY), &narrowed);
        assert_eq!(checked(), (Vec::new(), Vec::new(), true));
        let paths = [super::REGISTRY.to_owned()];
        let class = class::classify(&base_root, &head_root, &paths).unwrap();
        assert!(class.edits[0].contains("`BanScope::includes` changed"), "{:?}", class.edits);
    }

    // Goal: a registry in another form is unreadable, never an empty table.
    #[test]
    fn unreadable_registries_are_errors() {
        assert!(parse_registry("fn a( {").is_err(), "does not parse");
        assert!(parse_registry("const RULES: &[Rule] = &[];").unwrap_err().contains("once each"));
        let without_names = "const RULES: &[Rule] = &[];\nconst PATH_BANS: &[PathBan] = &[];\n\
                             const MACRO_BANS: &[MacroBan] = &[];";
        let missing = parse_registry(without_names).unwrap_err();
        assert!(missing.contains("NAME_BANS once each"), "{missing}");
        let call = "const RULES: &[Rule] = &[source(\"a\", \"b\", \"c\")];\nconst PATH_BANS: \
                    &[PathBan] = &[];\nconst MACRO_BANS: &[MacroBan] = &[];";
        assert!(parse_registry(call).unwrap_err().contains("not a struct literal"));
        let computed = "const RULES: &[Rule] = &[];\nconst PATH_BANS: &[PathBan] = &[PathBan { \
                        id: ID, segment: \"a\", allowed: &[], scope: BanScope::Everywhere, \
                                           message: \"m\" }];\nconst MACRO_BANS: &[MacroBan] = \
                                                      &[];";
        assert!(parse_registry(computed).unwrap_err().contains("not a string literal"));
        let vector = "const RULES: &[Rule] = &[];\nconst PATH_BANS: &[PathBan] = BANS;\nconst \
                      MACRO_BANS: &[MacroBan] = &[];";
        assert!(parse_registry(vector).unwrap_err().contains("not written as `&[..]`"));
    }

    // Goal: `check_*` calls are found keyed by their enclosing function and their form, so
    // that a deleted call is seen, and a call redirected to a look-alike is not the same call.
    #[test]
    fn check_calls_are_found() {
        let text = "fn check_x() {}\nfn a() { check_x(); helper(); }\nstruct V;\nimpl V { fn \
                    check_y(&self, _: u8) {}\n fn b(&mut self) { self.check_y(1); } }";
        let found = check_calls("m.rs", text).unwrap();
        let pairs: Vec<(&str, &str)> =
            found.iter().map(|(f, c)| (f.as_str(), c.as_str())).collect();
        assert_eq!(pairs, [("V::b", "self.check_y"), ("a", "check_x")]);
        let real = ratchet::frozen("xtask/src/tidy/rust_source.rs");
        let calls = check_calls("rust_source.rs", &real).unwrap();
        let pair = ("Visitor::check_body".to_owned(), "self.check_float_equality".to_owned());
        assert!(calls.contains(&pair), "{calls:?}");
        let deleted = real.replace("self.check_float_equality(function);", "");
        assert!(!check_calls("rust_source.rs", &deleted).unwrap().contains(&pair));
    }

    fn lint(name: &str, level: &str) -> DylintLint {
        DylintLint { name: name.to_owned(), level: level.to_owned(), description: String::new() }
    }

    // Goal: an enforced base lint must stay declared once and enforced in the head; a decoy
    // second declaration is a finding; a warn-only base lint or a new head lint is free.
    #[test]
    fn weakened_lints_are_found() {
        let base = [lint("a", "Deny"), lint("b", "Deny"), lint("c", "Forbid"), lint("d", "Warn")];
        let head = [lint("a", "Deny"), lint("b", "Warn"), lint("e", "Deny")];
        let messages: Vec<String> =
            weakened_lints(&base, &head).into_iter().map(|finding| finding.message).collect();
        assert_eq!(messages.len(), 2, "{messages:?}");
        assert!(messages[0].contains("`b` is enforced in the base and is no longer `Deny`"));
        assert!(messages[1].contains("`c` is enforced in the base and is not declared"));
        let decoy = [lint("a", "Deny"), lint("a", "Warn")];
        assert!(
            weakened_lints(&[lint("a", "Deny")], &decoy)[0].message.contains("declared 2 times")
        );
        let kept = [lint("a", "Forbid"), lint("d", "Warn")];
        assert!(weakened_lints(&kept, &head).is_empty(), "a kept, d never enforced, e is new");
    }

    // Goal: every rule whose id appears in a rule-path module has a firing fixture, the
    // invariant that lets the ratchet vouch for a change to it (ADR-0022): the frozen `text.rs`
    // with the fixtures of its three rules has none uncovered, and a module that names a rule
    // with no fixture is reported. Frozen inputs, so that an additive change cannot break it.
    #[test]
    fn every_rule_in_a_rule_path_has_a_case() {
        let covered = Scratch::new("ratchet-covered");
        covered.write(super::REGISTRY, &real_registry());
        let text = "xtask/src/tidy/text.rs";
        covered.write(text, &ratchet::frozen(text));
        for rule_id in ["line-length", "debt-marker", "test-goal"] {
            let fixture = format!("xtask/fixtures/tidy/{rule_id}.fires.fixture");
            covered.write(&fixture, &ratchet::frozen(&fixture));
        }
        let none = rules_without_cases(covered.root(), covered.root()).unwrap();
        assert_eq!(none, Vec::<String>::new());
        let scratch = Scratch::new("ratchet-uncovered");
        scratch.write(super::REGISTRY, &real_registry());
        scratch.write(text, "const RULE: &str = \"assertion-density\";\n");
        let uncovered = rules_without_cases(scratch.root(), scratch.root()).unwrap();
        assert_eq!(uncovered, ["assertion-density (xtask/src/tidy/text.rs)"]);
    }

    // Goal: a new rule's case must come with the head. The canonical new rule with its fixtures
    // has none missing; without its firing fixture it is named unless a firing workspace case
    // stands in; and a head with no registry, or a rule of the base, is not this check's.
    #[test]
    fn a_new_rule_needs_its_case_in_the_head() {
        let diff = TEXT_RULE;
        let scratch = Scratch::new("ratchet-new-rule-case");
        scratch.write(&format!("base/{}", super::REGISTRY), &real_registry());
        let fires = "xtask/fixtures/tidy/trailing-space.fires.fixture";
        for (path, _, head) in diff.changes().unwrap() {
            scratch.write(&format!("head/{path}"), &head);
        }
        let (base, head) = (scratch.root().join("base"), scratch.root().join("head"));
        assert_eq!(super::new_rules_without_cases(&base, &head).unwrap(), Vec::<String>::new());
        fs::remove_file(head.join(fires)).unwrap();
        let missing = super::new_rules_without_cases(&base, &head).unwrap();
        assert_eq!(missing, ["trailing-space (xtask/src/tidy/text.rs)"]);
        // A firing workspace case stands in for the fixture; a passing one does not.
        let cases = "xtask/fixtures/workspace/trailing-space";
        scratch.write(&format!("head/{cases}/a.passes.fixture"), "==> x <==\n");
        let passing = super::new_rules_without_cases(&base, &head).unwrap();
        assert_eq!(passing, ["trailing-space (xtask/src/tidy/text.rs)"], "a passing case alone");
        scratch.write(&format!("head/{cases}/a.fires.fixture"), "==> x <==\n");
        let firing = super::new_rules_without_cases(&base, &head).unwrap();
        assert_eq!(firing, Vec::<String>::new(), "a firing workspace case");
        let unchanged = super::new_rules_without_cases(&base, &base).unwrap();
        assert_eq!(unchanged, Vec::<String>::new(), "no new rule");
        fs::remove_file(head.join(super::REGISTRY)).unwrap();
        assert_eq!(super::new_rules_without_cases(&base, &head).unwrap(), Vec::<String>::new());
    }

    /// A type of 600 nested generic arguments, `V<V<…u8…>>`: twice the depth at which `syn`'s
    /// parser overflows a test thread's 2 MiB stack.
    fn too_deep() -> String {
        format!("type T = {}u8{};\n", "V<".repeat(600), ">".repeat(600))
    }

    // Goal: a registry or a rule file nested too deep for `syn` is one that does not parse, an
    // error that names the depth, not a stack overflow that aborts the ratchet.
    #[test]
    fn a_file_too_deep_for_syn_does_not_parse() {
        let deep = too_deep();
        let registry = parse_registry(&deep).expect_err("the registry is refused");
        assert!(registry.starts_with("xtask/src/tidy/registry.rs does not parse: "), "{registry}");
        assert!(registry.contains("levels deep, more than the 512"), "{registry}");
        let Err(spanned) = super::parse_spanned(&deep) else {
            panic!("a file too deep for syn is refused");
        };
        assert!(spanned.to_string().contains("levels deep, more than the 512"), "{spanned}");
    }

    // Goal: a `#!` before a line comment, which `parse_file` leaves out of its measure but
    // `syn` reads as an attribute's start, so that it is not blanked, makes a text at the
    // limit one level too deep for the spanned parse: an error, not a panic.
    #[test]
    fn a_commented_shebang_at_the_limit_is_refused_by_the_spanned_parse() {
        let nested = format!("{}0{}", "(".repeat(251), ")".repeat(251));
        let text = format!("#! // c\n[allow(dead_code)]\nfn f() -> u8 {{ {nested} }}\n");
        assert!(nesting::parse_file(&text).is_ok(), "the measure leaves out `#!`");
        let Err(spanned) = super::parse_spanned(&text) else {
            panic!("the spanned parse measures the `#!` and refuses the text");
        };
        assert!(spanned.to_string().contains("levels deep, more than the 512"), "{spanned}");
    }
}
