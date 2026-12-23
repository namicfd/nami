//! Committed snapshots of what tidy reports on its own cases (ADR-20261204-1253).
//!
//! For every rule id, `xtask/fixtures/tidy/<id>.snapshot` holds, as plain data, the id's rows in
//! tidy's tables and what this tree's tidy reports on the id's two fixtures: at the fixture's
//! virtual path, and for a firing fixture at a fixed path in each of [`CLASS_DIRECTORIES`] where
//! it reports anything. A fixture whose check reads the tree (an ADR, the style guide, a crate's
//! manifest) is written `tree`: only the ratchet judges it, on a real tree (ADR-0022). One file
//! per id, so that two rule pull requests share a snapshot file only when they change what one
//! rule reports (ADR-20261201-1517).
//!
//! `cargo xtask ratchet snapshot` checks the committed files, and `--update` writes them. The
//! update refuses a change that loosens them ([`loosenings`]) unless `--loosen` is given; a
//! loosening still needs a policy ADR that lists it and the code owner's approval
//! ([`super::cuts`]). The unit test `the_committed_snapshots_are_current` runs the check, so
//! `just check` catches a stale snapshot, and `bazel test //xtask:unit_test` from cache. The
//! ratchet's judge reads the base's and the head's committed snapshots as data, and fails each
//! loosening ([`judge`], the step [`Step::Snapshot`]): so a snapshot written with `--loosen`
//! fails in CI unless its cuts are listed.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use super::corpus::{self, FIXTURE_DIRECTORY, Fixture};
use super::cuts::Cut;
use super::source::{self, Ban, Registry};
use super::{Check, Finding, Step, Tools, Verdict, plant};
use crate::tidy::registry::{self, MACRO_BANS, NAME_BANS, PATH_BANS, RULES};

/// The name ending of a snapshot file, whose stem is the rule id.
const SUFFIX: &str = ".snapshot";

/// The stem of the file that a firing case is checked at in each of [`CLASS_DIRECTORIES`].
const CLASS_STEM: &str = "snapshot";

/// One directory per class of paths that tidy's rules tell apart, each one that tidy's walk
/// reads: the code of each crate under `crates/`, the integration tests of those that have them,
/// and `lints`, `task-model` and `xtask`. `apps/` is left out, as the ratchet's scope classes
/// leave it out. The list is fixed, so that a snapshot does not depend on the tree; the ratchet's
/// placements cover the tree's own classes (ADR-0022, point 3).
const CLASS_DIRECTORIES: [&str; 11] = [
    "crates/alloc-guard/src",
    "crates/alloc-guard/tests",
    "crates/base/src",
    "crates/kernels/src",
    "crates/kernels/tests",
    "crates/reference/src",
    "crates/solver/src",
    "lints/src",
    "task-model/src",
    "xtask/src",
    "xtask/tests",
];

/// The command that writes the snapshots, which every message about a stale one names.
const UPDATE: &str = "cargo xtask ratchet snapshot --update";

/// The usage line, printed with an error about the command line.
const USAGE: &str = "usage: cargo xtask ratchet snapshot [--update [--loosen]]";

/// What tidy reports at one path: `(rule, line)` pairs.
type Pairs = BTreeSet<(String, u32)>;

/// Which of a rule's two fixtures a line is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Outcome {
    /// `<id>.fires.fixture`: what tidy reports there may only grow.
    Fires,
    /// `<id>.passes.fixture`: what tidy reports there stays as it is.
    Passes,
}

impl Outcome {
    /// The word that starts the outcome's lines in a snapshot file.
    fn word(self) -> &'static str {
        match self {
            Self::Fires => "fires",
            Self::Passes => "passes",
        }
    }

    /// The outcome that `word` names, if any.
    fn of_word(word: &str) -> Option<Self> {
        [Self::Fires, Self::Passes].into_iter().find(|outcome| outcome.word() == word)
    }
}

/// What one snapshot file says about its rule id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Snapshot {
    /// The variant of the id's `RuleKind` in `RULES`, if it has a row there.
    kind: Option<String>,
    /// The id's rows in `PATH_BANS`, `MACRO_BANS` and `NAME_BANS`.
    bans: Vec<Ban>,
    /// The virtual path of each fixture that does not read the tree.
    homes: BTreeMap<Outcome, String>,
    /// What tidy reports on each fixture, at each path it is checked at; its virtual path is
    /// [`HOME`], so that a fixture moved to another virtual path is compared with itself.
    cells: BTreeMap<(Outcome, String), Pairs>,
    /// The fixtures whose check reads the tree, which the snapshot leaves to the ratchet.
    tree: BTreeSet<Outcome>,
}

/// The path field of the cell at a fixture's own virtual path: a word that no class path is.
const HOME: &str = "home";

/// The snapshots of every rule id, keyed by id.
pub(crate) type Snapshots = BTreeMap<String, Snapshot>;

/// What the snapshots of the tree at `root` are: its fixtures checked by the tidy that runs here,
/// and the rows of the tables compiled into it.
///
/// # Errors
///
/// Returns what is wrong if the fixtures cannot be read.
pub(crate) fn generate(root: &Path) -> Result<Snapshots, String> {
    let fixtures = corpus::fixtures(root)?;
    let mut snapshots = Snapshots::new();
    for rule in RULES {
        snapshots.entry(rule.identifier.to_owned()).or_default().kind =
            Some(format!("{:?}", rule.kind));
    }
    let path_bans = PATH_BANS.iter().map(|ban| Ban {
        identifier: ban.identifier.to_owned(),
        banned: vec![ban.segment.to_owned()],
        allowed: ban.allowed.iter().map(|entry| (*entry).to_owned()).collect(),
        scope: format!("{:?}", ban.scope),
        table: "PATH_BANS".to_owned(),
    });
    let macro_bans = MACRO_BANS.iter().map(|ban| Ban {
        identifier: ban.identifier.to_owned(),
        banned: ban.names.iter().map(|name| (*name).to_owned()).collect(),
        allowed: ban.allowed.iter().map(|entry| (*entry).to_owned()).collect(),
        scope: format!("{:?}", ban.scope),
        table: "MACRO_BANS".to_owned(),
    });
    let name_bans = NAME_BANS.iter().map(|ban| Ban {
        identifier: ban.identifier.to_owned(),
        banned: ban.names.iter().map(|name| (*name).to_owned()).collect(),
        allowed: ban.allowed.iter().map(|entry| (*entry).to_owned()).collect(),
        scope: format!("{:?}", ban.scope),
        table: "NAME_BANS".to_owned(),
    });
    for ban in path_bans.chain(macro_bans).chain(name_bans) {
        snapshots.entry(ban.identifier.clone()).or_default().bans.push(ban);
    }
    let nowhere = absent_root(root);
    for fixture in &fixtures {
        record(&nowhere, fixture, snapshots.entry(fixture.identifier.clone()).or_default());
    }
    let ids: BTreeSet<String> = registry::rule_ids()
        .map(str::to_owned)
        .chain(fixtures.iter().map(|fixture| fixture.identifier.clone()))
        .collect();
    assert!(snapshots.keys().eq(ids.iter()), "one snapshot a rule and a case");
    assert!(snapshots.keys().all(|rule_id| is_word(rule_id)), "rule ids are single words");
    Ok(snapshots)
}

