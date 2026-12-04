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
//! The head may change or delete its own copy of a fixture; the base's cases still hold.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::atomic;
use std::sync::atomic::AtomicUsize;
use std::thread::Builder;
use std::{fs, io, panic, thread};

use super::escapes::without_escapes;
use super::observations::{Observations, Run};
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

/// One violation that a tidy run printed, as `path:line: error[rule]: message`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Report {
    /// The path, relative to the tree's root.
    pub path: String,
    /// The line, or 0 for the whole file.
    pub line: u32,
    /// The id of the rule that fired, as printed in `error[rule]`.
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
        plantings.extend(placements.into_iter().map(|placement| Planting {
            fixture: index,
            placement,
            text: text.clone(),
        }));
    }
    assert!(
        plantings.iter().all(|planting| is_plain_relative(&planting.placement)),
        "every case is planted inside the tree"
    );
    Ok(plantings)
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

/// The phase of `observe` for [`Step::TidyCorpus`]: plants every base fixture in a scratch
/// copy of the head tree as [`plan`] says, and runs the head's `tidy --file` on it, and for a
/// firing fixture `tidy --root` on the whole tree, into `observed`. Runs head code; judges
/// nothing. What fails is recorded as the phase's failure, and the runs gathered are kept.
/// The plantings run on several threads ([`run_plantings`]), each in a copy of the scratch
/// tree of its own, which itself stays as it was copied; they are recorded in their order.
/// The base's workspace cases run first ([`super::workspace_cases::observe`]).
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
    record(run_plantings(&corpus, &plantings, &tools.work, workers), observed);
}

/// The most threads that run the head's tidy on the corpus at once (ADR-20261202-0854).
const WORKERS_MAX: usize = 8;

/// What every planting is run with: the scratch tree that each planting's tree is copied from,
/// which no planting writes to, the head's xtask, and the base's fixtures.
struct Corpus<'a> {
    /// The scratch tree that each planting's tree is copied from, and that no planting writes to.
    pristine: &'a Path,
    /// The head's xtask binary, which runs tidy on each planting.
    head_xtask: &'a Path,
    /// The base's fixtures, which the plantings name by index.
    fixtures: &'a [Fixture],
}

/// What the head's tidy gave on one planting.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    /// The runs of the planting.
    Ran(Vec<Run>),
    /// Why the case could not be planted.
    NotPlanted(String),
    /// The runs, and why the tree could not be put back or removed afterwards: a failure of
    /// the phase, whose runs are kept.
    NotRestored(Vec<Run>, String),
}

/// Runs the head's tidy on each of `plantings` ([`run_planting`]), on up to `workers` threads.
/// A thread takes the next planting not yet taken. Every planting runs in its own copy of the
/// pristine tree, at a path in `work` named by its index, so its outcome depends only on the
/// head and the planting, not on which thread ran it or what ran before it; each outcome is
/// put back at its planting's index.
fn run_plantings(
    corpus: &Corpus<'_>,
    plantings: &[Planting],
    work: &Path,
    workers: usize,
) -> Vec<Outcome> {
    assert!((1..=WORKERS_MAX).contains(&workers), "the corpus runs on 1 to {WORKERS_MAX} threads");
    let handed_out = AtomicUsize::new(0);
    let done = thread::scope(|scope| {
        let counter = &handed_out;
        let threads: Vec<_> = (1..workers.min(plantings.len()))
            .filter_map(|_| {
                let thread = Builder::new()
                    .spawn_scoped(scope, move || work_through(corpus, plantings, work, counter));
                // Deliberately not recorded (ADR-20261202-0854, point 6): the calling thread
                // always runs, and the threads that started take this one's plantings, with
                // the same outcomes.
                thread.ok()
            })
            .collect();
        let mut done = work_through(corpus, plantings, work, counter);
        for thread in threads {
            done.extend(thread.join().unwrap_or_else(|panic| panic::resume_unwind(panic)));
        }
        done
    });
    let mut outcomes: Vec<Option<Outcome>> = plantings.iter().map(|_| None).collect();
    for (index, outcome) in done {
        let slot = outcomes.get_mut(index).expect("a thread runs plantings that exist");
        assert!(slot.is_none(), "each planting is run once");
        *slot = Some(outcome);
    }
    // The calling thread takes plantings until none is left, so every one was taken.
    outcomes.into_iter().map(|outcome| outcome.expect("every planting was run")).collect()
}

