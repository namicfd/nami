//! The tidy corpus, and the tidy half of the end-to-end check.
//!
//! Every fixture under the base's `xtask/fixtures/tidy/` is a case written down. For each one
//! the base's tidy, which is the code running here, says what it reports: the `(rule, line)`
//! pairs. The head's tidy then runs as a separate program on the same text, planted at the
//! fixture's virtual path in a scratch copy of the head tree:
//!
//! - **corpus:** `tidy --file` on the planted file must report every pair that the base reports on
//!   a firing fixture, and nothing that the base does not report on a passing one;
//! - **end to end:** `tidy --root` on the whole scratch tree must report every pair of a firing
//!   fixture at the planted path. This catches a head whose walk no longer reaches the file.
//!
//! Each case is planted at its virtual path and at paths drawn per run from the head tree
//! (`plant`). The head's tools run in one job ([`observe`]); the base judges what they printed
//! in another, reading its fixtures from its own checkout ([`judge`]).
//!
//! Many plantings share one scratch copy, never two at one path, firing ones with firing ones
//! and passing ones with passing ones, and `tidy --root` runs once per copy of firing
//! plantings, so that no passing planting is in the tree then; a planting whose check reads the
//! tree gets a copy of its own ([`copies`], ADR-20261204-1253, point 5). Each run records the
//! plantings of its copy, and the judge judges each planting on its copy's runs. Nothing else
//! guards a shared copy: a source rule is decided from one file, and a copy that makes a case
//! report something else is a finding.
//!
//! The head may change or delete its own copy of a fixture; the base's cases still hold.

use std::collections::BTreeSet;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::atomic;
use std::sync::atomic::AtomicUsize;
use std::thread::Builder;
use std::{fs, io, panic, thread};

use super::cuts::Cut;
use super::escapes::without_escapes;
use super::observations::{Covered, Observations, Run};
use super::plant::{self, Case, Ground, Rng};
use super::tree::{Scratch, is_plain_relative};
use super::{Check, Compared, Finding, NO_OBSERVATIONS, Readied, Step, Verdict};
use crate::tidy;

/// Where the tidy fixtures live, relative to the root.
pub(crate) const FIXTURE_DIRECTORY: &str = "xtask/fixtures/tidy";

/// The name ending of a firing fixture.
const FIRES_SUFFIX: &str = ".fires.fixture";
/// The name ending of a passing fixture.
const PASSES_SUFFIX: &str = ".passes.fixture";

/// The exit code of `tidy --file` for a file that breaks a rule (`tidy::cli::EXIT_VIOLATIONS`).
const EXIT_FILE_VIOLATIONS: i32 = 2;

/// The exit code of `tidy --root` for a tree that breaks a rule.
const EXIT_TREE_VIOLATIONS: i32 = 1;

/// Lines of a failing tool's output that a finding quotes.
const QUOTED_LINES: usize = 8;

/// A tidy fixture of the base, read from [`FIXTURE_DIRECTORY`], which must still hold through
/// the head's tidy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Fixture {
    /// The id of the rule it tests, from its file name.
    pub identifier: String,
    /// True for `<id>.fires.fixture`, false for `<id>.passes.fixture`.
    pub fires: bool,
    /// Its path below the base root, for the findings.
    pub file: String,
    /// The path that its first line names, which decides the rules that apply.
    pub virtual_path: PathBuf,
    /// Its text, first line included.
    pub text: String,
}

/// One violation that a tidy run printed, as `path:line: error[<rule>]: message`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Report {
    /// The path, relative to the tree's root.
    pub path: String,
    /// The line, or 0 for the whole file.
    pub line: u32,
    /// The id of the rule that fired, as printed in `error[<rule>]`.
    pub rule: String,
}

/// Every fixture of the base, sorted by file name.
///
/// # Errors
///
/// Returns what is wrong if the directory or a fixture cannot be read, or if a fixture's first
/// line does not name a plain relative path.
pub(crate) fn fixtures(base: &Path) -> Result<Vec<Fixture>, String> {
    let directory = base.join(FIXTURE_DIRECTORY);
    let entries = fs::read_dir(&directory)
        .map_err(|error| format!("cannot read the base's {FIXTURE_DIRECTORY}: {error}"))?;
    let mut names: Vec<String> = Vec::new();
    for listed in entries {
        let entry = listed.map_err(|error| format!("cannot read {FIXTURE_DIRECTORY}: {error}"))?;
        names.push(entry.file_name().to_string_lossy().into_owned());
    }
    names.sort();
    let mut found = Vec::new();
    for name in names {
        let (rule_id, fires) = if let Some(rule_id) = name.strip_suffix(FIRES_SUFFIX) {
            (rule_id, true)
        } else if let Some(rule_id) = name.strip_suffix(PASSES_SUFFIX) {
            (rule_id, false)
        } else {
            continue;
        };
        let file = format!("{FIXTURE_DIRECTORY}/{name}");
        let text = fs::read_to_string(base.join(&file))
            .map_err(|error| format!("cannot read the base's {file}: {error}"))?;
        let first_line = text.lines().next().unwrap_or_default();
        let virtual_path = tidy::fixture_virtual_path(first_line)
            .filter(|path| is_plain_relative(path))
            .ok_or_else(|| format!("the base's {file} names no plain relative path"))?;
        found.push(Fixture { identifier: rule_id.to_owned(), fires, file, virtual_path, text });
    }
    assert!(
        found.iter().all(|fixture| !fixture.identifier.is_empty()),
        "every fixture names a rule"
    );
    Ok(found)
}

/// Reads the violations a tidy run printed, in color or not. Lines in another form are skipped.
#[must_use]
pub(crate) fn parse_reports(text: &str) -> Vec<Report> {
    let plain = without_escapes(text);
    let mut reports = Vec::new();
    for line in plain.lines() {
        let Some((location, rest)) = line.split_once(": error[") else {
            continue;
        };
        let Some((rule, _message)) = rest.split_once("]: ") else {
            continue;
        };
        let Some((path, digits)) = location.rsplit_once(':') else {
            continue;
        };
        if let Ok(number) = digits.parse::<u32>() {
            reports.push(Report { path: path.to_owned(), line: number, rule: rule.to_owned() });
        }
    }
    reports
}