/// The root that the snapshot's checks run against: a directory that does not exist, so that a
/// check that reads the tree fails, and its case is written `tree`, instead of depending on the
/// tree that the snapshot is made in.
pub(crate) fn absent_root(root: &Path) -> PathBuf {
    let nowhere = root.join(FIXTURE_DIRECTORY).join(".no-tree");
    assert!(!nowhere.exists(), "{} must not exist", nowhere.display());
    assert_eq!(nowhere.is_absolute(), root.is_absolute(), "the root keeps its form");
    nowhere
}

/// Records into `snapshot` what tidy reports on `fixture`: at its virtual path, and for a firing
/// one at each class path where it reports anything; or `tree` if its check reads the tree.
fn record(nowhere: &Path, fixture: &Fixture, snapshot: &mut Snapshot) {
    let outcome = if fixture.fires { Outcome::Fires } else { Outcome::Passes };
    let Some(at_home) = plant::reports_at(nowhere, &fixture.virtual_path, &fixture.text) else {
        let _new = snapshot.tree.insert(outcome);
        return;
    };
    let _old_home = snapshot.homes.insert(outcome, path_text(&fixture.virtual_path));
    let _old = snapshot.cells.insert((outcome, HOME.to_owned()), at_home);
    if !fixture.fires {
        return;
    }
    for path in class_paths(&fixture.virtual_path) {
        let reported = plant::reports_at(nowhere, &path, &fixture.text);
        if let Some(pairs) = reported.filter(|pairs| !pairs.is_empty()) {
            let _class_cell = snapshot.cells.insert((outcome, path_text(&path)), pairs);
        }
    }
    assert!(
        snapshot.cells.contains_key(&(outcome, HOME.to_owned())),
        "a case that does not read the tree has a line at its own path"
    );
}

/// The fixed path in each of [`CLASS_DIRECTORIES`] that a firing case at `virtual_path` is also
/// checked at: [`CLASS_STEM`] with the case's kind, the name from its first dot. A kind without a
/// dot, such as `justfile`, is a name of its own and gets none.
fn class_paths(virtual_path: &Path) -> Vec<PathBuf> {
    let name = virtual_path.file_name().map_or_default(|name| name.to_string_lossy());
    let kind = plant::suffix(&name).to_owned();
    if !kind.starts_with('.') {
        return Vec::new();
    }
    let paths: Vec<PathBuf> = CLASS_DIRECTORIES
        .iter()
        .map(|directory| Path::new(directory).join(format!("{CLASS_STEM}{kind}")))
        .filter(|path| path != virtual_path)
        .collect();
    assert!(
        CLASS_DIRECTORIES.is_sorted_by(|left, right| left < right),
        "distinct class directories"
    );
    paths
}

/// `path` as a snapshot writes it: plain text without whitespace.
fn path_text(path: &Path) -> String {
    let text = path.to_string_lossy().into_owned();
    assert!(is_word(&text), "a snapshot path is one word: {text}");
    assert_ne!(text, HOME, "no path is the word that names a fixture's own path");
    text
}

/// True for a non-empty text without whitespace, which a snapshot line can hold as one field.
fn is_word(text: &str) -> bool {
    !text.is_empty() && !text.chars().any(char::is_whitespace)
}

/// The list as one field: its items joined by commas, or `-` when it is empty.
fn list_field(items: &[String]) -> String {
    assert!(
        items.iter().all(|item| is_word(item) && !item.contains(',') && item != "-"),
        "every item fits a field: {items:?}"
    );
    if items.is_empty() { "-".to_owned() } else { items.join(",") }
}

/// The items of a field written by [`list_field`].
fn list_items(field: &str) -> Vec<String> {
    if field == "-" { Vec::new() } else { field.split(',').map(str::to_owned).collect() }
}

/// The text of the snapshot file of `rule_id`.
fn render(rule_id: &str, snapshot: &Snapshot) -> String {
    assert!(is_word(rule_id), "a rule id is one word: {rule_id}");
    let mut text = format!(
        "# What tidy reports on the cases of `{rule_id}`, and its table rows. Written by\n\
         # `{UPDATE}` (ADR-20261204-1253); do not edit it by hand.\n"
    );
    let mut line = |words: &[&str]| {
        assert!(words.iter().all(|word| is_word(word)), "every field is one word: {words:?}");
        text.push_str(&words.join(" "));
        text.push('\n');
    };
    if let Some(kind) = &snapshot.kind {
        line(&["rule", kind]);
    }
    for ban in &snapshot.bans {
        let banned = format!("banned={}", list_field(&ban.banned));
        let allowed = format!("allowed={}", list_field(&ban.allowed));
        line(&["ban", &ban.table, &ban.scope, &banned, &allowed]);
    }
    for outcome in &snapshot.tree {
        line(&[outcome.word(), "tree"]);
    }
    for (outcome, path) in &snapshot.homes {
        line(&[HOME, outcome.word(), path]);
    }
    for ((outcome, path), pairs) in &snapshot.cells {
        if pairs.is_empty() {
            line(&[outcome.word(), path, "-"]);
        }
        for (rule, number) in pairs {
            line(&[outcome.word(), path, rule, &number.to_string()]);
        }
    }
    text
}