/// The plantings that one thread runs, with their indices: each time the next one that
/// `counter` hands out, until none is left.
fn work_through(
    corpus: &Corpus<'_>,
    plantings: &[Planting],
    work: &Path,
    counter: &AtomicUsize,
) -> Vec<(usize, Outcome)> {
    let mut done = Vec::new();
    for _ in 0..plantings.len() {
        let index = counter.fetch_add(1, atomic::Ordering::Relaxed);
        let Some(planting) = plantings.get(index) else {
            break;
        };
        let tree = work.join(format!("planting-{index}"));
        done.push((index, run_planting(corpus, planting, &tree)));
    }
    assert!(
        done.windows(2).all(|pair| matches!(pair, [first, second] if first.0 < second.0)),
        "a thread takes plantings in their order"
    );
    done
}

/// Runs `planting` in its own copy at `tree` ([`plant_and_run`]), then removes `tree` whatever
/// the outcome. A copy that cannot be removed makes the outcome a failure, with its runs kept.
fn run_planting(corpus: &Corpus<'_>, planting: &Planting, tree: &Path) -> Outcome {
    let outcome = plant_and_run(corpus, planting, tree);
    // A copy that was never made is not there to remove.
    let removal = fs::remove_dir_all(tree)
        .err()
        .filter(|error| error.kind() != io::ErrorKind::NotFound)
        .map(|error| format!("cannot remove the scratch copy: {error}"));
    assert!(removal.is_some() || !tree.exists(), "a copy that was removed is gone");
    let Some(left) = removal else {
        return outcome;
    };
    match outcome {
        Outcome::Ran(runs) => Outcome::NotRestored(runs, left),
        Outcome::NotRestored(runs, why) => Outcome::NotRestored(runs, format!("{why}; {left}")),
        Outcome::NotPlanted(why) => Outcome::NotPlanted(format!("{why}; {left}")),
    }
}

/// Copies the pristine tree to `tree`, plants `planting` in it, runs the head's `tidy --file`
/// on it, and for a firing fixture `tidy --root` on the tree, then takes the planting out
/// again. `tree` is left for the caller to remove.
fn plant_and_run(corpus: &Corpus<'_>, planting: &Planting, tree: &Path) -> Outcome {
    let fixture = corpus.fixtures.get(planting.fixture).expect("a planting names a fixture");
    let prepared = Scratch::copy_of(corpus.pristine, tree)
        .and_then(|copy| copy.plant(&planting.placement, &planting.text).map(|done| (copy, done)));
    let (copy, planted) = match prepared {
        Ok(ready) => ready,
        Err(error) => {
            return Outcome::NotPlanted(format!("cannot plant {}: {error}", fixture.file));
        }
    };
    let file = copy.root().join(&planting.placement);
    let mut runs = vec![run_tidy(corpus, planting, copy.root(), Target::File(&file))];
    if fixture.fires {
        runs.push(run_tidy(corpus, planting, copy.root(), Target::Tree));
    }
    assert_eq!(runs.len(), if fixture.fires { 2 } else { 1 }, "a firing fixture runs twice");
    match planted.remove() {
        Ok(()) => Outcome::Ran(runs),
        Err(error) => {
            Outcome::NotRestored(runs, format!("cannot restore the scratch tree: {error}"))
        }
    }
}