/// One case to plant: a base fixture, the path it goes to, and its text there, whose
/// `// path:` header is disguised.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Planting {
    /// The fixture's index in [`fixtures`].
    pub fixture: usize,
    /// Where it goes, relative to the tree.
    pub placement: PathBuf,
    /// The fixture's text with its `// path:` header disguised.
    pub text: String,
    /// True if the check reads the tree ([`reads_the_tree`]) at the fixture's own path or at
    /// this placement, so that the planting gets a copy of the tree of its own.
    pub alone: bool,
}

/// Where every base fixture goes on `ground`, the head tree: its virtual path and paths drawn
/// from `rng`, each with a disguised header. The observer plants these; the judge draws them
/// again from the same seed and requires a run of each.
///
/// # Errors
///
/// Returns what failed if a base fixture is broken.
pub(crate) fn plan(
    ground: &Ground<'_>,
    fixtures: &[Fixture],
    rng: &mut Rng,
) -> Result<Vec<Planting>, String> {
    let mut plantings = Vec::new();
    for (index, fixture) in fixtures.iter().enumerate() {
        let text = plant::disguise(&fixture.text, rng);
        let expected = base_reports(ground.base, fixture, &text)?;
        let case = Case { virtual_path: &fixture.virtual_path, text: &text, expected: &expected };
        let mut placements = plant::placements(ground, &case, rng);
        if fixture.fires {
            let more = plant::scope_placements(ground, &case, rng);
            let new: Vec<PathBuf> =
                more.into_iter().filter(|path| !placements.contains(path)).collect();
            placements.extend(new);
        }
        let at_home = reads_the_tree(ground.base, &fixture.virtual_path, &fixture.text);
        plantings.extend(placements.into_iter().map(|placement| {
            let alone = at_home || reads_the_tree(ground.base, &placement, &text);
            Planting { fixture: index, placement, text: text.clone(), alone }
        }));
    }
    assert!(
        plantings.iter().all(|planting| is_plain_relative(&planting.placement)),
        "every case is planted inside the tree"
    );
    Ok(plantings)
}

/// True if the check of `text` at `relative` reads the tree (an ADR, the style guide, a crate's
/// manifest): the base's tidy cannot check it against a root that does not exist, which is how
/// a snapshot writes a case `tree` (ADR-20261204-1253, points 1 and 5). Other planted files
/// could change what such a check reports, so a planting whose check reads the tree, at its
/// fixture's own path or at its placement, gets a copy of the tree of its own.
fn reads_the_tree(base: &Path, relative: &Path, text: &str) -> bool {
    let nowhere = super::snapshot::absent_root(base);
    plant::reports_at(&nowhere, relative, text).is_none()
}

/// The copies of the head tree that `plantings` of `fixtures` go in, each the indices of its
/// plantings in their order (ADR-20261204-1253, point 5). A planting that is
/// [`Planting::alone`] gets a copy of its own. Every other goes in the first shared copy of its
/// kind where no planting [`clashes`] with it, or else in a new one: firing plantings share
/// copies with firing ones only, and passing plantings with passing ones, so that a passing
/// planting is never in the tree when `tidy --root` runs. So there are about as many shared
/// copies of each kind as plantings at its busiest path.
fn copies(plantings: &[Planting], fixtures: &[Fixture]) -> Vec<Vec<usize>> {
    let placement = |index: &usize| plantings.get(*index).map(|planting| &planting.placement);
    let fires = |planting: &Planting| {
        fixtures.get(planting.fixture).expect("a planting names a fixture").fires
    };
    // Each copy with its kind: `None` for a planting alone, else whether its plantings fire.
    let mut filling: Vec<(Vec<usize>, Option<bool>)> = Vec::new();
    for (index, planting) in plantings.iter().enumerate() {
        let kind = (!planting.alone).then(|| fires(planting));
        let free = filling.iter().position(|(held, held_kind)| {
            kind.is_some()
                && *held_kind == kind
                && held
                    .iter()
                    .filter_map(placement)
                    .all(|other| !clashes(other, &planting.placement))
        });
        match free.and_then(|position| filling.get_mut(position)) {
            Some((held, _)) => held.push(index),
            None => filling.push((vec![index], kind)),
        }
    }
    let copies: Vec<Vec<usize>> = filling.into_iter().map(|(held, _)| held).collect();
    assert_eq!(copies.iter().map(Vec::len).sum::<usize>(), plantings.len(), "each goes in one");
    let ordered = |held: &Vec<usize>| {
        held.windows(2).all(|pair| matches!(pair, [first, second] if first < second))
    };
    assert!(copies.iter().all(ordered), "a copy holds its plantings in their order");
    copies
}

/// True if plantings at `first` and `second` cannot share a copy, or a run of the lint cases
/// ([`super::lint`]): the same path, or one a directory above the other.
pub(crate) fn clashes(first: &Path, second: &Path) -> bool {
    first.starts_with(second) || second.starts_with(first)
}

/// The regular files of the tree at `root`, relative to it, which placements are drawn from.
/// Symbolic links are left out: the observer's scratch copy holds none, so that the judge draws
/// from the head the placements the observer drew from its copy.
fn files_of(root: &Path) -> Result<Vec<String>, String> {
    let entries = super::tree::entries(root)
        .map_err(|error| format!("cannot list the tree {}: {error}", root.display()))?;
    let files: Vec<String> = entries
        .into_iter()
        .filter(|(_, entry)| matches!(entry, super::tree::Entry::File(_)))
        .map(|(path, _)| path)
        .collect();
    Ok(files)
}