/// Reads the snapshot file of `rule_id` back, as [`render`] writes it.
///
/// # Errors
///
/// Returns the first line that is not in the form [`render`] writes.
fn parse(rule_id: &str, text: &str) -> Result<Snapshot, String> {
    let mut snapshot = Snapshot::default();
    for (index, line) in text.lines().enumerate().filter(|(_, line)| !line.starts_with('#')) {
        let words: Vec<&str> = line.split(' ').collect();
        let named = words.first().and_then(|word| Outcome::of_word(word));
        // A doubled space or a tab would make an empty or broken path field: an error, since
        // the judge parses the head's files too.
        if named.is_some() && !words.get(1).is_some_and(|path| is_word(path)) {
            return Err(format!("line {}: `{line}` has no path of one word", index + 1));
        }
        match (words.as_slice(), named) {
            (["rule", kind], _) => snapshot.kind = Some((*kind).to_owned()),
            (["ban", table, scope, banned_field, allowed_field], _) => {
                let (Some(banned), Some(allowed)) =
                    (banned_field.strip_prefix("banned="), allowed_field.strip_prefix("allowed="))
                else {
                    return Err(format!("line {}: a ban without its lists", index + 1));
                };
                snapshot.bans.push(Ban {
                    identifier: rule_id.to_owned(),
                    banned: list_items(banned),
                    allowed: list_items(allowed),
                    scope: (*scope).to_owned(),
                    table: (*table).to_owned(),
                });
            }
            ([HOME, word, path], None) if Outcome::of_word(word).is_some() => {
                let outcome = Outcome::of_word(word).expect("the guard found the outcome");
                let _old = snapshot.homes.insert(outcome, (*path).to_owned());
            }
            ([_, "tree"], Some(outcome)) => {
                let _new = snapshot.tree.insert(outcome);
            }
            ([_, path, "-"], Some(outcome)) => {
                let _cell = snapshot.cells.entry((outcome, (*path).to_owned())).or_default();
            }
            ([_, path, rule, digits], Some(outcome)) => {
                let number: u32 = digits
                    .parse()
                    .map_err(|_| format!("line {}: `{digits}` is not a line number", index + 1))?;
                let cell = snapshot.cells.entry((outcome, (*path).to_owned())).or_default();
                let _new = cell.insert(((*rule).to_owned(), number));
            }
            _ => return Err(format!("line {}: `{line}` is not a snapshot line", index + 1)),
        }
    }
    assert!(snapshot.cells.keys().all(|(_, path)| is_word(path)), "every path is one word");
    Ok(snapshot)
}

/// The registry rows that `snapshots` record, for [`source::loosened_rows`].
fn registry_of(snapshots: &Snapshots) -> Registry {
    let rules = snapshots.iter().filter_map(|(rule_id, snapshot)| {
        snapshot.kind.clone().map(|kind| (rule_id.clone(), kind))
    });
    let registry = Registry {
        rules: rules.collect(),
        bans: snapshots.values().flat_map(|snapshot| snapshot.bans.clone()).collect(),
    };
    assert!(
        registry.ids().iter().all(|rule_id| snapshots.contains_key(rule_id)),
        "rows of known ids"
    );
    registry
}

/// One way in which a snapshot loosens another: its message, and the cuts it shows, which are
/// none if it also reports something new on a passing case.
type Loosening = (String, Vec<Cut>);

/// The messages of [`cuts_between`].
#[must_use]
pub(crate) fn loosenings(base: &Snapshots, head: &Snapshots) -> Vec<String> {
    cuts_between(base, head).into_iter().map(|(message, _)| message).collect()
}

/// Every way in which `head` loosens `base`, one message each: a table row as the ratchet's
/// rule-set check judges it ([`source::loosened_rows`]); a pair that a firing case no longer
/// reports at a path; a passing case that reports anything else at a path; a case that the
/// snapshot left to the ratchet and that is gone, or, if it fires, no longer reports its own rule
/// at its own path. An id missing from `head` loosens everything that `base` records for it.
/// What `head` adds loosens nothing.
///
/// The cells of an id missing from `head` are lost with its snapshot, not because the rules they
/// name report less, so each is a cut of that id: the ratchet's corpus still plants its firing
/// case. The corpus does not look for what a passing case no longer reports, so that is a cut of
/// the rule that reported it. A missing id does not say that the rule is removed, which only the
/// registry does ([`Cut::in_snapshots`]).
fn cuts_between(base: &Snapshots, head: &Snapshots) -> Vec<Loosening> {
    let rows = source::loosened_rows(&registry_of(base), &registry_of(head));
    let mut found: Vec<Loosening> = Vec::new();
    for finding in rows {
        found.push((finding.message, finding.cuts.into_iter().map(Cut::in_snapshots).collect()));
    }
    let empty = Snapshot::default();
    for (rule_id, before) in base {
        let cells = cell_loosenings(rule_id, before, head.get(rule_id).unwrap_or(&empty));
        if head.contains_key(rule_id) {
            found.extend(cells);
        } else {
            let gone = Cut::removed_rule(rule_id).in_snapshots();
            let cuts = with_passing_pairs(&gone, rule_id, before);
            found.extend(cells.into_iter().map(|(message, _)| (message, cuts.clone())));
        }
    }
    assert!(found.iter().all(|(message, _)| !message.is_empty()), "every loosening says what");
    found
}