/// Records `outcomes` into `observed` in the order of the plantings.
fn record(outcomes: Vec<Outcome>, observed: &mut Observations) {
    for outcome in outcomes {
        match outcome {
            Outcome::Ran(runs) => observed.runs.extend(runs),
            Outcome::NotPlanted(reason) => observed.fail(Step::TidyCorpus, reason),
            Outcome::NotRestored(runs, reason) => {
                observed.runs.extend(runs);
                observed.fail(Step::TidyCorpus, reason);
            }
        }
    }
}
/// What a run of the head's tidy checks.
#[derive(Clone, Copy, Debug)]
enum Target<'a> {
    /// One file, `tidy --file <file>`.
    File(&'a Path),
    /// The whole tree, `tidy --root <root>`.
    Tree,
}

/// Runs the head's `xtask tidy` on `target` in the tree at `root`, where `planting` is planted,
/// and records it.
fn run_tidy(corpus: &Corpus<'_>, planting: &Planting, root: &Path, target: Target<'_>) -> Run {
    let fixture = corpus.fixtures.get(planting.fixture).expect("a planting names a fixture");
    let placement = &planting.placement;
    let mut command = super::command(corpus.head_xtask, root);
    let (option, argument, mode) = match target {
        Target::File(file) => ("--file", file, "file"),
        Target::Tree => ("--root", root, "tree"),
    };
    let _command = command.arg("tidy").arg(option).arg(argument);
    let output = command.output();
    Run {
        subject: fixture.file.clone(),
        placement: placement.to_string_lossy().into_owned(),
        mode: mode.to_owned(),
        exit: output.as_ref().ok().and_then(|finished| finished.status.code()),
        stdout: output.as_ref().map_or_else(ToString::to_string, |ran| lossy(&ran.stdout)),
        stderr: output.as_ref().map_or_else(|_| String::new(), |ran| lossy(&ran.stderr)),
        files: BTreeMap::new(),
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
/// drawn again from the observed seed. Each finding is recorded as its run is judged; a
/// planting without its run, a run that cannot be read, or runs that the seed does not draw
/// each fail the step, and none of them drops a finding of another planting. Without
/// `observations` of these trees, it finds nothing.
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
    let mut found_runs = 0_usize;
    for planting in &plantings {
        let fixture = fixtures.get(planting.fixture).expect("a planting names a fixture");
        let site = planting.placement.to_string_lossy().into_owned();
        let modes: &[&str] = if fixture.fires { &["file", "tree"] } else { &["file"] };
        for mode in modes {
            let Some(run) = observed.runs_of(&fixture.file, mode).find(|run| run.placement == site)
            else {
                let reason = format!(
                    "no `tidy` {mode} run of {} at {site}, which the seed draws",
                    fixture.file
                );
                verdict.fail(Step::TidyCorpus, reason);
                continue;
            };
            found_runs += 1;
            let judged = judge_run(compared, fixture, &planting.text, run);
            match verdict.inject(Step::TidyCorpus, tools, judged) {
                Ok(found) => found.into_iter().for_each(|finding| verdict.record(finding)),
                Err(problem) => verdict.fail(Step::TidyCorpus, problem),
            }
        }
    }
    let recorded = observed.runs.iter().filter(|run| run.mode == "file" || run.mode == "tree");
    let present = recorded.count();
    if present != found_runs {
        let reason = format!(
            "the observations hold tidy runs that the seed does not draw ({found_runs} drawn and \
             found, {present} recorded)"
        );
        verdict.fail(Step::TidyCorpus, reason);
    }
}

/// Judges one run of a case with the text `text`: the base's reports at the placement, against
/// what the head printed.
fn judge_run(
    compared: &Compared<'_>,
    fixture: &Fixture,
    text: &str,
    run: &Run,
) -> Result<Vec<Finding>, String> {
    let Compared { base, head, .. } = *compared;
    let placement = Path::new(&run.placement);
    let plain = is_plain_relative(placement) && tidy::is_walked(head, placement);
    // The judge drew the placement itself; a path in another scope class is drawn on purpose.
    if !plain {
        return Err(format!(
            "{} was planted at {}, outside the tree or tidy's walk",
            fixture.file, run.placement
        ));
    }
    let expected = plant::reports_at(base, placement, text).ok_or_else(|| {
        format!("the base's tidy cannot check {} at {}", fixture.file, run.placement)
    })?;
    if fixture.fires && !expected.iter().any(|(rule, _)| *rule == fixture.identifier) {
        return Err(format!(
            "{} was planted at {}, where the base does not report `{}`",
            fixture.file, run.placement, fixture.identifier
        ));
    }
    let reports = reports_of(run)?;
    let found = pairs_at(&reports, placement);
    Ok(compare(fixture, run, &expected, &found))
}

/// The violations a run printed, if its exit code agrees with them; otherwise no verdict.
fn reports_of(run: &Run) -> Result<Vec<Report>, String> {
    let reports = parse_reports(&run.stderr);
    let violations = if run.mode == "file" { EXIT_FILE_VIOLATIONS } else { EXIT_TREE_VIOLATIONS };
    match run.exit {
        Some(0) if reports.is_empty() => Ok(reports),
        Some(code) if code == violations && !reports.is_empty() => Ok(reports),
        exit => Err(format!(
            "the head's `tidy` ({}) on {} at {} exited with {exit:?} and printed {} \
             violation(s); a tool that does not answer cannot be judged: {}",
            run.mode,
            run.subject,
            run.placement,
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

/// The findings for one run of a fixture: the `expected` pairs it did not report, or, for a
/// passing fixture outside the tree mode, the pairs it reported that the base does not.
fn compare(
    fixture: &Fixture,
    run: &Run,
    expected: &BTreeSet<(String, u32)>,
    found: &BTreeSet<(String, u32)>,
) -> Vec<Finding> {
    let placement = &run.placement;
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
    missing
        .into_iter()
        .map(|(rule, line)| {
            Finding::new(&format!("{}:{line}", fixture.file), check, message(rule, *line))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::fs::Permissions;
    use std::path::{Path, PathBuf};

    use super::{
        Corpus, Fixture, Outcome, Planting, Report, Step, fixtures, parse_reports, record,
        reports_of, run_plantings,
    };
    use crate::ratchet::observations::{Observations, Run};
    use crate::ratchet::tree;
    use crate::tidy::scratch::Scratch;

    // Goal: violations are read from tidy's output, in color or not, whatever the path or
    // message holds, and other lines are skipped.
    #[test]
    fn reports_are_parsed() {
        let text = "crates/a.rs:3: error[unbounded-loop]: a `loop`; bound it: x]: y\n\
                    Cargo.toml:0: error[dependency-override]: what; fix\n\
                    tidy: 2 violation(s)\n\
                    a:b.rs:x: error[rule]: not a line number\n\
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
        use std::os::unix::fs::PermissionsExt;
        let script = format!(
            "#!/bin/sh\n\
             planted=$(ls -d d*/p*.rs 2>/dev/null | wc -l)\n\
             strays=$(ls -d stray-* 2>/dev/null | wc -l)\n\
             {extra}\n\
             touch \"stray-$$\"\n\
             echo $planted $strays \"$3\"\n"
        );
        bin.write("tidy", &script);
        let path = bin.root().join("tidy");
        fs::set_permissions(&path, Permissions::from_mode(0o755)).unwrap();
        path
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
        Planting { fixture, placement: placement.into(), text: "fn a() {}\n".to_owned() }
    }

    // Goal: plantings shared out among threads come back at their own index, each run in a
    // tree that holds its planting and nothing that another planting's run left there, so that
    // the outcomes on one thread and on four are equal, byte for byte. The pristine tree stays
    // as it was, and no copy is left in the work directory.
    #[test]
    fn plantings_on_threads_come_back_the_same_in_their_order() {
        let head = Scratch::new("ratchet-corpus-threads-head");
        head.write("kept.rs", "fn kept() {}\n");
        let bin = Scratch::new("ratchet-corpus-threads-bin");
        let head_xtask = stand_in(&bin, "");
        let fixtures = [firing(), passing()];
        let corpus = Corpus { pristine: head.root(), head_xtask: &head_xtask, fixtures: &fixtures };
        let plantings: Vec<Planting> = (0..24_usize)
            .map(|index| planting(index.rem_euclid(2), &format!("d{index}/p{index}.rs")))
            .collect();
        let work = Scratch::new("ratchet-corpus-threads-work");
        let alone = run_plantings(&corpus, &plantings, work.root(), 1);
        let shared = run_plantings(&corpus, &plantings, work.root(), 4);
        assert_eq!(alone, shared, "the outcomes do not depend on the threads");
        let runs: Vec<Run> = shared
            .into_iter()
            .flat_map(|outcome| match outcome {
                Outcome::Ran(runs) => runs,
                Outcome::NotPlanted(why) | Outcome::NotRestored(_, why) => panic!("{why}"),
            })
            .collect();
        let expected: Vec<(String, &str)> = plantings
            .iter()
            .flat_map(|planting| {
                let placement = planting.placement.to_string_lossy().into_owned();
                let modes: &[&str] =
                    if planting.fixture == 0 { &["file", "tree"] } else { &["file"] };
                modes.iter().map(move |mode| (placement.clone(), *mode))
            })
            .collect();
        let recorded: Vec<(String, &str)> =
            runs.iter().map(|run| (run.placement.clone(), run.mode.as_str())).collect();
        assert_eq!(recorded, expected);
        // A tree run sees only the stray file that its own planting's file run left; a file run
        // is given its planted file.
        for run in &runs {
            let printed: Vec<&str> = run.stdout.split_whitespace().collect();
            let strays = if run.mode == "tree" { "1" } else { "0" };
            assert_eq!((run.exit, printed.get(..2)), (Some(0), Some(["1", strays].as_slice())));
            let path = printed.get(2).expect("the stand-in prints its path");
            assert!(run.mode == "tree" || path.ends_with(&run.placement), "{run:?}");
        }
        let left = tree::entries(work.root()).unwrap();
        assert!(left.is_empty(), "every copy is removed: {left:?}");
        let pristine = tree::entries(head.root()).unwrap();
        assert_eq!(pristine.keys().collect::<Vec<_>>(), ["kept.rs"], "the pristine tree is kept");
    }

    // Goal: a planting that cannot be planted is a failure at its own index, with a reason that
    // names its fixture, and the other plantings still run. No copy is left.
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
        let outcomes = run_plantings(&corpus, &plantings, work.root(), 2);
        let kinds: Vec<&str> = outcomes
            .iter()
            .map(|outcome| match outcome {
                Outcome::Ran(_) => "ran",
                Outcome::NotPlanted(_) => "not planted",
                Outcome::NotRestored(..) => "not restored",
            })
            .collect();
        assert_eq!(kinds, ["ran", "not planted", "ran"]);
        let Some(Outcome::NotPlanted(reason)) = outcomes.get(1) else {
            panic!("the second planting is not planted: {outcomes:?}");
        };
        assert!(reason.starts_with("cannot plant a.passes.fixture"), "{reason}");
        let left = tree::entries(work.root()).unwrap();
        assert!(left.is_empty(), "every copy is removed: {left:?}");
    }

    // Goal: a planting whose tree cannot be put back, here because the head's tidy wrote into
    // a directory that planting created, is recorded with its runs and as a failure of the
    // phase; the next planting still runs, and no copy is left.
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
        record(run_plantings(&corpus, &plantings, work.root(), 2), &mut observed);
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
            mode: mode.to_owned(),
            exit,
            stdout: String::new(),
            stderr: stderr.to_owned(),
            files: BTreeMap::new(),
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