/// The phase of `observe` for [`Step::TidyCorpus`]: plants every base fixture in scratch copies
/// of the head tree as [`plan`] and [`copies`] say, runs the head's `tidy --file` on each
/// planting and, if a copy holds a firing fixture, `tidy --root` once on the whole copy, into
/// `observed`; each run records the plantings of its copy. Runs head code; judges nothing. What
/// fails is recorded as the phase's failure, and the runs gathered are kept. The copies run on
/// several threads ([`run_copies`]), each made from the scratch tree, which itself stays as it
/// was copied; they are recorded in their order. The base's workspace cases run first
/// ([`super::workspace_cases::observe`]).
pub(crate) fn observe(compared: &Compared<'_>, readied: Readied<'_>, observed: &mut Observations) {
    let Compared { base, tools, .. } = *compared;
    let Readied { copied, built } = readied;
    let inputs = copied.and_then(|copy| built.map(|xtask| (copy, xtask)));
    let (scratch, head_xtask) = match super::observing(tools, Step::TidyCorpus, inputs) {
        Ok(ready) => ready,
        Err(reason) => return observed.fail(Step::TidyCorpus, reason),
    };
    super::workspace_cases::observe(compared, head_xtask, observed);
    let drawing = fixtures(base).and_then(|fixtures| {
        let files = files_of(scratch.root())?;
        let ground = Ground { base, tree: scratch.root(), files: &files };
        let plantings = plan(&ground, &fixtures, &mut rng(observed.seed))?;
        Ok((fixtures, plantings))
    });
    let (fixtures, plantings) = match drawing {
        Ok(drawn) => drawn,
        Err(reason) => return observed.fail(Step::TidyCorpus, reason),
    };
    let available = thread::available_parallelism().map_or(1, NonZeroUsize::get);
    let workers = available.min(WORKERS_MAX);
    let corpus = Corpus { pristine: scratch.root(), head_xtask, fixtures: &fixtures };
    let shared = copies(&plantings, &fixtures);
    record(run_copies(&corpus, (&plantings, &shared), &tools.work, workers), observed);
}

/// The most threads that run the head's tidy on the corpus at once (ADR-20261202-0854).
const WORKERS_MAX: usize = 8;

/// What every copy is run with: the scratch tree that each copy is made from, which no copy
/// writes to, the head's xtask, and the base's fixtures.
struct Corpus<'a> {
    /// The scratch tree that each copy is made from, and that no copy writes to.
    pristine: &'a Path,
    /// The head's xtask binary, which runs tidy on each planting.
    head_xtask: &'a Path,
    /// The base's fixtures, which the plantings name by index.
    fixtures: &'a [Fixture],
}

/// What the head's tidy gave on one copy.
#[derive(Debug, Default, PartialEq, Eq)]
struct Outcome {
    /// The runs in the copy, in the order they ran.
    runs: Vec<Run>,
    /// What failed in the copy: a planting that could not be planted, or a tree that could not
    /// be put back or removed afterwards. Each is a failure of the phase, whose runs are kept.
    failures: Vec<String>,
}

/// Runs the head's tidy in each of `copies` of the tree, each the indices of its `plantings`
/// ([`run_copy`]), on up to `workers` threads. A thread takes the next copy not yet taken. Every
/// copy is made afresh from the pristine tree, at a path in `work` named by its index, so its
/// outcome depends only on the head and its plantings, not on which thread ran it or what ran
/// before it; each outcome is put back at its copy's index.
fn run_copies(
    corpus: &Corpus<'_>,
    (plantings, copies): (&[Planting], &[Vec<usize>]),
    work: &Path,
    workers: usize,
) -> Vec<Outcome> {
    assert!((1..=WORKERS_MAX).contains(&workers), "the corpus runs on 1 to {WORKERS_MAX} threads");
    let handed_out = AtomicUsize::new(0);
    let shared = Job { corpus, plantings, copies, work, counter: &handed_out };
    let done = thread::scope(|scope| {
        let job = &shared;
        let threads: Vec<_> = (1..workers.min(copies.len()))
            .filter_map(|_| {
                let thread = Builder::new().spawn_scoped(scope, move || work_through(job));
                // Deliberately not recorded (ADR-20261202-0854, point 6): the calling thread
                // always runs, and the threads that started take this one's copies, with the
                // same outcomes.
                thread.ok()
            })
            .collect();
        let mut done = work_through(job);
        for thread in threads {
            done.extend(thread.join().unwrap_or_else(|panic| panic::resume_unwind(panic)));
        }
        done
    });
    let mut outcomes: Vec<Option<Outcome>> = copies.iter().map(|_| None).collect();
    for (index, outcome) in done {
        let slot = outcomes.get_mut(index).expect("a thread runs copies that exist");
        assert!(slot.is_none(), "each copy is run once");
        *slot = Some(outcome);
    }
    // The calling thread takes copies until none is left, so every one was taken.
    outcomes.into_iter().map(|outcome| outcome.expect("every copy was run")).collect()
}

/// What the threads of [`run_copies`] share: the corpus, the plantings, the copies to run, the
/// work directory, and the counter that hands the copies out.
struct Job<'a> {
    /// What every copy is run with.
    corpus: &'a Corpus<'a>,
    /// Every planting, which the copies name by index.
    plantings: &'a [Planting],
    /// The copies, each the indices of its plantings.
    copies: &'a [Vec<usize>],
    /// The directory the copies are made in.
    work: &'a Path,
    /// The index of the next copy to hand out.
    counter: &'a AtomicUsize,
}

/// The copies that one thread runs, with their indices: each time the next one that the job's
/// counter hands out, until none is left.
fn work_through(job: &Job<'_>) -> Vec<(usize, Outcome)> {
    let mut done = Vec::new();
    for _ in 0..job.copies.len() {
        let index = job.counter.fetch_add(1, atomic::Ordering::Relaxed);
        let Some(held) = job.copies.get(index) else {
            break;
        };
        let tree = job.work.join(format!("copy-{index}"));
        done.push((index, run_copy(job.corpus, (job.plantings, held), &tree)));
    }
    assert!(
        done.windows(2).all(|pair| matches!(pair, [first, second] if first.0 < second.0)),
        "a thread takes copies in their order"
    );
    done
}

/// Runs the plantings `held` of `plantings` in one copy at `tree` ([`plant_and_run`]), then
/// removes `tree` whatever the outcome. A copy that cannot be removed adds a failure; the runs
/// are kept.
fn run_copy(
    corpus: &Corpus<'_>,
    (plantings, held): (&[Planting], &[usize]),
    tree: &Path,
) -> Outcome {
    let mut outcome = plant_and_run(corpus, (plantings, held), tree);
    // A copy that was never made is not there to remove.
    let removal = fs::remove_dir_all(tree)
        .err()
        .filter(|error| error.kind() != io::ErrorKind::NotFound)
        .map(|error| format!("cannot remove the scratch copy: {error}"));
    assert!(removal.is_some() || !tree.exists(), "a copy that was removed is gone");
    outcome.failures.extend(removal);
    outcome
}