/// The ways in which the cases of `rule_id` in `after` loosen those in `before`
/// ([`cuts_between`]).
fn cell_loosenings(rule_id: &str, before: &Snapshot, after: &Snapshot) -> Vec<Loosening> {
    let mut found = Vec::new();
    for outcome in &before.tree {
        let at_home = after.cells.get(&(*outcome, HOME.to_owned()));
        if after.tree.contains(outcome) {
            continue;
        }
        match (outcome, at_home) {
            (_, None) => {
                let word = outcome.word();
                let cut = Cut::of_rule(rule_id, format!("its {word} case is gone"));
                found.push((format!("the {word} case of `{rule_id}` is gone"), vec![cut]));
            }
            (Outcome::Fires, Some(pairs)) if !pairs.iter().any(|(rule, _)| rule == rule_id) => {
                let message = format!(
                    "the firing case of `{rule_id}` was left to the ratchet and now does not \
                     report `{rule_id}` at its own path"
                );
                found.push((message, vec![Cut::of_rule(rule_id, "not reported at its own path")]));
            }
            (Outcome::Fires | Outcome::Passes, Some(_)) => {}
        }
    }
    let nothing = Pairs::new();
    let gone = Cut::of_rule(rule_id, "its passes case is gone");
    for ((outcome, path), pairs) in &before.cells {
        let now = after.cells.get(&(*outcome, path.clone()));
        match outcome {
            Outcome::Fires => {
                let reported = now.unwrap_or(&nothing);
                let missing: Pairs = pairs.difference(reported).cloned().collect();
                if !missing.is_empty() {
                    let listed = pairs_text(&missing);
                    let message = format!(
                        "the firing case of `{rule_id}` at {path} no longer reports {listed}"
                    );
                    found.push((message, lost_pairs(&missing, *outcome, rule_id, path)));
                }
            }
            Outcome::Passes if now != Some(pairs) => {
                let (was, now_text) =
                    (pairs_text(pairs), now.map_or("no line".to_owned(), pairs_text));
                let message = format!(
                    "the passing case of `{rule_id}` at {path} reported {was} and now {now_text}"
                );
                let cuts = match now {
                    None => with_passing_pairs(&gone, rule_id, before),
                    Some(reported) if reported.is_subset(pairs) => {
                        let missing: Pairs = pairs.difference(reported).cloned().collect();
                        lost_pairs(&missing, *outcome, rule_id, path)
                    }
                    Some(_) => Vec::new(),
                };
                found.push((message, cuts));
            }
            Outcome::Passes => {}
        }
    }
    assert!(found.len() <= before.tree.len() + before.cells.len(), "at most one a case");
    found
}

/// The cut `gone`, by which the passing case of `rule_id` in `before` is lost, and a cut for each
/// pair that this case reported, of the rule that reported it.
fn with_passing_pairs(gone: &Cut, rule_id: &str, before: &Snapshot) -> Vec<Cut> {
    let mut cuts = vec![gone.clone()];
    for ((outcome, path), pairs) in &before.cells {
        if *outcome == Outcome::Passes && !pairs.is_empty() {
            cuts.extend(lost_pairs(pairs, *outcome, rule_id, path));
        }
    }
    assert!(!cuts.is_empty(), "the lost case is a cut");
    cuts
}

/// The cuts that the pairs `missing` from the case `outcome` of `rule_id` at `path` show, each of
/// the rule that no longer reports it.
fn lost_pairs(missing: &Pairs, outcome: Outcome, rule_id: &str, path: &str) -> Vec<Cut> {
    assert!(!missing.is_empty(), "a lost pair is a loosening");
    let site = format!("the {} case of {rule_id} at {path}", outcome.word());
    let cut = |(rule, line): &(String, u32)| {
        Cut::of_rule(rule, format!("not in the snapshot of {site}, line {line}"))
    };
    missing.iter().map(cut).collect()
}

/// `pairs` as `rule:line`, comma-separated, or `nothing`.
fn pairs_text(pairs: &Pairs) -> String {
    if pairs.is_empty() {
        return "nothing".to_owned();
    }
    let texts: Vec<String> = pairs.iter().map(|(rule, line)| format!("{rule}:{line}")).collect();
    texts.join(", ")
}

/// The committed snapshot files of the tree at `root`: file name to text.
///
/// # Errors
///
/// Returns what is wrong if the fixture directory or a snapshot file cannot be read, or a
/// snapshot file names no rule (`.snapshot`).
fn committed(root: &Path) -> Result<BTreeMap<String, String>, String> {
    let directory = root.join(FIXTURE_DIRECTORY);
    let entries = fs::read_dir(&directory)
        .map_err(|error| format!("cannot read {FIXTURE_DIRECTORY}: {error}"))?;
    let mut files = BTreeMap::new();
    for listed in entries {
        let entry = listed.map_err(|error| format!("cannot read {FIXTURE_DIRECTORY}: {error}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == SUFFIX {
            return Err(format!("{FIXTURE_DIRECTORY}/{name} names no rule"));
        }
        if name.ends_with(SUFFIX) {
            let text = fs::read_to_string(entry.path())
                .map_err(|error| format!("cannot read {FIXTURE_DIRECTORY}/{name}: {error}"))?;
            let _old = files.insert(name, text);
        }
    }
    assert!(files.keys().all(|name| name.len() > SUFFIX.len()), "every snapshot names its rule");
    Ok(files)
}

/// The snapshots that the committed files `files` hold, keyed by id, and for each file that
/// cannot be parsed, a message that says so: whether it loosens anything is not known.
fn parsed(files: &BTreeMap<String, String>) -> (Snapshots, Vec<String>) {
    let mut snapshots = Snapshots::new();
    let mut unread = Vec::new();
    for (name, text) in files {
        let rule_id = name.strip_suffix(SUFFIX).expect("a committed snapshot ends in the suffix");
        match parse(rule_id, text) {
            Ok(snapshot) => drop(snapshots.insert(rule_id.to_owned(), snapshot)),
            Err(problem) => unread.push(format!(
                "{FIXTURE_DIRECTORY}/{name} cannot be read ({problem}), so whether this loosens \
                 it is not known"
            )),
        }
    }
    assert_eq!(snapshots.len() + unread.len(), files.len(), "each file is read or named");
    (snapshots, unread)
}

/// The step [`Step::Snapshot`] (ADR-20261204-1253, point 6): reads the base's committed
/// snapshots from its own checkout and the head's from the head, as data, and records each way
/// in which the head's loosen the base's ([`loosenings`]) as a finding. A head file that cannot
/// be parsed is one finding, and its id is left out of the comparison. It runs no head code:
/// that the head's snapshots are what the head's tidy reports is shown by the head's own
/// `the_committed_snapshots_are_current` in its `ci` run. A base whose snapshots cannot be read
/// is missing evidence.
pub(super) fn judge(base: &Path, head: &Path, tools: &Tools<'_>, verdict: &mut Verdict) {
    verdict.enter(Step::Snapshot);
    verdict.reach(Step::Snapshot, tools);
    verdict.ran(Check::Snapshot);
    let read_base = committed(base).map(|files| parsed(&files));
    let mut before = match verdict.inject(Step::Snapshot, tools, read_base) {
        Ok((snapshots, unread)) if unread.is_empty() => snapshots,
        Ok((_, unread)) => {
            return verdict.fail(Step::Snapshot, format!("base: {}", unread.join("; ")));
        }
        Err(reason) => return verdict.fail(Step::Snapshot, format!("base: {reason}")),
    };
    let (after, unread) = match verdict.inject(Step::Snapshot, tools, committed(head)) {
        Ok(files) => {
            let (after, unread) = parsed(&files);
            // A head file that cannot be parsed is its own finding, not the loss of every case
            // and row it held: its id is left out of the comparison.
            let ids = files.keys().filter_map(|name| name.strip_suffix(SUFFIX));
            for rule_id in ids.filter(|rule_id| !after.contains_key(*rule_id)) {
                drop(before.remove(rule_id));
            }
            (after, unread)
        }
        Err(reason) => return verdict.fail(Step::Snapshot, format!("head: {reason}")),
    };
    let found_before = verdict.findings.len();
    let loosened = cuts_between(&before, &after);
    let count = unread.len() + loosened.len();
    for problem in unread {
        let message = format!("{problem}; write it again with `{UPDATE}`");
        verdict.record(Finding::new(FIXTURE_DIRECTORY, Check::Snapshot, message));
    }
    for (loosening, cuts) in loosened {
        let message = format!(
            "the head's snapshot loosens the base's: {loosening}; make the rule report what it \
             did and run `{UPDATE}`, or, for a deliberate loosening, list its cuts in a policy \
             ADR, which a code owner approves (ADR-20261204-1253, ADR-20261222-1448)"
        );
        let finding = Finding::new(FIXTURE_DIRECTORY, Check::Snapshot, message);
        verdict.record(finding.with_cuts(cuts));
    }
    let own = verdict.findings.iter().skip(found_before);
    let recorded = own.filter(|finding| finding.check == Check::Snapshot).count();
    assert_eq!(recorded, count, "one finding for each unread head file and each loosening");
}

/// What [`sync`] does with the snapshots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Compare only.
    Check,
    /// Write the fresh snapshots, unless they loosen the committed ones.
    Update,
    /// Write the fresh snapshots, loosenings included.
    UpdateLoosening,
}