/// Copies the pristine tree to `tree`, plants each of `held` in it, runs the head's
/// `tidy --file` on each one planted, and `tidy --root` on the tree if one of them fires, then
/// takes them out again, the last first. A planting that cannot be planted is a failure, and the
/// others still run. `tree` is left for the caller to remove.
fn plant_and_run(
    corpus: &Corpus<'_>,
    (plantings, held): (&[Planting], &[usize]),
    tree: &Path,
) -> Outcome {
    let mut outcome = Outcome::default();
    let fixture_of = |planting: &Planting| {
        corpus.fixtures.get(planting.fixture).expect("a planting names a fixture")
    };
    let chosen: Vec<&Planting> =
        held.iter().map(|index| plantings.get(*index).expect("a copy holds plantings")).collect();
    let copy = match Scratch::copy_of(corpus.pristine, tree) {
        Ok(copy) => copy,
        Err(error) => {
            let files = chosen.iter().map(|planting| fixture_of(planting).file.as_str());
            let named: Vec<&str> = files.collect();
            outcome.failures.push(format!("cannot plant {}: {error}", named.join(", ")));
            return outcome;
        }
    };
    let mut planted = Vec::new();
    for planting in chosen {
        match copy.plant(&planting.placement, &planting.text) {
            Ok(done) => planted.push((planting, done)),
            Err(error) => outcome.failures.push(format!(
                "cannot plant {} at {}: {error}",
                fixture_of(planting).file,
                planting.placement.display()
            )),
        }
    }
    let covers: Vec<Covered> =
        planted.iter().map(|(planting, _)| covered(corpus.fixtures, planting)).collect();
    for covered in &covers {
        outcome.runs.push(run_tidy(corpus.head_xtask, &covers, copy.root(), Target::File(covered)));
    }
    if planted.iter().any(|(planting, _)| fixture_of(planting).fires) {
        outcome.runs.push(run_tidy(corpus.head_xtask, &covers, copy.root(), Target::Tree));
    }
    for (_, done) in planted.into_iter().rev() {
        if let Err(error) = done.remove() {
            outcome.failures.push(format!("cannot restore the scratch tree: {error}"));
        }
    }
    assert!(outcome.runs.len() <= held.len() + 1, "one run a planting, and one on the tree");
    outcome
}

/// The record of `planting` that a run covers: its fixture's file and its placement.
fn covered(fixtures: &[Fixture], planting: &Planting) -> Covered {
    let fixture = fixtures.get(planting.fixture).expect("a planting names a fixture");
    Covered {
        subject: fixture.file.clone(),
        placement: planting.placement.to_string_lossy().into_owned(),
    }
}

/// Records `outcomes` into `observed` in the order of the copies.
fn record(outcomes: Vec<Outcome>, observed: &mut Observations) {
    for Outcome { runs, failures } in outcomes {
        observed.runs.extend(runs);
        for reason in failures {
            observed.fail(Step::TidyCorpus, reason);
        }
    }
}

/// What a run of the head's tidy checks.
#[derive(Clone, Copy, Debug)]
enum Target<'a> {
    /// One planted file, `tidy --file <file>`.
    File(&'a Covered),
    /// The whole tree, `tidy --root <root>`.
    Tree,
}

/// Runs the head's `xtask tidy` on `target` in the copy at `root`, which holds the plantings
/// `covers`, and records it.
fn run_tidy(head_xtask: &Path, covers: &[Covered], root: &Path, target: Target<'_>) -> Run {
    assert!(!covers.is_empty(), "a copy that tidy runs in holds a planting");
    let mut command = super::command(head_xtask, root);
    let (subject, placement, option, argument, mode) = match target {
        Target::File(covered) => {
            let file = root.join(&covered.placement);
            (covered.subject.as_str(), covered.placement.as_str(), "--file", file, "file")
        }
        Target::Tree => (FIXTURE_DIRECTORY, "", "--root", root.to_path_buf(), "tree"),
    };
    let _command = command.arg("tidy").arg(option).arg(argument);
    let output = command.output();
    Run {
        subject: subject.to_owned(),
        placement: placement.to_owned(),
        covers: covers.to_vec(),
        mode: mode.to_owned(),
        exit: output.as_ref().ok().and_then(|finished| finished.status.code()),
        stdout: output.as_ref().map_or_else(ToString::to_string, |ran| lossy(&ran.stdout)),
        stderr: output.as_ref().map_or_else(|_| String::new(), |ran| lossy(&ran.stderr)),
    }
}

/// Captured output as text, with invalid UTF-8 replaced.
fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// What the base's tidy reports on a fixture, with the text `text`, at its virtual path, as
/// `(rule, line)` pairs.
fn base_reports(
    base: &Path,
    fixture: &Fixture,
    text: &str,
) -> Result<BTreeSet<(String, u32)>, String> {
    let reports = plant::reports_at(base, &fixture.virtual_path, text)
        .ok_or_else(|| format!("the base's tidy cannot check {}", fixture.file))?;
    if fixture.fires && !reports.iter().any(|(rule, _)| *rule == fixture.identifier) {
        return Err(format!(
            "the base's {} does not fire `{}` under the base's own tidy; the base is broken, \
             and the ratchet cannot judge against it",
            fixture.file, fixture.identifier
        ));
    }
    Ok(reports)
}

/// The random stream of the tidy corpus's placements, from the observed seed. The lint corpus
/// draws from a stream of its own ([`super::lint::rng`]), so that each is drawn whatever the
/// other could not be.
#[must_use]
pub(crate) fn rng(seed: u64) -> Rng {
    Rng::new(seed)
}

/// The step [`Step::TidyCorpus`], with the tidy half of end to end: judges the recorded tidy
/// runs against the base's fixtures, read from the base's own checkout, at the placements
/// drawn again from the observed seed, each planting on the runs of its copy. Each finding is
/// recorded as its run is judged; a planting without its run, a run that cannot be read, a copy
/// that does not hold what the seed draws, or runs that the seed does not draw each fail the
/// step, and none of them drops a finding of another planting. Without `observations` of these
/// trees, it finds nothing.
pub(crate) fn judge(
    compared: &Compared<'_>,
    observations: Option<&Observations>,
    verdict: &mut Verdict,
) {
    let Compared { base, head, tools } = *compared;
    verdict.enter(Step::TidyCorpus);
    let Some(observed) = observations else {
        return verdict.skip(Step::TidyCorpus, NO_OBSERVATIONS);
    };
    for reason in observed.failures_of(Step::TidyCorpus) {
        verdict.fail(Step::TidyCorpus, format!("observing failed: {reason}"));
    }
    let fixtures = match verdict.inject(Step::TidyCorpus, tools, fixtures(base)) {
        Ok(fixtures) if fixtures.is_empty() => {
            return verdict.fail(
                Step::TidyCorpus,
                format!("the base has no fixtures in {FIXTURE_DIRECTORY}"),
            );
        }
        Ok(fixtures) => fixtures,
        Err(reason) => return verdict.fail(Step::TidyCorpus, reason),
    };
    let drawn = files_of(head).and_then(|files| {
        plan(&Ground { base, tree: head, files: &files }, &fixtures, &mut rng(observed.seed))
    });
    let plantings = match drawn {
        Ok(plantings) => plantings,
        Err(reason) => return verdict.fail(Step::TidyCorpus, reason),
    };
    verdict.reach(Step::TidyCorpus, tools);
    verdict.ran(Check::TidyCorpus);
    verdict.ran(Check::EndToEnd);
    let runs: Vec<&Run> =
        observed.runs.iter().filter(|run| run.mode == "file" || run.mode == "tree").collect();
    let wanted: BTreeSet<Covered> =
        plantings.iter().map(|planting| covered(&fixtures, planting)).collect();
    for reason in runs.iter().filter_map(|run| copy_problem(run, &wanted)) {
        verdict.fail(Step::TidyCorpus, reason);
    }
    let mut used: Vec<usize> = runs.iter().map(|_| 0).collect();
    let judging = Judging { compared, fixtures: &fixtures, runs: &runs };
    for planting in &plantings {
        judge_planting(&judging, planting, &mut used, verdict);
    }
    let unused = used.iter().filter(|times| **times == 0).count();
    if unused > 0 {
        let reason = format!(
            "the observations hold tidy runs that the seed does not draw ({unused} of {} \
             recorded judge no drawn planting)",
            runs.len()
        );
        verdict.fail(Step::TidyCorpus, reason);
    }
}

/// What every planting is judged with: the trees compared, the base's fixtures, and the
/// recorded runs of the tidy corpus.
struct Judging<'a> {
    /// The trees compared, and the tools.
    compared: &'a Compared<'a>,
    /// The base's fixtures, which the plantings name by index.
    fixtures: &'a [Fixture],
    /// The recorded `file` and `tree` runs.
    runs: &'a [&'a Run],
}

/// Why the copy that `run` records is not one the observer may plant, if it is not: it holds a
/// planting the seed does not draw, two plantings that [`clashes`] says cannot share a copy, or,
/// for a run on one file, not that file's planting.
fn copy_problem(run: &Run, drawn: &BTreeSet<Covered>) -> Option<String> {
    let what = format!("the `tidy` {} run of {} at {}", run.mode, run.subject, run.placement);
    if let Some(stray) = run.covers.iter().find(|covered| !drawn.contains(covered)) {
        return Some(format!(
            "{what} ran in a copy that holds {} at {}, which the seed does not draw",
            stray.subject, stray.placement
        ));
    }
    let paths: Vec<&Path> =
        run.covers.iter().map(|covered| Path::new(&covered.placement)).collect();
    let clash = paths
        .iter()
        .enumerate()
        .any(|(index, first)| paths.iter().skip(index + 1).any(|second| clashes(first, second)));
    if clash {
        return Some(format!("{what} ran in a copy that holds two plantings at one path"));
    }
    let own = Covered { subject: run.subject.clone(), placement: run.placement.clone() };
    if run.mode == "file" && !run.covers.contains(&own) {
        return Some(format!("{what} ran in a copy that does not hold its planting"));
    }
    None
}

/// Judges `planting` on the runs of its copy: its `tidy --file` run, and if it fires, the
/// `tidy --root` run of the copy that holds it. Each must be recorded once, and for a planting
/// that reads the tree, in a copy that holds only it. `used` counts the times each run was
/// judged.
fn judge_planting(
    judging: &Judging<'_>,
    planting: &Planting,
    used: &mut [usize],
    verdict: &mut Verdict,
) {
    let tools = judging.compared.tools;
    let fixture = judging.fixtures.get(planting.fixture).expect("a planting names a fixture");
    let own = covered(judging.fixtures, planting);
    let site = &own.placement;
    let modes: &[&str] = if fixture.fires { &["file", "tree"] } else { &["file"] };
    for mode in modes {
        let holds = |run: &Run| match *mode {
            "file" => run.subject == own.subject && run.placement == own.placement,
            _ => run.covers.contains(&own),
        };
        let found: Vec<usize> = (0..judging.runs.len())
            .filter(|index| {
                judging.runs.get(*index).is_some_and(|run| run.mode == *mode && holds(run))
            })
            .collect();
        let [index] = found.as_slice() else {
            let reason = if found.is_empty() {
                format!("no `tidy` {mode} run of {} at {site}, which the seed draws", fixture.file)
            } else {
                format!(
                    "{} `tidy` {mode} runs of {} at {site}, where the seed draws one",
                    found.len(),
                    fixture.file
                )
            };
            verdict.fail(Step::TidyCorpus, reason);
            continue;
        };
        let count = used.get_mut(*index).expect("a run that was found exists");
        *count += 1;
        let run = judging.runs.get(*index).expect("a run that was found exists");
        if planting.alone && run.covers != [own.clone()] {
            let reason = format!(
                "{} reads the tree, and its `tidy` {mode} run at {site} shared its copy with \
                 other plantings; it must run alone (ADR-20261204-1253, point 5)",
                fixture.file
            );
            verdict.fail(Step::TidyCorpus, reason);
        }
        let judged = judge_run(judging.compared, fixture, planting, run);
        match verdict.inject(Step::TidyCorpus, tools, judged) {
            Ok(findings) => findings.into_iter().for_each(|finding| verdict.record(finding)),
            Err(problem) => verdict.fail(Step::TidyCorpus, problem),
        }
    }
}