/// What [`sync`] found and did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SyncReport {
    /// The snapshot files that differ from fresh ones, are missing or have no rule.
    pub stale: Vec<String>,
    /// How the fresh snapshots loosen the committed ones ([`loosenings`]).
    pub loosenings: Vec<String>,
    /// Whether the fresh snapshots were written.
    pub written: bool,
}

/// Compares the committed snapshots of the tree at `root` with fresh ones from the tidy that
/// runs here and, as `mode` says, writes the fresh ones and removes those of ids that are gone.
/// [`Mode::Update`] writes nothing when the fresh ones loosen the committed ones.
///
/// # Errors
///
/// Returns what failed: the fixtures cannot be read, or a snapshot cannot be read or written.
pub(crate) fn sync(root: &Path, mode: Mode) -> Result<SyncReport, String> {
    let fresh = generate(root)?;
    let files: BTreeMap<String, String> = fresh
        .iter()
        .map(|(rule_id, snapshot)| (format!("{rule_id}{SUFFIX}"), render(rule_id, snapshot)))
        .collect();
    let old = committed(root)?;
    let names: BTreeSet<&String> = files.keys().chain(old.keys()).collect();
    let stale: Vec<String> =
        names.into_iter().filter(|name| files.get(*name) != old.get(*name)).cloned().collect();
    let (base, unread) = parsed(&old);
    let mut report = SyncReport { stale, loosenings: unread, ..SyncReport::default() };
    report.loosenings.extend(loosenings(&base, &fresh));
    let allowed = mode == Mode::UpdateLoosening || report.loosenings.is_empty();
    if mode != Mode::Check && allowed && !report.stale.is_empty() {
        write(root, &files, &old)?;
        report.written = true;
    }
    assert!(
        report.stale.is_sorted_by(|first, second| first < second),
        "stale files are sorted, once"
    );
    Ok(report)
}

/// Writes `files` into the fixture directory of `root`, and removes the files of `old` that
/// `files` does not hold.
fn write(
    root: &Path,
    files: &BTreeMap<String, String>,
    old: &BTreeMap<String, String>,
) -> Result<(), String> {
    let directory = root.join(FIXTURE_DIRECTORY);
    for (name, text) in files.iter().filter(|(name, text)| old.get(*name) != Some(*text)) {
        fs::write(directory.join(name), text)
            .map_err(|error| format!("cannot write {FIXTURE_DIRECTORY}/{name}: {error}"))?;
    }
    for name in old.keys().filter(|name| !files.contains_key(*name)) {
        fs::remove_file(directory.join(name))
            .map_err(|error| format!("cannot remove {FIXTURE_DIRECTORY}/{name}: {error}"))?;
    }
    assert!(files.keys().all(|name| directory.join(name).is_file()), "every file is written");
    Ok(())
}

/// `cargo xtask ratchet snapshot [--update [--loosen]]`: checks or writes the snapshots.
///
/// Exits 0 when they are current or were written, 1 when they are stale or an update would
/// loosen them, and 2 when the command line is wrong or something cannot be read or written.
pub fn run(options: &[&str]) -> ExitCode {
    ExitCode::from(status(options, &crate::workspace_root()))
}

/// What [`run`] does on the tree at `root`, which tests choose: prints its messages and returns
/// its exit code.
fn status(options: &[&str], root: &Path) -> u8 {
    let mode = match options {
        [] => Mode::Check,
        ["--update"] => Mode::Update,
        ["--update", "--loosen"] | ["--loosen", "--update"] => Mode::UpdateLoosening,
        _ => {
            eprintln!("{USAGE}");
            return 2;
        }
    };
    match sync(root, mode) {
        Ok(report) => {
            let lines = messages(mode, &report);
            for line in &lines {
                eprintln!("{line}");
            }
            exit_code(&lines, &report)
        }
        Err(problem) => {
            eprintln!("ratchet snapshot: {problem}");
            2
        }
    }
}

/// The exit code of [`run`] after a sync that printed `lines` about `report`: 0 when there is
/// nothing to say or the fresh snapshots were written, else 1.
fn exit_code(lines: &[String], report: &SyncReport) -> u8 {
    assert_eq!(lines.is_empty(), report.stale.is_empty(), "only a stale snapshot is reported");
    assert!(!report.written || !report.stale.is_empty(), "only a stale snapshot is written");
    u8::from(!lines.is_empty() && !report.written)
}