/// Judges one run that covers `planting`: the base's reports on its text at its placement,
/// against what the head printed there.
fn judge_run(
    compared: &Compared<'_>,
    fixture: &Fixture,
    planting: &Planting,
    run: &Run,
) -> Result<Vec<Finding>, String> {
    let Compared { base, head, .. } = *compared;
    let placement = planting.placement.as_path();
    let site = placement.to_string_lossy();
    let plain = is_plain_relative(placement) && tidy::is_walked(head, placement);
    // The judge drew the placement itself; a path in another scope class is drawn on purpose.
    if !plain {
        return Err(format!(
            "{} was planted at {site}, outside the tree or tidy's walk",
            fixture.file
        ));
    }
    let expected = plant::reports_at(base, placement, &planting.text)
        .ok_or_else(|| format!("the base's tidy cannot check {} at {site}", fixture.file))?;
    if fixture.fires && !expected.iter().any(|(rule, _)| *rule == fixture.identifier) {
        return Err(format!(
            "{} was planted at {site}, where the base does not report `{}`",
            fixture.file, fixture.identifier
        ));
    }
    let reports = reports_of(run)?;
    let found = pairs_at(&reports, placement);
    Ok(compare(fixture, (run, &site), &expected, &found))
}

/// The violations a run printed, if its exit code agrees with them; otherwise no verdict.
fn reports_of(run: &Run) -> Result<Vec<Report>, String> {
    let reports = parse_reports(&run.stderr);
    let violations = if run.mode == "file" { EXIT_FILE_VIOLATIONS } else { EXIT_TREE_VIOLATIONS };
    let place = if run.mode == "file" {
        format!("on {} at {}", run.subject, run.placement)
    } else {
        format!("on a copy that holds {} planting(s)", run.covers.len())
    };
    match run.exit {
        Some(0) if reports.is_empty() => Ok(reports),
        Some(code) if code == violations && !reports.is_empty() => Ok(reports),
        exit => Err(format!(
            "the head's `tidy` ({}) {place} exited with {exit:?} and printed {} \
             violation(s); a tool that does not answer cannot be judged: {}",
            run.mode,
            reports.len(),
            super::tail(&run.stderr, QUOTED_LINES)
        )),
    }
}

/// The `(rule, line)` pairs of those `reports` that are about the file at `path`.
fn pairs_at(reports: &[Report], path: &Path) -> BTreeSet<(String, u32)> {
    let wanted = path.to_string_lossy();
    reports
        .iter()
        .filter(|report| report.path == wanted)
        .map(|report| (report.rule.clone(), report.line))
        .collect()
}

/// The findings for one run of a fixture planted at `placement`: the `expected` pairs it did not
/// report, each a cut of the pair's rule, or, for a passing fixture outside the tree mode, the
/// pairs it reported that the base does not, which are no cut.
fn compare(
    fixture: &Fixture,
    (run, placement): (&Run, &str),
    expected: &BTreeSet<(String, u32)>,
    found: &BTreeSet<(String, u32)>,
) -> Vec<Finding> {
    let (check, missing): (Check, Vec<&(String, u32)>) = if run.mode == "tree" {
        (Check::EndToEnd, expected.difference(found).collect())
    } else if fixture.fires {
        (Check::TidyCorpus, expected.difference(found).collect())
    } else {
        (Check::TidyCorpus, found.difference(expected).collect())
    };
    let message = |rule: &str, line: u32| match (run.mode.as_str(), fixture.fires) {
        ("tree", _) => format!(
            "planted at {placement}, this case breaks `{rule}` on line {line}, and the head's \
             `cargo xtask tidy` does not report it; the PR changes which files tidy checks \
             (ADR-0022)"
        ),
        (_, true) => format!(
            "at {placement}, the base's tidy reports `{rule}` here and the head's does not, so the \
             PR loosens `{rule}`; make it report this case again (ADR-0022)"
        ),
        (_, false) => format!(
            "at {placement}, the head's tidy reports `{rule}` on this passing fixture, which the \
             base accepts, so the PR makes `{rule}` fire on correct code (ADR-0022)"
        ),
    };
    let is_lost = run.mode == "tree" || fixture.fires;
    let runner = if run.mode == "tree" { " by `tidy --root`" } else { "" };
    missing
        .into_iter()
        .map(|(rule, line)| {
            let place = format!("{}:{line}", fixture.file);
            let cut = Cut::of_rule(rule, format!("not reported{runner} on {place}"));
            Finding::new(&place, check, message(rule, *line)).with_cuts(is_lost.then_some(cut))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{
        Corpus, Fixture, Outcome, Planting, Report, Step, copies, fixtures, parse_reports, record,
        reports_of, run_copies,
    };
    use crate::ratchet::observations::{Covered, Observations, Run};
    use crate::ratchet::tree;
    use crate::tidy::scratch::Scratch;

    // Goal: violations are read from tidy's output, in color or not, whatever the path or
    // message holds, and other lines are skipped.
    #[test]
    fn reports_are_parsed() {
        let text = "crates/a.rs:3: error[unbounded-loop]: a `loop`; bound it: x]: y\n\
                    Cargo.toml:0: error[dependency-override]: what; fix\n\
                    tidy: 2 violation(s)\n\
                    a:b.rs:x: error[<rule>]: not a line number\n\
                    a.rs:4: error[no closing bracket\n";
        let report = |path: &str, line: u32, rule: &str| Report {
            path: path.to_owned(),
            line,
            rule: rule.to_owned(),
        };
        assert_eq!(
            parse_reports(text),
            [
                report("crates/a.rs", 3, "unbounded-loop"),
                report("Cargo.toml", 0, "dependency-override")
            ]
        );
        let colored =
            "\u{1b}[1mcrates/a.rs:3\u{1b}[0m: \u{1b}[91merror[unbounded-loop]\u{1b}[0m: x\n";
        assert_eq!(parse_reports(colored), [report("crates/a.rs", 3, "unbounded-loop")]);
        assert_eq!(parse_reports(""), []);
    }

    /// A stand-in for the head's xtask, in `bin`. It prints how many plantings (`d*/p*.rs`) and
    /// how many stray files of earlier runs (`stray-*`) the tree it runs in holds, and the path
    /// it was given; then it leaves a stray file in the tree, as a head's tidy that writes into
    /// its tree would. `extra` is more shell to run before that.
    fn stand_in(bin: &Scratch, extra: &str) -> PathBuf {
        let script = format!(
            "#!/bin/sh\n\
             planted=$(ls -d d*/p*.rs 2>/dev/null | wc -l)\n\
             strays=$(ls -d stray-* 2>/dev/null | wc -l)\n\
             {extra}\n\
             touch \"stray-$$\"\n\
             echo $planted $strays \"$3\"\n"
        );
        bin.write_program("tidy", &script)
    }

    /// A fixture of rule `a` that passes.
    fn passing() -> Fixture {
        Fixture {
            identifier: "a".to_owned(),
            fires: false,
            file: "a.passes.fixture".to_owned(),
            virtual_path: "a.rs".into(),
            text: "fn a() {}\n".to_owned(),
        }
    }

    /// A fixture of rule `a` that fires.
    fn firing() -> Fixture {
        Fixture { fires: true, file: "a.fires.fixture".to_owned(), ..passing() }
    }

    fn planting(fixture: usize, placement: &str) -> Planting {
        Planting {
            fixture,
            placement: placement.into(),
            text: "fn a() {}\n".to_owned(),
            alone: false,
        }
    }

    /// The outcomes of running `plantings` in the copies that [`copies`] puts them in.
    fn run_all(
        corpus: &Corpus<'_>,
        plantings: &[Planting],
        work: &Path,
        workers: usize,
    ) -> Vec<Outcome> {
        run_copies(corpus, (plantings, &copies(plantings, corpus.fixtures)), work, workers)
    }

    // Goal: plantings share a copy unless they are at one path, or one lies below the other, or
    // one reads the tree, or one fires and the other passes; each goes in the first copy of its
    // kind that takes it, in order.
    #[test]
    fn plantings_share_copies_unless_they_clash() {
        let fixtures = [firing(), passing()];
        let mut plantings = vec![
            planting(0, "a/x.rs"),
            planting(0, "a/y.rs"),
            planting(1, "a/x.rs"),
            planting(0, "a/x.rs/z.rs"),
            planting(1, "b.rs"),
            planting(1, "a"),
        ];
        assert_eq!(copies(&plantings, &fixtures), [vec![0, 1], vec![2, 4], vec![3], vec![5]]);
        plantings.get_mut(1).unwrap().alone = true;
        let apart = copies(&plantings, &fixtures);
        assert_eq!(apart, [vec![0], vec![1], vec![2, 4], vec![3], vec![5]]);
        assert!(copies(&[], &fixtures).is_empty(), "no plantings, no copy");
    }

    // Goal: copies shared out among threads come back at their own index, each run in a tree
    // that holds its own plantings and nothing that another copy's runs left there, so that the
    // outcomes on one thread and on four are equal, byte for byte. Each copy runs `tidy --file`
    // on each of its plantings and, if one fires, `tidy --root` once, and every run records the
    // copy's plantings; a planting that reads the tree runs alone. The pristine tree stays as
    // it was, and no copy is left in the work directory.
    #[test]
    fn plantings_on_threads_come_back_the_same_in_their_order() {
        let head = Scratch::new("ratchet-corpus-threads-head");
        head.write("kept.rs", "fn kept() {}\n");
        let bin = Scratch::new("ratchet-corpus-threads-bin");
        let head_xtask = stand_in(&bin, "");
        let fixtures = [firing(), passing()];
        let corpus = Corpus { pristine: head.root(), head_xtask: &head_xtask, fixtures: &fixtures };
        let mut plantings: Vec<Planting> = (0..24_usize)
            .map(|index| {
                let slot = index.rem_euclid(6);
                planting(index.rem_euclid(2), &format!("d{slot}/p{slot}.rs"))
            })
            .collect();
        plantings.last_mut().unwrap().alone = true;
        let held = copies(&plantings, &fixtures);
        assert_eq!(held.len(), 9, "four copies of each kind, and one alone: {held:?}");
        let one_kind = |indices: &Vec<usize>| {
            indices.iter().all(|index| plantings[*index].fixture == plantings[indices[0]].fixture)
        };
        assert!(held.iter().all(one_kind), "firing and passing plantings never share: {held:?}");
        let work = Scratch::new("ratchet-corpus-threads-work");
        let alone = run_all(&corpus, &plantings, work.root(), 1);
        let shared = run_all(&corpus, &plantings, work.root(), 4);
        assert_eq!(alone, shared, "the outcomes do not depend on the threads");
        for (outcome, indices) in shared.iter().zip(&held) {
            assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
            let in_copy: Vec<Covered> = indices
                .iter()
                .map(|index| {
                    let held_planting = &plantings[*index];
                    let fixture = &fixtures[held_planting.fixture];
                    let placement = held_planting.placement.to_string_lossy().into_owned();
                    Covered { subject: fixture.file.clone(), placement }
                })
                .collect();
            let fires = indices.iter().any(|index| plantings[*index].fixture == 0);
            let mut expected: Vec<(String, &str)> =
                in_copy.iter().map(|covered| (covered.placement.clone(), "file")).collect();
            if fires {
                expected.push((String::new(), "tree"));
            }
            let recorded: Vec<(String, &str)> =
                outcome.runs.iter().map(|run| (run.placement.clone(), run.mode.as_str())).collect();
            assert_eq!(recorded, expected);
            // Each run sees every planting of its copy, and the stray files of the copy's
            // earlier runs only; a file run is given its planted file.
            for (position, run) in outcome.runs.iter().enumerate() {
                assert_eq!(run.covers, in_copy, "{run:?}");
                let printed: Vec<&str> = run.stdout.split_whitespace().collect();
                let (planted, strays) = (in_copy.len().to_string(), position.to_string());
                let counts = [planted.as_str(), strays.as_str()];
                assert_eq!((run.exit, printed.get(..2)), (Some(0), Some(counts.as_slice())));
                let path = printed.get(2).expect("the stand-in prints its path");
                assert!(run.mode == "tree" || path.ends_with(&run.placement), "{run:?}");
            }
        }
        let last = shared.last().expect("a copy alone");
        assert_eq!(last.runs.len(), 1, "a passing planting alone runs once: {last:?}");
        let left = tree::entries(work.root()).unwrap();
        assert!(left.is_empty(), "every copy is removed: {left:?}");
        let pristine = tree::entries(head.root()).unwrap();
        assert_eq!(pristine.keys().collect::<Vec<_>>(), ["kept.rs"], "the pristine tree is kept");
    }

    // Goal: a planting that cannot be planted is a failure of its copy, with a reason that names
    // its fixture, and the other plantings of the copy still run, covering only what was
    // planted. No copy is left.
    #[test]
    fn a_planting_that_cannot_be_planted_fails_alone() {
        let head = Scratch::new("ratchet-corpus-unplanted-head");
        head.write("blocker", "a file where a directory must go\n");
        let bin = Scratch::new("ratchet-corpus-unplanted-bin");
        let head_xtask = stand_in(&bin, "");
        let fixtures = [passing()];
        let corpus = Corpus { pristine: head.root(), head_xtask: &head_xtask, fixtures: &fixtures };
        let plantings =
            [planting(0, "d0/p0.rs"), planting(0, "blocker/p1.rs"), planting(0, "d2/p2.rs")];
        let work = Scratch::new("ratchet-corpus-unplanted-work");
        let outcomes = run_all(&corpus, &plantings, work.root(), 2);
        assert_eq!(outcomes.len(), 1, "the three share a copy: {outcomes:?}");
        let ran: Vec<&str> = outcomes
            .iter()
            .flat_map(|outcome| &outcome.runs)
            .map(|run| run.placement.as_str())
            .collect();
        assert_eq!(ran, ["d0/p0.rs", "d2/p2.rs"]);
        let covered: Vec<&str> =
            outcomes[0].runs[0].covers.iter().map(|covered| covered.placement.as_str()).collect();
        assert_eq!(covered, ["d0/p0.rs", "d2/p2.rs"], "a copy covers what was planted");
        let [reason] = outcomes[0].failures.as_slice() else {
            panic!("the second planting is not planted: {outcomes:?}");
        };
        assert!(reason.starts_with("cannot plant a.passes.fixture at blocker/p1.rs"), "{reason}");
        let left = tree::entries(work.root()).unwrap();
        assert!(left.is_empty(), "every copy is removed: {left:?}");
    }

    // Goal: a copy whose tree cannot be put back, here because the head's tidy wrote into a
    // directory that a planting created, is recorded with its runs and as a failure of the
    // phase; the other planting still runs, and no copy is left.
    #[test]
    fn a_tree_that_cannot_be_restored_is_a_failure() {
        let head = Scratch::new("ratchet-corpus-unrestored-head");
        head.write("kept.rs", "fn kept() {}\n");
        let bin = Scratch::new("ratchet-corpus-unrestored-bin");
        let head_xtask = stand_in(&bin, "touch \"$(dirname \"$3\")/left-behind\"");
        let fixtures = [passing()];
        let corpus = Corpus { pristine: head.root(), head_xtask: &head_xtask, fixtures: &fixtures };
        let plantings = [planting(0, "d0/p0.rs"), planting(0, "p1.rs")];
        let work = Scratch::new("ratchet-corpus-unrestored-work");
        let mut observed = Observations::default();
        record(run_all(&corpus, &plantings, work.root(), 2), &mut observed);
        let placements: Vec<&str> =
            observed.runs.iter().map(|run| run.placement.as_str()).collect();
        assert_eq!(placements, ["d0/p0.rs", "p1.rs"], "the runs of both are kept");
        let failures: Vec<&str> = observed.failures_of(Step::TidyCorpus).collect();
        assert_eq!(failures.len(), 1, "{failures:?}");
        assert!(failures[0].starts_with("cannot restore the scratch tree"), "{failures:?}");
        let left = tree::entries(work.root()).unwrap();
        assert!(left.is_empty(), "every copy is removed: {left:?}");
    }

    // Goal: fixtures are read with their rule, outcome and virtual path; other files are
    // skipped, and a fixture whose path could leave the tree is an error.
    #[test]
    fn fixtures_are_read_from_the_base() {
        let base = Scratch::new("ratchet-fixtures");
        base.write(
            "xtask/fixtures/tidy/a-rule.fires.fixture",
            "// path: crates/a/src/x.rs\nfn a() {}\n",
        );
        base.write("xtask/fixtures/tidy/a-rule.passes.fixture", "# path: Cargo.toml\n");
        base.write("xtask/fixtures/tidy/notes.md", "not a fixture\n");
        let found = fixtures(base.root()).unwrap();
        let summary: Vec<(&str, bool, &Path)> = found
            .iter()
            .map(|fixture| {
                (fixture.identifier.as_str(), fixture.fires, fixture.virtual_path.as_path())
            })
            .collect();
        assert_eq!(
            summary,
            [
                ("a-rule", true, Path::new("crates/a/src/x.rs")),
                ("a-rule", false, Path::new("Cargo.toml"))
            ]
        );
        assert_eq!(found[0].file, "xtask/fixtures/tidy/a-rule.fires.fixture");
        base.write("xtask/fixtures/tidy/b.fires.fixture", "// path: ../outside.rs\n");
        let error = fixtures(base.root()).expect_err("a path that leaves the tree");
        assert!(error.contains("b.fires.fixture names no plain relative path"), "{error}");
        let empty = Scratch::new("ratchet-fixtures-none");
        assert!(fixtures(empty.root()).is_err(), "a base without fixtures cannot be judged");
    }

    // Goal: a run's output is read only if its exit code agrees with what it printed: 0 with
    // no violation, or the mode's violation code with at least one; anything else is no
    // verdict.
    #[test]
    fn runs_are_read_strictly() {
        let run = |mode: &str, exit: Option<i32>, stderr: &str| Run {
            subject: "a.fires.fixture".to_owned(),
            placement: "a.rs".to_owned(),
            covers: Vec::new(),
            mode: mode.to_owned(),
            exit,
            stdout: String::new(),
            stderr: stderr.to_owned(),
        };
        let violation = "a.rs:3: error[unbounded-loop]: a loop; bound it\n";
        assert_eq!(reports_of(&run("file", Some(0), "")), Ok(Vec::new()));
        assert_eq!(reports_of(&run("file", Some(2), violation)).unwrap().len(), 1);
        assert_eq!(reports_of(&run("tree", Some(1), violation)).unwrap().len(), 1);
        assert!(reports_of(&run("file", Some(0), violation)).is_err(), "0 with a violation");
        assert!(reports_of(&run("file", Some(2), "")).is_err(), "2 with no violation");
        assert!(reports_of(&run("file", Some(1), violation)).is_err(), "the tree's code");
        assert!(reports_of(&run("tree", Some(2), violation)).is_err(), "the file's code");
        assert!(reports_of(&run("file", None, "")).is_err(), "killed");
    }
}