/// What to print about `report`: for a check, one line per stale file; in every mode, one line
/// per loosening, saying how to fix it; for an update, one line on what it wrote.
fn messages(mode: Mode, report: &SyncReport) -> Vec<String> {
    if report.stale.is_empty() {
        return Vec::new();
    }
    let mut lines = Vec::new();
    if mode == Mode::Check {
        lines.extend(report.stale.iter().map(|name| {
            format!(
                "{FIXTURE_DIRECTORY}/{name}: error[snapshot]: does not match what tidy reports; \
                 run `{UPDATE}` (ADR-20261204-1253)"
            )
        }));
    }
    let (level, advice) = match mode {
        Mode::UpdateLoosening if report.written => ("warning", "written with `--loosen`"),
        Mode::Check | Mode::Update | Mode::UpdateLoosening => (
            "error",
            "an update refuses it; if the loosening is deliberate, it needs `--loosen`, a \
             policy ADR that lists the cuts, which the ratchet's summary prints, and a code \
             owner's approval (ADR-20261222-1448, point 2)",
        ),
    };
    lines.extend(
        report
            .loosenings
            .iter()
            .map(|loosening| format!("{level}[snapshot]: {loosening}; {advice}")),
    );
    match (report.written, mode) {
        (true, _) => {
            lines.push(format!("ratchet snapshot: wrote {} file(s)", report.stale.len()));
        }
        (false, Mode::Update | Mode::UpdateLoosening) => {
            lines.push(
                "ratchet snapshot: the update loosens the snapshots; it wrote nothing".into(),
            );
        }
        (false, Mode::Check) => {}
    }
    assert!(!lines.is_empty(), "a stale snapshot is always reported");
    lines
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::Path;
    use std::process::ExitCode;

    use super::{
        Mode, Outcome, Pairs, SUFFIX, Snapshots, SyncReport, cuts_between, exit_code, generate,
        is_word, loosenings, messages, parse, render, run, status, sync,
    };
    use crate::ratchet::corpus::FIXTURE_DIRECTORY;
    use crate::ratchet::cuts::Cut;
    use crate::tidy;
    use crate::tidy::scratch::Scratch;

    // Goal: the committed snapshots are what this tree's tidy reports on its fixtures, with
    // this tree's table rows; a stale one fails here, in `just check` and in Bazel's unit test.
    #[test]
    fn the_committed_snapshots_are_current() {
        let report = sync(&crate::workspace_root(), Mode::Check).expect("the snapshots read");
        assert!(!report.written, "a check writes nothing");
        assert!(
            report.stale.is_empty(),
            "stale snapshots {:?}, loosening {:?}; run `cargo xtask ratchet snapshot --update`",
            report.stale,
            report.loosenings
        );
        assert!(
            report.loosenings.is_empty(),
            "stale snapshots {:?}, loosening {:?}; run `cargo xtask ratchet snapshot --update`",
            report.stale,
            report.loosenings
        );
    }

    // Goal: a word is a non-empty text without whitespace.
    #[test]
    fn a_word_is_non_empty_without_whitespace() {
        assert!(is_word("a"), "one letter is a word");
        assert!(!is_word(""), "the empty text is no word");
        assert!(!is_word("a b"), "a text with a space is no word");
    }

    /// A report on one stale file, `a.snapshot`, with `loosenings`, not written.
    fn stale(loosenings: &[&str]) -> SyncReport {
        SyncReport {
            stale: vec![format!("a{SUFFIX}")],
            loosenings: loosenings.iter().map(|loosening| (*loosening).to_owned()).collect(),
            written: false,
        }
    }

    // Goal: nothing stale says nothing; a check names each stale file; a loosening is an error
    // unless `--loosen` wrote it, when it is a warning; an update says what it wrote, or that it
    // wrote nothing.
    #[test]
    fn messages_say_what_is_stale_and_what_was_written() {
        assert_eq!(messages(Mode::Check, &SyncReport::default()), Vec::<String>::new());
        let line = format!(
            "{FIXTURE_DIRECTORY}/a{SUFFIX}: error[snapshot]: does not match what tidy reports; \
             run `cargo xtask ratchet snapshot --update` (ADR-20261204-1253)"
        );
        assert_eq!(messages(Mode::Check, &stale(&[])), [line]);
        let written =
            messages(Mode::UpdateLoosening, &SyncReport { written: true, ..stale(&["x"]) });
        assert_eq!(written.len(), 2, "{written:?}");
        assert_eq!(written[0], "warning[snapshot]: x; written with `--loosen`", "{written:?}");
        assert_eq!(written[1], "ratchet snapshot: wrote 1 file(s)", "{written:?}");
        let refused = messages(Mode::UpdateLoosening, &stale(&["x"]));
        assert_eq!(refused.len(), 2, "{refused:?}");
        assert!(refused[0].starts_with("error[snapshot]: x; an update refuses it"), "{refused:?}");
        assert_eq!(
            refused[1], "ratchet snapshot: the update loosens the snapshots; it wrote nothing",
            "{refused:?}"
        );
    }

    // Goal: the snapshot command exits 0 when it has nothing to say or wrote the fresh
    // snapshots, and 1 when it reports what it did not write.
    #[test]
    fn the_exit_code_is_1_only_for_what_was_not_written() {
        assert_eq!(exit_code(&[], &SyncReport::default()), 0, "nothing stale");
        let lines = ["a line".to_owned()];
        assert_eq!(exit_code(&lines, &SyncReport { written: true, ..stale(&[]) }), 0, "written");
        assert_eq!(exit_code(&lines, &stale(&[])), 1, "not written");
    }

    // Goal: the command checks this checkout's snapshots, which are current, and rejects an
    // option it does not know.
    #[test]
    fn the_command_checks_this_checkout() {
        assert_eq!(run(&[]), ExitCode::SUCCESS, "the committed snapshots are current");
        assert_eq!(run(&["--fast"]), ExitCode::from(2), "an unknown option");
    }

    /// Copies this checkout's fixture directory, snapshots included, into `scratch`.
    fn copy_fixtures(scratch: &Scratch) {
        let source = crate::workspace_root().join(FIXTURE_DIRECTORY);
        for entry in fs::read_dir(&source).expect("the fixtures list") {
            let name = entry.expect("an entry").file_name().to_string_lossy().into_owned();
            let text = fs::read_to_string(source.join(&name)).expect("a fixture reads");
            scratch.write(&format!("{FIXTURE_DIRECTORY}/{name}"), &text);
        }
    }

    // Goal: a wrong command line, or a tree whose fixtures cannot be read, exits 2; a check of a
    // stale tree, loosened or tightened, writes nothing and exits 1, and so does an update that
    // refuses a loosening; `--loosen` in either order writes it and exits 0, as does an update
    // that only tightens; a current tree exits 0.
    #[test]
    fn the_exit_status_follows_the_options_and_the_tree() {
        let scratch = Scratch::new("snapshot-status");
        assert_eq!(status(&["--loosen"], scratch.root()), 2, "`--loosen` without `--update`");
        assert_eq!(status(&["--update", "--fast"], scratch.root()), 2, "an unknown option");
        assert_eq!(status(&[], scratch.root()), 2, "no fixtures to read");
        copy_fixtures(&scratch);
        assert_eq!(status(&[], scratch.root()), 0, "a current tree");
        let file = scratch.root().join(FIXTURE_DIRECTORY).join(format!("unbounded-loop{SUFFIX}"));
        let current = fs::read_to_string(&file).expect("the snapshot reads");
        let claimed = format!("{current}fires home claimed 9\n");
        for loosen in [["--update", "--loosen"], ["--loosen", "--update"]] {
            fs::write(&file, &claimed).expect("the scratch tree is writable");
            assert_eq!(status(&[], scratch.root()), 1, "a check of a stale tree");
            assert_eq!(status(&["--update"], scratch.root()), 1, "a refused loosening");
            assert_eq!(fs::read_to_string(&file).unwrap_or_default(), claimed, "not written");
            assert_eq!(status(&loosen, scratch.root()), 0, "{loosen:?} writes the loosening");
            assert_eq!(fs::read_to_string(&file).unwrap_or_default(), current, "written");
        }
        let pair = "fires home unbounded-loop 6\n";
        assert!(current.contains(pair), "{current}");
        let short = current.replacen(pair, "", 1);
        fs::write(&file, &short).expect("the scratch tree is writable");
        assert_eq!(status(&[], scratch.root()), 1, "a check of a tree that an update tightens");
        assert_eq!(fs::read_to_string(&file).unwrap_or_default(), short, "a check writes nothing");
        assert_eq!(status(&["--update"], scratch.root()), 0, "a tightening is written");
        assert_eq!(fs::read_to_string(&file).unwrap_or_default(), current, "written");
    }

    // Goal: a snapshot file reads back as what it was written from, for every rule.
    #[test]
    fn snapshots_round_trip() {
        let snapshots = generate(&crate::workspace_root()).expect("the fixtures read");
        assert!(snapshots.len() > 30, "every rule has a snapshot");
        for (rule_id, snapshot) in &snapshots {
            let text = render(rule_id, snapshot);
            assert_eq!(
                &parse(rule_id, &text).expect("a written snapshot reads"),
                snapshot,
                "{text}"
            );
        }
        assert!(parse("a", "rule Source\nfires a.rs x y\n").is_err(), "a line number is a number");
        assert!(parse("a", "fires\n").is_err(), "a line names its path");
        assert!(parse("a", "ban PATH_BANS Everywhere libm -\n").is_err(), "a ban names its lists");
    }

    // Goal: a case is checked at its own path and, if it fires, at the class paths where it
    // reports anything, each a path that tidy's walk reads; a case whose check reads the tree is
    // left to the ratchet.
    #[test]
    fn cases_are_checked_at_fixed_paths() {
        let root = crate::workspace_root();
        for directory in super::CLASS_DIRECTORIES {
            let path = Path::new(directory).join("snapshot.rs");
            assert!(tidy::is_walked(&root, &path), "tidy's walk reads {directory}");
        }
        let snapshots = generate(&root).expect("the fixtures read");
        let libm = &snapshots["direct-libm"];
        let home = (Outcome::Fires, super::HOME.to_owned());
        assert!(libm.cells.contains_key(&home), "{libm:?}");
        assert_eq!(libm.homes[&Outcome::Fires], "crates/kernels/src/example.rs", "{libm:?}");
        let tooling = (Outcome::Fires, "xtask/src/snapshot.rs".to_owned());
        assert!(libm.cells[&tooling].iter().any(|(rule, _)| rule == "direct-libm"), "{libm:?}");
        assert_eq!(libm.bans.len(), 1, "its path ban");
        let adr = &snapshots["adr-number"];
        assert!(adr.tree.contains(&Outcome::Fires), "{adr:?}");
        assert!(adr.cells.is_empty(), "{adr:?}");
        let passing = &snapshots["unbounded-loop"];
        assert_eq!(
            passing.cells.keys().filter(|(outcome, _)| *outcome == Outcome::Passes).count(),
            1,
            "a passing case is checked at its own path only"
        );
    }

    /// The generated snapshots of this tree, changed by `change`, and the loosenings found from
    /// the unchanged ones to the changed ones.
    fn loosened(change: impl FnOnce(&mut Snapshots)) -> Vec<String> {
        let base = generate(&crate::workspace_root()).expect("the fixtures read");
        let mut head = base.clone();
        change(&mut head);
        loosenings(&base, &head)
    }

    // Goal: what only adds, and a fixture moved to another virtual path, is no loosening; a lost
    // pair, a changed passing case, a lost case left to the ratchet, a lost id and a widened ban
    // are, each said in its message.
    #[test]
    fn loosenings_are_found() {
        let grown = loosened(|head| {
            let snapshot = head.get_mut("unbounded-loop").expect("the rule");
            let _moved = snapshot.homes.insert(Outcome::Fires, "crates/base/src/x.rs".to_owned());
            let cell = snapshot.cells.values_mut();
            let _new = cell.into_iter().next().expect("a cell").insert(("extra".to_owned(), 1));
            let _absent = head.insert("new-rule".to_owned(), super::Snapshot::default());
        });
        assert!(grown.is_empty(), "{grown:?}");
        let lost = loosened(|head| {
            let snapshot = head.get_mut("unbounded-loop").expect("the rule");
            let home = (Outcome::Fires, super::HOME.to_owned());
            snapshot.cells.get_mut(&home).expect("its firing case").clear();
        });
        assert_eq!(lost.len(), 1, "{lost:?}");
        assert!(lost[0].contains("no longer reports unbounded-loop:"), "{lost:?}");
        let changed = loosened(|head| {
            let snapshot = head.get_mut("unbounded-loop").expect("the rule");
            let home = (Outcome::Passes, super::HOME.to_owned());
            let _new = snapshot
                .cells
                .get_mut(&home)
                .expect("its passing case")
                .insert(("x".to_owned(), 2));
        });
        assert_eq!(changed.len(), 1, "{changed:?}");
        assert!(changed[0].contains("now x:2"), "{changed:?}");
        let gone = loosened(|head| drop(head.remove("adr-number")));
        assert!(gone.iter().any(|message| message.contains("fires case of `adr-number` is gone")));
        let row = "`adr-number` is registered in the base and not in the head";
        assert!(gone.iter().any(|message| message.contains(row)), "its row: {gone:?}");
        let widened = loosened(|head| {
            let ban = &mut head.get_mut("direct-libm").expect("the ban").bans[0];
            ban.allowed.push("crates/solver".to_owned());
        });
        assert_eq!(widened.len(), 1, "{widened:?}");
        assert!(widened[0].contains("as well"), "{widened:?}");
    }

    // Goal: a snapshot that is gone is the cut that the snapshots lack its rule, never that the
    // rule is removed, and a passing case that is gone with it or alone also cuts each other rule
    // that it reported.
    #[test]
    fn a_lost_snapshot_is_no_removal() {
        let mut base = generate(&crate::workspace_root()).expect("the fixtures read");
        let home = (Outcome::Passes, super::HOME.to_owned());
        let rule = base.get_mut("unbounded-loop").expect("the rule");
        let _new = rule.cells.get_mut(&home).expect("its case").insert(("other".to_owned(), 2));
        let lines = |head: &Snapshots| -> BTreeSet<String> {
            cuts_between(&base, head)
                .iter()
                .flat_map(|(_, cuts)| cuts)
                .map(Cut::to_string)
                .collect()
        };
        let other = "tidy rule other: not in the snapshot of the passes case of unbounded-loop at \
                     home, line 2";
        let mut head = base.clone();
        let _lost = head.remove("unbounded-loop");
        let unrecorded = "tidy rule unbounded-loop: not in the snapshots";
        assert_eq!(lines(&head), BTreeSet::from([other, unrecorded].map(str::to_owned)));
        head.clone_from(&base);
        let _passing = head.get_mut("unbounded-loop").expect("the rule").cells.remove(&home);
        let gone = "tidy rule unbounded-loop: its passes case is gone";
        assert_eq!(lines(&head), BTreeSet::from([other, gone].map(str::to_owned)));
    }

    // Goal: a firing case left to the ratchet may become a case at its own path that reports its
    // rule; one that reports nothing there, or only another rule, is a loosening.
    #[test]
    fn a_tree_case_keeps_its_rule() {
        let at_home = |reported: &[(&str, u32)]| {
            let pairs: Pairs =
                reported.iter().map(|&(rule, line)| (rule.to_owned(), line)).collect();
            loosened(move |head| {
                let snapshot = head.get_mut("adr-number").expect("the rule");
                assert!(snapshot.tree.remove(&Outcome::Fires), "its firing case reads the tree");
                let home = (Outcome::Fires, super::HOME.to_owned());
                let _cell = snapshot.cells.insert(home, pairs);
            })
        };
        let kept = at_home(&[("adr-number", 3)]);
        assert!(kept.is_empty(), "its own rule at its own path: {kept:?}");
        for silent in [at_home(&[]), at_home(&[("unbounded-loop", 3)])] {
            assert_eq!(silent.len(), 1, "{silent:?}");
            assert!(silent[0].contains("does not report `adr-number`"), "{silent:?}");
        }
    }

    // Goal: an update writes fresh snapshots and removes those of ids that are gone, but refuses a
    // loosening unless told to; a check only reports.
    #[test]
    fn an_update_refuses_a_loosening() {
        let scratch = Scratch::new("snapshot-update");
        copy_fixtures(&scratch);
        let file = scratch.root().join(FIXTURE_DIRECTORY).join(format!("unbounded-loop{SUFFIX}"));
        let current = fs::read_to_string(&file).expect("the snapshot reads");
        let claimed = format!("{current}fires home claimed 9\n");
        fs::write(&file, &claimed).expect("the scratch tree is writable");
        let orphan = scratch.root().join(FIXTURE_DIRECTORY).join(format!("gone{SUFFIX}"));
        fs::write(&orphan, "rule Source\n").expect("the scratch tree is writable");
        let checked = sync(scratch.root(), Mode::Check).expect("the check runs");
        assert_eq!(checked.stale, [format!("gone{SUFFIX}"), format!("unbounded-loop{SUFFIX}")]);
        assert_eq!(checked.loosenings.len(), 2, "{:?}", checked.loosenings);
        let refused = sync(scratch.root(), Mode::Update).expect("the update runs");
        assert!(!refused.written);
        assert_eq!(fs::read_to_string(&file).unwrap_or_default(), claimed);
        let written = sync(scratch.root(), Mode::UpdateLoosening).expect("the update runs");
        assert!(written.written);
        assert_eq!(fs::read_to_string(&file).unwrap_or_default(), current);
        assert!(!orphan.exists(), "the orphan is removed");
        let again = sync(scratch.root(), Mode::Update).expect("the update runs");
        assert!(again.stale.is_empty(), "{again:?}");
        assert!(!again.written, "{again:?}");
        let pair = "fires home unbounded-loop 6\n";
        assert!(current.contains(pair), "{current}");
        fs::write(&file, current.replacen(pair, "", 1)).expect("the scratch tree is writable");
        let grown = sync(scratch.root(), Mode::Update).expect("the update runs");
        assert!(grown.loosenings.is_empty(), "a pair more is no loosening");
        assert!(grown.written, "the grown snapshot is written");
        assert_eq!(fs::read_to_string(&file).unwrap_or_default(), current, "written");
    }
}
