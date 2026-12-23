//! The lint corpus, and the dylint half of the end-to-end check.
//!
//! Every UI case under the base's `lints/ui/` is a case written down. The ratchet compiles the
//! base's cases as targets of one scratch package, once with the base's lint library and once
//! with the head's (`cargo dylint --path`), and reads the diagnostics as JSON, which names the
//! lint of each. The base's run must reproduce the locations in the base's `.stderr` files,
//! which the base's own UI test compares exactly; otherwise the harness is not trusted and the
//! ratchet stops. Then:
//!
//! - **corpus:** every `(lint, line, column)` that the base's library reports, the head's library
//!   reports too, at the same level. More diagnostics are a tightening.
//! - **end to end:** each case is planted with a random name in a crate drawn from the head tree,
//!   and the head's own `cargo xtask dylint` must report every one of those locations. This catches
//!   a head whose wrapper or workspace no longer lints a crate. A case is planted where cargo
//!   compiles it as the UI test does: as an example, or as a benchmark if it is a test harness. A
//!   probe, a recursive function, is planted in a crate's `tests/` too, and the head's `xtask
//!   dylint` must report what the base's library reports on it there, so that a head that stops
//!   linting integration tests fails too. Only the case's file is planted, so a case is expected to
//!   report there only what its own compilation reported in that file, not what it reported in a
//!   module file it declares, nor what another case's compilation reported in its file. The cases
//!   that report an error are planted together with the others in their directory, such as
//!   `crates/solver/examples`, never two at one path, and `xtask dylint` runs once on each
//!   directory's, so that a run's exit is that directory's; the probe, alone in its `tests/`, and
//!   each case that reports no error run alone. Each planting is judged on what its run reports at
//!   its own path (ADR-20261216-0922). Cargo compiles each planting as a crate of its own, so no
//!   planting can change, through the compiler, what a lint reports on another.
//! - **head cases:** the head's library, run through this harness on the head's own cases, must
//!   reproduce the head's `.stderr` files as the base's must reproduce the base's: each located
//!   error there is a diagnostic of the run, and each diagnostic of a declared lint is located
//!   there. A declared lint's diagnostics are judged at every level; notes, and the run's
//!   diagnostics without a lint code, are left to the UI test. Otherwise a new or changed case that
//!   the UI test and this harness compile differently would merge, and the base check above would
//!   stop every later PR below `lints/` (ADR-20261202-1304). A mismatch is a finding on the PR; on
//!   a case the PR left as in the base, its message says that the base may be broken, or that the
//!   PR's change to the library changed the case's output.
//!
//! The head's library and xtask run in one job ([`observe`]), each run of the library under a
//! random package name of its own. The base's library runs in the judging job, on the base's
//! own checkout ([`judge`]).

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Output;
use std::{fs, io};

use super::cuts::Cut;
use super::escapes::without_escapes;
use super::observations::{Covered, Observations, Run};
use super::plant::Rng;
use super::tree::{Scratch, is_plain_relative};
use super::{Check, Compared, Finding, Readied, Step, Tools, Verdict};
use crate::dylint;
use crate::json::{self, Value};
use crate::tidy::lints;

/// Where the UI cases live, relative to the root.
pub(crate) const UI_DIRECTORY: &str = "lints/ui";

/// The header line of a UI case that passes flags to the compiler.
const COMPILE_FLAGS: &str = "// compile-flags:";

/// The one compiler flag that UI cases use: compile the case as a test harness.
const TEST_FLAG: &str = "--test";

/// Where a case that is not a test harness is planted in a crate: `cargo check --all-targets`
/// compiles an example as a program, as the UI test compiles the case.
const EXAMPLES: &str = "examples";

/// Where a test-harness case is planted in a crate: `cargo check --all-targets` compiles a
/// benchmark with `--test`, as the UI test compiles the case, so its `#[test]` functions are
/// linted. Not `tests/`, because the lints treat a whole integration test as test code.
const BENCHES: &str = "benches";

/// Where the probe is planted in a crate: cargo compiles a file there as an integration test,
/// which `--all-targets` selects and `--lib --bins --examples --benches` does not.
const TESTS: &str = "tests";

/// An integration test that the base's lints report whatever they do with test code: a
/// recursive function outside any test, which `nami_recursion` reports (ADR-0006). The end to
/// end check plants it in a crate's `tests/` beside the UI cases, which are planted only as
/// examples and benchmarks, and the head's `cargo xtask dylint` must report what the base's
/// library reports on it. Otherwise the head no longer lints integration tests, as when its
/// wrapper narrows `--all-targets`.
const PROBE: &str = r#"//! Planted by `cargo xtask ratchet` in an integration test.

fn countdown(n: u32) -> u32 {
    if n == 0 { 0 } else { countdown(n - 1) }
}

// Goal: calls `countdown`, so that it is not dead code.
#[test]
fn counts_down() {
    assert_eq!(countdown(3), 0, "counts down to zero");
}
"#;

/// The probe's file in the package that the base's library runs on: in `tests/` below the
/// package root, so that the lints see an integration test, as they do in a crate.
const PROBE_FILE: &str = "tests/probe.rs";

/// The probe's target name in that package. A UI case's name has no `-` ([`cases`]), so no case
/// takes it.
const PROBE_TARGET: &str = "ratchet-probe";

/// The subject of the probe's end-to-end run, and the place of its findings: the wrapper whose
/// target selection decides whether dylint checks integration tests.
const PROBE_SUBJECT: &str = "xtask/src/dylint.rs";

/// The edition the UI cases are compiled with: nami's, which the lint library's UI test passes
/// as `--edition=2024` in `lints/src/lib.rs`. `dylint_testing` passes no edition of its own for
/// a directory of cases, which rustc then compiles as edition 2015. The head-cases check finds a
/// head whose UI test and this harness disagree on a case (ADR-20261202-1304).
const UI_EDITION: &str = "2024";

/// What the random package name of the head's own cases mixes into the seed: "head" in ASCII.
/// A stream of its own, so that drawing the name moves none of the placements the judge draws
/// again ([`plan`]), and the head's library cannot tell this run from the base cases' run by
/// the package name it compiles (ADR-0022, point 4).
const HEAD_CASES_STREAM: u64 = 0x6865_6164;

/// The mode of the run of the head's library on the head's own cases.
const HEAD_CASES: &str = "head-cases";

/// Lines of a failing tool's output that a finding quotes.
const QUOTED_LINES: usize = 12;

/// What the lint corpus's stream of placements mixes into the seed: "lint" in ASCII.
const LINT_STREAM: u64 = 0x6C69_6E74;

/// One UI case of the base.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UiCase {
    /// The file name without `.rs`, which is also the target name.
    pub stem: String,
    /// True if the case is compiled as a test harness (`// compile-flags: --test`).
    pub is_test: bool,
    /// The case's source.
    pub text: String,
    /// The expected compiler output, empty if the case has no `.stderr` file.
    pub stderr: String,
}

/// One diagnostic of a lint, at its primary location.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Diagnostic {
    /// The cargo target whose compilation reported it: a UI case's name, or the probe's. A case
    /// that declares a module in a file of its own reports there too, under its own name.
    pub target: String,
    /// The file it points at, relative to the package or workspace.
    pub file: String,
    /// One-based line.
    pub line: u32,
    /// One-based column.
    pub column: u32,
    /// The lint's name, such as `nami_recursion`.
    pub lint: String,
    /// `error` or `warning`.
    pub level: String,
}

/// A diagnostic as the compiler prints it for people: a `level: message` line, then
/// `--> path:line:column`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Located {
    /// `error` or `warning`.
    pub level: String,
    /// The path after `-->`, as printed, without escape sequences.
    pub path: String,
    /// One-based line.
    pub line: u32,
    /// One-based column.
    pub column: u32,
}

/// Every UI case of the tree at `root`, sorted by name; `side` names the tree in errors.
///
/// # Errors
///
/// Returns what is wrong if `lints`, `lints/ui` or a case is a symbolic link, which the judge
/// never follows (ADR-0022), if `lints/ui` holds anything but regular files `<name>.rs` and
/// `<name>.stderr` (a directory, for one, whose cases the UI test compiles too), or if a case
/// cannot be read, has a name that is not a target name, or passes a compiler flag that the
/// ratchet cannot reproduce.
pub(crate) fn cases(root: &Path, side: &str) -> Result<Vec<UiCase>, String> {
    assert!(side == "base" || side == "head", "a side is the base or the head: {side}");
    let directory = root.join(UI_DIRECTORY);
    // The judge reads the head's cases too, and never follows a link (ADR-0022).
    for linked in ["lints", UI_DIRECTORY] {
        if fs::symlink_metadata(root.join(linked)).is_ok_and(|meta| meta.is_symlink()) {
            return Err(format!("the {side}'s {linked} is a symbolic link"));
        }
    }
    let mut listed: Vec<(String, fs::FileType)> = Vec::new();
    let entries = fs::read_dir(&directory)
        .map_err(|error| format!("cannot read the {side}'s {UI_DIRECTORY}: {error}"))?;
    for read in entries {
        let unreadable = |error: io::Error| format!("cannot read {UI_DIRECTORY}: {error}");
        let entry = read.map_err(unreadable)?;
        // The entry's own type: a symbolic link is not followed.
        let kind = entry.file_type().map_err(unreadable)?;
        listed.push((entry.file_name().to_string_lossy().into_owned(), kind));
    }
    listed.sort_by(|first, second| first.0.cmp(&second.0));
    for (name, kind) in &listed {
        check_ui_entry(side, name, *kind)?;
    }
    let names: Vec<String> = listed.into_iter().map(|(name, _)| name).collect();
    let mut found = Vec::new();
    for stem in names.iter().filter_map(|name| name.strip_suffix(".rs")) {
        let is_target_name =
            stem.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if stem.is_empty() || !is_target_name {
            return Err(format!("the {side}'s {UI_DIRECTORY}/{stem}.rs is not a target name"));
        }
        let source = format!("{UI_DIRECTORY}/{stem}.rs");
        let text = super::source::read_optional(root, &source)?
            .ok_or_else(|| format!("{source} is gone while it is read"))?;
        let expected = format!("{UI_DIRECTORY}/{stem}.stderr");
        let stderr = super::source::read_optional(root, &expected)?.unwrap_or_default();
        let is_test = is_test_case(&text).map_err(|flags| {
            format!(
                "{UI_DIRECTORY}/{stem}.rs passes `{flags}`; the ratchet knows only `{TEST_FLAG}`"
            )
        })?;
        found.push(UiCase { stem: stem.to_owned(), is_test, text, stderr });
    }
    assert!(
        found.windows(2).all(|pair| matches!(pair, [first, second] if first.stem < second.stem)),
        "the cases are sorted by name, each once"
    );
    Ok(found)
}

/// Refuses an entry of `lints/ui` that is anything but a regular file named `<name>.rs` or
/// `<name>.stderr`; the ratchet reads only those. The UI test (`compiletest_rs` 0.11, below
/// `dylint_testing`) also compiles the `.rs` files in a subdirectory other than `auxiliary`,
/// following a symbolic link to one whatever its name, and runs no case at all when a file
/// `compiletest-ignore-dir` is there, so such an entry would escape the ratchet's judgement.
fn check_ui_entry(side: &str, name: &str, kind: fs::FileType) -> Result<(), String> {
    assert!(side == "base" || side == "head", "a side is the base or the head: {side}");
    assert!(!name.is_empty(), "an entry's name is one component: {name}");
    assert!(!name.contains('/'), "an entry's name is one component: {name}");
    let is_read_name =
        matches!(Path::new(name).extension().and_then(|e| e.to_str()), Some("rs" | "stderr"));
    let what = if kind.is_symlink() {
        "goes through a symbolic link, which the judge never follows"
    } else if kind.is_dir() {
        "is a directory, whose cases the UI test may compile but the ratchet does not read"
    } else if kind.is_file() && is_read_name {
        return Ok(());
    } else {
        "is neither a case nor a case's expected output, which the ratchet does not read"
    };
    Err(format!(
        "the {side}'s {UI_DIRECTORY}/{name} {what}: keep only cases `<name>.rs` and their \
         `<name>.stderr`, as regular files directly in {UI_DIRECTORY}"
    ))
}

/// True if the case asks to be compiled as a test harness. An error names flags the ratchet
/// cannot reproduce.
fn is_test_case(text: &str) -> Result<bool, String> {
    let mut is_test = false;
    for line in text.lines() {
        let Some(flags) = line.trim().strip_prefix(COMPILE_FLAGS) else {
            continue;
        };
        for flag in flags.split_whitespace() {
            if flag != TEST_FLAG {
                return Err(flags.trim().to_owned());
            }
            is_test = true;
        }
    }
    Ok(is_test)
}

/// The diagnostics that `cargo --message-format=json` printed for lints: messages with a lint
/// code, a primary span and the name of the target compiled. Other lines are skipped.
#[must_use]
pub(crate) fn parse_json(text: &str) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    for line in text.lines().filter(|line| line.starts_with('{')) {
        let Ok(value) = json::parse(line) else {
            continue;
        };
        if value.get("reason").and_then(Value::as_str) != Some("compiler-message") {
            continue;
        }
        let name = value.get("target").and_then(|compiled| compiled.get("name"));
        let Some(target) = name.and_then(Value::as_str) else {
            continue;
        };
        let message = value.get("message");
        if let Some(diagnostic) =
            message.and_then(|found_message| diagnostic_of(found_message, target))
        {
            found.push(diagnostic);
        }
    }
    found
}

/// The diagnostic in a compiler message of the compilation of `target`, located at its primary
/// span; `None` without a lint.
fn diagnostic_of(message: &Value, target: &str) -> Option<Diagnostic> {
    let lint = message.get("code")?.get("code")?.as_str()?.to_owned();
    let level = message.get("level")?.as_str()?.to_owned();
    let spans = message.get("spans")?.as_array()?;
    let primary = spans.iter().find(|span| span.get("is_primary") == Some(&Value::Bool(true)))?;
    let number = |key: &str| match primary.get(key) {
        Some(Value::Number(digits)) => digits.parse::<u32>().ok(),
        _ => None,
    };
    let file = primary.get("file_name")?.as_str()?.to_owned();
    Some(Diagnostic {
        target: target.to_owned(),
        file,
        line: number("line_start")?,
        column: number("column_start")?,
        lint,
        level,
    })
}

/// The diagnostics with a location in compiler output written for people, such as a UI case's
/// `.stderr` or what `cargo dylint` prints, in color or not: the ratchet runs its tools without
/// color, but a head's xtask could still print some.
#[must_use]
pub(crate) fn parse_located(text: &str) -> Vec<Located> {
    let plain = without_escapes(text);
    let mut found = Vec::new();
    let mut level: Option<&str> = None;
    for line in plain.lines() {
        if line.starts_with("error: ") || line.starts_with("error[") {
            level = Some("error");
        } else if line.starts_with("warning: ") || line.starts_with("warning[") {
            level = Some("warning");
        } else if let Some(location) = line.trim_start().strip_prefix("--> ")
            && let Some(current) = level.take()
            && let Some((path, line_number, column)) = split_location(location)
        {
            found.push(Located { level: current.to_owned(), path, line: line_number, column });
        } else {
            // Any other line of a diagnostic, a location with no diagnostic before it, or a
            // location that does not parse.
        }
    }
    found
}

/// Splits `path:line:column`.
fn split_location(location: &str) -> Option<(String, u32, u32)> {
    let (rest, column) = location.trim().rsplit_once(':')?;
    let (path, line) = rest.rsplit_once(':')?;
    Some((path.to_owned(), line.parse().ok()?, column.parse().ok()?))
}

/// The phases of `observe` for [`Step::LintHeadCases`], [`Step::LintLibrary`] and
/// [`Step::LintCases`]: runs the head's lint library on the head's own UI cases and on the
/// base's, and the head's `cargo xtask dylint` on the base cases, each planted in a crate drawn
/// from the head tree, and the probe, planted in a crate's `tests/`: once on those of each
/// directory that report an error, together, and once on each case that reports none
/// ([`shared_runs`]), into `observed`. Runs head code; judges nothing. What fails is recorded as
/// its phase's failure, and the other phases, and the runs gathered, are kept.
pub(crate) fn observe(compared: &Compared<'_>, readied: Readied<'_>, observed: &mut Observations) {
    let Compared { base, head, tools } = *compared;
    let Readied { copied, built } = readied;
    observe_head_cases(head, tools, observed);
    let cases = match cases(base, "base") {
        Ok(cases) => cases,
        Err(reason) => {
            observed.fail(Step::LintLibrary, &reason);
            return observed.fail(Step::LintCases, reason);
        }
    };
    if cases.is_empty() {
        return;
    }
    let crates = copied.clone().and_then(|copy| plant_crates(copy.root()));
    let (name, drawn) = plan(&cases, crates, &mut rng(observed.seed));
    let package = tools.work.join("ui-head");
    let ran = write_package(&package, &name, &cases)
        .map_err(|error| format!("cannot write {}: {error}", package.display()))
        .and_then(|()| run_library(tools, head, "head", &package));
    match super::observing(tools, Step::LintLibrary, ran) {
        Ok((output, other)) => observed.runs.push(Run {
            subject: UI_DIRECTORY.to_owned(),
            placement: String::new(),
            covers: Vec::new(),
            mode: "library".to_owned(),
            exit: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: other,
        }),
        Err(reason) => observed.fail(Step::LintLibrary, reason),
    }
    // The head's `xtask dylint` builds the head's library without `--locked` too.
    let ready = drawn
        .and_then(|placed| copied.and_then(|copy| built.map(|xtask| (placed, copy, xtask))))
        .and_then(|parts| check_lock(tools, head, "head").map(|()| parts));
    let (placements, scratch, head_xtask) = match super::observing(tools, Step::LintCases, ready) {
        Ok(parts) => parts,
        Err(reason) => return observed.fail(Step::LintCases, reason),
    };
    let texts = cases.iter().map(|case| case.text.as_str()).chain([PROBE]);
    let planted: Vec<(Covered, &str)> = drawn_plantings(&cases, &placements).zip(texts).collect();
    assert_eq!(planted.len(), cases.len() + 1, "each case is planted, and the probe");
    let sites: Vec<Covered> = planted.iter().map(|(covered, _)| covered.clone()).collect();
    let alone: Vec<bool> =
        cases.iter().map(|case| !reports_an_error(case)).chain([false]).collect();
    let dylint = Dylint { scratch, head_xtask, tools };
    for held in shared_runs(&sites, &alone) {
        let chosen: Vec<&(Covered, &str)> =
            held.iter().filter_map(|index| planted.get(*index)).collect();
        dylint.run(&chosen, observed);
    }
}

/// What the end-to-end check plants, in the order the seed draws it: each case, as its file
/// below [`UI_DIRECTORY`] at its placement, then the probe, as [`PROBE_SUBJECT`] at its own.
fn drawn_plantings<'drawn>(
    cases: &'drawn [UiCase],
    placements: &'drawn Placements,
) -> impl Iterator<Item = Covered> + 'drawn {
    assert_eq!(cases.len(), placements.cases.len(), "one placement per case");
    assert!(!placements.probe.is_empty(), "the probe has a placement");
    let of_cases = cases.iter().zip(&placements.cases).map(|(case, placement)| Covered {
        subject: format!("{UI_DIRECTORY}/{}.rs", case.stem),
        placement: placement.clone(),
    });
    let probe = Covered { subject: PROBE_SUBJECT.to_owned(), placement: placements.probe.clone() };
    of_cases.chain([probe])
}

/// The runs of the head's `cargo xtask dylint` that `plantings` go in, each the indices of its
/// plantings in their order (ADR-20261216-0922, point 1). A planting that `alone` marks, a case
/// that reports no error ([`reports_an_error`]), goes in a run of its own, after the shared ones.
/// Each other goes in the first shared run whose plantings are all in its directory, such as
/// `crates/solver/examples`, and none at its path ([`super::corpus::clashes`]), or else in a new
/// one, so that each run's exit is its directory's (point 3). Each planted case is a crate of its
/// own, so what a lint reports needs no run of its own (point 4).
fn shared_runs(plantings: &[Covered], alone: &[bool]) -> Vec<Vec<usize>> {
    assert_eq!(plantings.len(), alone.len(), "each planting is marked shared or alone");
    let site = |index: &usize| plantings.get(*index).map(|planting| Path::new(&planting.placement));
    let mut runs: Vec<Vec<usize>> = Vec::new();
    let mut solo: Vec<Vec<usize>> = Vec::new();
    for (index, (planting, by_itself)) in plantings.iter().zip(alone).enumerate() {
        if *by_itself {
            solo.push(vec![index]);
            continue;
        }
        let path = Path::new(&planting.placement);
        let beside = |other: &Path| other.parent() == path.parent();
        let fits = |other: &Path| beside(other) && !super::corpus::clashes(other, path);
        let free = runs.iter().position(|held| held.iter().filter_map(site).all(fits));
        match free.and_then(|position| runs.get_mut(position)) {
            Some(held) => held.push(index),
            None => runs.push(vec![index]),
        }
    }
    runs.extend(solo);
    assert_eq!(runs.iter().map(Vec::len).sum::<usize>(), plantings.len(), "each goes in one run");
    let ordered = |held: &Vec<usize>| {
        held.windows(2).all(|pair| matches!(pair, [first, second] if first < second))
    };
    assert!(runs.iter().all(ordered), "a run holds its plantings in their order");
    runs
}

/// The phase of `observe` for [`Step::LintHeadCases`]: runs the head's lint library on the
/// head's own UI cases, as the judge's [`HEAD_CASES`] run. A head without cases, or whose cases
/// cannot be read, records nothing: the judge reads the same tree, expects no run then, and
/// reports cases it cannot read as a finding.
fn observe_head_cases(head: &Path, tools: &Tools<'_>, observed: &mut Observations) {
    assert!(head.is_absolute(), "the head tree has an absolute path");
    let package = tools.work.join("ui-head-cases");
    let name = Rng::new(observed.seed ^ HEAD_CASES_STREAM).stem();
    let ran = cases(head, "head").map_or(Ok(None), |cases| {
        if cases.is_empty() {
            return Ok(None);
        }
        write_package(&package, &name, &cases)
            .map_err(|error| format!("cannot write {}: {error}", package.display()))?;
        // The same target directory as the run on the base's cases, so that the library is
        // built once; the two packages differ in name and path.
        run_library(tools, head, "head", &package).map(Some)
    });
    match super::observing(tools, Step::LintHeadCases, ran) {
        Ok(None) => {}
        Ok(Some((output, other))) => observed.runs.push(Run {
            subject: UI_DIRECTORY.to_owned(),
            placement: String::new(),
            covers: Vec::new(),
            mode: HEAD_CASES.to_owned(),
            exit: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: other,
        }),
        Err(reason) => observed.fail(Step::LintHeadCases, reason),
    }
}

/// The head package's random name, and where each case is planted: a crate of `crates` and a
/// random file name, drawn from `rng`, in the directory of [`directory_of`], and the probe in
/// [`TESTS`]; or why the crates are not known. The judge draws them again; the name is drawn first,
/// so that the head's library runs under it whatever the crates.
fn plan(
    cases: &[UiCase],
    crates: Result<Vec<String>, String>,
    rng: &mut Rng,
) -> (String, Result<Placements, String>) {
    let name = rng.stem();
    let placements = crates.map(|directories| {
        let mut place = |directory: &str| {
            let crate_directory = rng.pick(&directories);
            format!("{crate_directory}/{directory}/{}.rs", rng.stem())
        };
        let of_cases: Vec<String> = cases.iter().map(|case| place(directory_of(case))).collect();
        assert_eq!(of_cases.len(), cases.len(), "one placement per case");
        // Drawn last, so that the cases' placements are those drawn without the probe.
        let probe = place(TESTS);
        Placements { cases: of_cases, probe }
    });
    (name, placements)
}

/// Where the end-to-end check plants each case, and the probe.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Placements {
    /// One placement per case, in the order of the cases.
    cases: Vec<String>,
    /// The probe's placement, in a crate's [`TESTS`].
    probe: String,
}

/// The directory of a crate that `case` is planted in: [`BENCHES`] for a test harness,
/// [`EXAMPLES`] otherwise.
fn directory_of(case: &UiCase) -> &'static str {
    if case.is_test { BENCHES } else { EXAMPLES }
}

/// True if the base's `.stderr` of `case` locates an error in the case's own file, the one file
/// that is planted. The observer and the judge read the same base cases, so they agree. A case
/// without one runs alone, so that its run's exit is its own: in a shared run, the others'
/// errors would explain a failing exit (ADR-20261216-0922, point 3).
fn reports_an_error(case: &UiCase) -> bool {
    assert!(!case.stem.is_empty(), "a case has a name");
    assert!(!case.stem.contains('/'), "a case's name is a file name: {}", case.stem);
    let own = format!("{}.rs", case.stem);
    let in_own_file = |entry: &Located| entry.path.strip_prefix("$DIR/") == Some(own.as_str());
    parse_located(&case.stderr).iter().any(|entry| entry.level == "error" && in_own_file(entry))
}

/// The crates of the tree at `root` that a case can be planted in: `crates/<name>` with a
/// manifest.
fn plant_crates(root: &Path) -> Result<Vec<String>, String> {
    let entries =
        super::tree::entries(root).map_err(|error| format!("cannot list the tree: {error}"))?;
    let crates: Vec<String> = entries
        .keys()
        .filter_map(|path| path.strip_suffix("/Cargo.toml"))
        .filter(|directory| directory.starts_with("crates/") && directory.matches('/').count() == 1)
        .map(str::to_owned)
        .collect();
    if crates.is_empty() {
        return Err("the head has no crate under crates/ to plant the lint cases in".to_owned());
    }
    Ok(crates)
}

/// The head's `cargo xtask dylint`, run on a scratch copy of the head tree.
struct Dylint<'a> {
    /// The scratch copy of the head tree, where the plantings of each run are planted.
    scratch: &'a Scratch,
    /// The head's xtask binary.
    head_xtask: &'a Path,
    /// The cargo to run, and the work directory for the build.
    tools: &'a Tools<'a>,
}

impl Dylint<'_> {
    /// Plants each of `plantings`, a case or the probe with its text, in the scratch tree, runs
    /// the head's `cargo xtask dylint` there once, and takes them out again, the last first, into
    /// `observed`. The run records the plantings it held ([`Run::covers`]). A planting that
    /// cannot be planted, a tree that cannot be restored and an xtask that cannot be run are
    /// failures of [`Step::LintCases`]; the others still run, and a run is kept.
    fn run(&self, plantings: &[&(Covered, &str)], observed: &mut Observations) {
        let Self { scratch, head_xtask, tools } = *self;
        assert!(!plantings.is_empty(), "a run plants something");
        let paths: Vec<&Path> =
            plantings.iter().map(|(covered, _)| Path::new(&covered.placement)).collect();
        let clash = paths.iter().enumerate().any(|(index, first)| {
            paths.iter().skip(index + 1).any(|second| super::corpus::clashes(first, second))
        });
        assert!(!clash, "a run never plants two at one path, nor one in a directory of another");
        let directories: BTreeSet<Option<&Path>> = paths.iter().map(|path| path.parent()).collect();
        assert_eq!(directories.len(), 1, "a run plants in one directory");
        let mut planted = Vec::new();
        for (covered, text) in plantings {
            match scratch.plant(Path::new(&covered.placement), text) {
                Ok(done) => planted.push((covered, done)),
                Err(error) => observed.fail(
                    Step::LintCases,
                    format!("cannot plant {} at {}: {error}", covered.subject, covered.placement),
                ),
            }
        }
        if planted.is_empty() {
            return;
        }
        let mut command = super::command(head_xtask, scratch.root());
        let _command = command
            .arg("dylint")
            .env("CARGO", &tools.cargo)
            .env("CARGO_TARGET_DIR", tools.work.join("end-to-end-target"));
        let launched = command.output();
        let covers: Vec<Covered> = planted.iter().map(|(covered, _)| (*covered).clone()).collect();
        for (_, done) in planted.into_iter().rev() {
            if let Err(error) = done.remove() {
                observed.fail(Step::LintCases, format!("cannot restore the scratch tree: {error}"));
            }
        }
        match launched {
            Ok(output) => observed.runs.push(Run {
                subject: UI_DIRECTORY.to_owned(),
                placement: String::new(),
                covers,
                mode: "dylint".to_owned(),
                exit: output.status.code(),
                stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            }),
            Err(error) => {
                observed.fail(Step::LintCases, format!("cannot run the head's xtask: {error}"));
            }
        }
    }
}

/// The random stream of the lint corpus's placements, from the observed seed: a stream of its
/// own, apart from the tidy corpus's ([`super::corpus::rng`]), so that the lint cases are drawn
/// whatever the tidy corpus could not draw.
#[must_use]
pub(crate) fn rng(seed: u64) -> Rng {
    Rng::new(seed ^ LINT_STREAM)
}

/// What the lint corpus's steps share: the base's cases, where each is planted or why that is
/// not known, and what the base's library reports on them and on the probe.
struct Setup {
    /// The base's UI cases.
    cases: Vec<UiCase>,
    /// Where each case and the probe are planted, or why the crates are not known.
    placements: Result<Placements, String>,
    /// What the base's library reports on the cases: what the head's must report too.
    expected: Vec<Diagnostic>,
    /// What the base's library reports on the [`PROBE`] in [`PROBE_FILE`]: what the head's
    /// `xtask dylint` must report on it in a crate's `tests/`.
    probe: Vec<Diagnostic>,
}

/// Why the lint steps skip when the lint corpus could not be read.
const NO_CORPUS: &str = "the base's lint corpus is not known; the lint-corpus step says why";

/// Judges the recorded lint runs in four steps: [`Step::LintCorpus`] reads the base's cases and
/// runs the base's library here on them, which gives what must be reported; then
/// [`Step::LintLibrary`] judges the head's library on them, [`Step::LintCases`] the head's
/// `xtask dylint` on each placed case and on the probe, each on the run that held it, and
/// [`Step::LintHeadCases`] the head's library on the head's own cases. Each records its findings
/// as it finds them, and a broken library run leaves the placed cases to be judged.
/// `lint_tooling` says whether anything below `lints/`, or the dylint wrapper, changed: if
/// nothing did, they skip; without `observations` of these trees, they find nothing.
pub(crate) fn judge(
    compared: &Compared<'_>,
    observations: Option<&Observations>,
    lint_tooling: LintTooling,
    verdict: &mut Verdict,
) {
    let tools = compared.tools;
    let changed = lint_tooling == LintTooling::Changed;
    let setup = corpus_step(compared, observations, lint_tooling, verdict);
    if !changed {
        verdict.notes.push("Lint checks skipped: nothing below `lints/` changed.".to_owned());
    }
    library_step(observations, setup.as_ref(), tools, verdict);
    cases_step(observations, setup.as_ref(), tools, verdict);
    head_cases_step(compared, observations, lint_tooling, verdict);
    assert!(setup.is_none() || changed, "the lint corpus is read only when lints changed");
}

/// Whether anything below `lints/` changed, which the lint steps check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LintTooling {
    /// Something below `lints/` changed, or the scope is not known.
    Changed,
    /// Nothing below `lints/` changed: the lint steps skip.
    Unchanged,
}

/// The step [`Step::LintCorpus`]: the base's cases, their placements drawn again, and the
/// base library's diagnostics, or `None` if they are not known. Placements that cannot be
/// drawn leave the library to be judged; only the placed cases need them.
fn corpus_step(
    compared: &Compared<'_>,
    observed: Option<&Observations>,
    lint_tooling: LintTooling,
    verdict: &mut Verdict,
) -> Option<Setup> {
    let Compared { base, head, tools } = *compared;
    verdict.enter(Step::LintCorpus);
    if lint_tooling == LintTooling::Unchanged {
        verdict.skip(Step::LintCorpus, "nothing below `lints/` changed");
        return None;
    }
    let Some(observations) = observed else {
        verdict.skip(Step::LintCorpus, super::NO_OBSERVATIONS);
        return None;
    };
    verdict.reach(Step::LintCorpus, tools);
    let cases = match verdict.inject(Step::LintCorpus, tools, cases(base, "base")) {
        Ok(cases) if cases.is_empty() => {
            let reason = format!("the base has no UI cases in {UI_DIRECTORY}");
            verdict.fail(Step::LintCorpus, reason);
            return None;
        }
        Ok(cases) => cases,
        Err(reason) => {
            verdict.fail(Step::LintCorpus, reason);
            return None;
        }
    };
    let placements = plan(&cases, plant_crates(head), &mut rng(observations.seed)).1;
    match base_expectations(base, &cases, tools) {
        Ok((expected, probe)) => Some(Setup { cases, placements, expected, probe }),
        Err(reason) => {
            verdict.fail(Step::LintCorpus, reason);
            None
        }
    }
}

/// The step [`Step::LintLibrary`]: every diagnostic of the base's library on its cases, the
/// head's library reports too. A run whose exit code disagrees with what it printed shows
/// nothing, and fails the step.
fn library_step(
    observed: Option<&Observations>,
    prepared: Option<&Setup>,
    tools: &Tools<'_>,
    verdict: &mut Verdict,
) {
    verdict.enter(Step::LintLibrary);
    let (Some(observations), Some(setup)) = (observed, prepared) else {
        return verdict.skip(Step::LintLibrary, NO_CORPUS);
    };
    verdict.reach(Step::LintLibrary, tools);
    for reason in observations.failures_of(Step::LintLibrary) {
        verdict.fail(Step::LintLibrary, format!("observing failed: {reason}"));
    }
    let run = observations.runs_of(UI_DIRECTORY, "library").next();
    let missing = "the observations hold no run of the head's lint library";
    let library = match verdict.inject(Step::LintLibrary, tools, run.ok_or(missing)) {
        Ok(library) => library,
        Err(reason) => return verdict.fail(Step::LintLibrary, reason),
    };
    let reported = parse_json(&library.stdout);
    let errors = reported.iter().filter(|diagnostic| diagnostic.level == "error").count();
    if let Err(reason) = exits_agree("the head's lint library", library.exit, errors) {
        return verdict.fail(Step::LintLibrary, reason);
    }
    verdict.ran(Check::LintCorpus);
    for finding in missing_diagnostics(&setup.expected, &reported, &library.stderr) {
        verdict.record(finding);
    }
}

/// The step [`Step::LintCases`]: the head's `xtask dylint` reports each placed case's
/// diagnostics, and the probe's in a crate's `tests/`, each planting judged on the run that held
/// it (ADR-20261216-0922, point 2). Each finding is recorded as its planting is judged; a
/// planting without its run, a run that cannot be read, a run that holds what the seed does not
/// draw or that holds plantings of two directories, a case that reports no error beside other
/// plantings (point 3), and a recorded run on which no drawn planting is judged each fail the
/// step, and the others are judged on.
fn cases_step(
    observed: Option<&Observations>,
    prepared: Option<&Setup>,
    tools: &Tools<'_>,
    verdict: &mut Verdict,
) {
    verdict.enter(Step::LintCases);
    let (Some(observations), Some(setup)) = (observed, prepared) else {
        return verdict.skip(Step::LintCases, NO_CORPUS);
    };
    verdict.reach(Step::LintCases, tools);
    for reason in observations.failures_of(Step::LintCases) {
        verdict.fail(Step::LintCases, format!("observing failed: {reason}"));
    }
    let placements = match &setup.placements {
        Ok(placements) => placements,
        Err(reason) => return verdict.fail(Step::LintCases, reason),
    };
    assert_eq!(setup.cases.len(), placements.cases.len(), "one placement per case");
    verdict.ran(Check::EndToEnd);
    let expectations = setup
        .cases
        .iter()
        .map(|case| {
            let expected = planted_expectation(&setup.expected, case);
            (directory_of(case), expected, !reports_an_error(case))
        })
        .chain([(TESTS, setup.probe.iter().collect(), false)]);
    let wanted: Vec<Wanted<'_>> = drawn_plantings(&setup.cases, placements)
        .zip(expectations)
        .map(|(covered, (directory, expected, alone))| Wanted {
            covered,
            directory,
            expected,
            alone,
        })
        .collect();
    let runs: Vec<&Run> = observations.runs.iter().filter(|run| run.mode == "dylint").collect();
    judge_plantings(&wanted, &runs, tools, verdict);
}

/// One planting of the end-to-end check as the judge draws it again: what it plants and where,
/// the directory of a crate it is planted in, and the base's diagnostics that the head's
/// `xtask dylint` must report there.
struct Wanted<'run> {
    /// The case's file below [`UI_DIRECTORY`], or [`PROBE_SUBJECT`], and its placement.
    covered: Covered,
    /// [`EXAMPLES`] or [`BENCHES`] for a case, [`TESTS`] for the probe.
    directory: &'static str,
    /// The base's diagnostics on it.
    expected: Vec<&'run Diagnostic>,
    /// True for a case that reports no error ([`reports_an_error`]), which its run must hold
    /// alone; false for the others and the probe, whose errors the base's library reports.
    alone: bool,
}

/// Judges each of `wanted` on the one recorded `xtask dylint` run of `runs` that holds it, and
/// fails [`Step::LintCases`] for each record that does not hold what the seed draws: a run that
/// holds a planting the seed does not draw, plantings of two directories or two at one path
/// ([`run_problem`]), a planting that
/// no run holds or that two hold, a case that reports no error in a run that holds others too
/// ([`Wanted::alone`]), and a recorded run on which no drawn planting is judged.
fn judge_plantings(wanted: &[Wanted<'_>], runs: &[&Run], tools: &Tools<'_>, verdict: &mut Verdict) {
    assert!(!wanted.is_empty(), "the probe is always planted");
    let drawn: BTreeSet<&Covered> = wanted.iter().map(|planting| &planting.covered).collect();
    for reason in runs.iter().filter_map(|run| run_problem(run, &drawn)) {
        verdict.fail(Step::LintCases, reason);
    }
    let mut used: Vec<usize> = runs.iter().map(|_| 0).collect();
    for planting in wanted {
        let Covered { subject, placement } = &planting.covered;
        let holds = |index: &usize| {
            runs.get(*index).is_some_and(|run| run.covers.contains(&planting.covered))
        };
        let holding: Vec<usize> = (0..runs.len()).filter(holds).collect();
        let [index] = holding.as_slice() else {
            let reason = if holding.is_empty() {
                format!("no `xtask dylint` run of {subject} at {placement}, which the seed draws")
            } else {
                let count = holding.len();
                format!(
                    "{count} `xtask dylint` runs of {subject} at {placement}; the seed draws one"
                )
            };
            verdict.fail(Step::LintCases, reason);
            continue;
        };
        let run = runs.get(*index).expect("a run that was found exists");
        if planting.alone && run.covers.len() != 1 {
            let reason = format!(
                "{subject} at {placement} reports no error, so its `xtask dylint` run must hold it \
                 alone, for the run's exit to be its own; the run holds {} plantings \
                 (ADR-20261216-0922, point 3)",
                run.covers.len()
            );
            verdict.fail(Step::LintCases, reason);
            continue;
        }
        let count = used.get_mut(*index).expect("a run that was found exists");
        *count += 1;
        let judged = judge_dylint(run, &planting.covered, planting.directory, &planting.expected);
        match verdict.inject(Step::LintCases, tools, judged) {
            Ok(found) => found.into_iter().for_each(|finding| verdict.record(finding)),
            Err(problem) => verdict.fail(Step::LintCases, problem),
        }
    }
    let unused = used.iter().filter(|times| **times == 0).count();
    if unused > 0 {
        let reason = format!(
            "the observations hold `xtask dylint` runs that the seed does not draw ({unused} of \
             {} recorded judge no drawn planting)",
            runs.len()
        );
        verdict.fail(Step::LintCases, reason);
    }
}

/// Why the plantings that `run` records are not ones the observer may plant together, if they
/// are not: one the seed does not draw, two in different directories, whose exits the run would
/// not tell apart (ADR-20261216-0922, point 3), or two that [`super::corpus::clashes`] says
/// cannot share a run.
fn run_problem(run: &Run, drawn: &BTreeSet<&Covered>) -> Option<String> {
    assert_eq!(run.mode, "dylint", "only `xtask dylint` runs hold plantings of the lint cases");
    if let Some(stray) = run.covers.iter().find(|covered| !drawn.contains(covered)) {
        return Some(format!(
            "an `xtask dylint` run holds {} at {}, which the seed does not draw",
            stray.subject, stray.placement
        ));
    }
    let paths: Vec<&Path> =
        run.covers.iter().map(|covered| Path::new(&covered.placement)).collect();
    let directories: BTreeSet<Option<&Path>> = paths.iter().map(|path| path.parent()).collect();
    if directories.len() > 1 {
        return Some(format!(
            "an `xtask dylint` run holds plantings in {} directories, so its exit is not each \
             directory's (ADR-20261216-0922, point 3)",
            directories.len()
        ));
    }
    let clash = paths.iter().enumerate().any(|(index, first)| {
        paths.iter().skip(index + 1).any(|second| super::corpus::clashes(first, second))
    });
    clash.then(|| "an `xtask dylint` run holds two plantings at one path".to_owned())
}

/// The diagnostics of the base's run, `expected`, that `case` must report when it is planted in
/// a crate, at its own path: its own compilation's, in its own file. Only the case's file is
/// planted, so what it reported in a module file it declares, and what another case reported in its
/// file, are not.
fn planted_expectation<'run>(expected: &'run [Diagnostic], case: &UiCase) -> Vec<&'run Diagnostic> {
    assert!(!case.stem.is_empty(), "a case has a name");
    let file = format!("{}.rs", case.stem);
    expected
        .iter()
        .filter(|diagnostic| diagnostic.target == case.stem && diagnostic.file == file)
        .collect()
}

/// The step [`Step::LintHeadCases`]: the head's library, run through this harness on the head's
/// own cases, reproduces the head's `.stderr` files as the base's must reproduce the base's
/// ([`mismatches`]: the located errors, and the declared lints' diagnostics). Each place where
/// it does not is a finding: the `.stderr` is stale,
/// or the UI test and the ratchet compile that case differently, and once it merged, the base
/// check would give every PR below `lints/` no verdict (ADR-20261202-1304). The head's cases and
/// lint declarations are read as data.
fn head_cases_step(
    compared: &Compared<'_>,
    observed: Option<&Observations>,
    lint_tooling: LintTooling,
    verdict: &mut Verdict,
) {
    let Compared { base, head, tools } = *compared;
    assert!(base.is_absolute(), "the trees have absolute paths");
    assert!(head.is_absolute(), "the trees have absolute paths");
    verdict.enter(Step::LintHeadCases);
    if lint_tooling == LintTooling::Unchanged {
        return verdict.skip(Step::LintHeadCases, "nothing below `lints/` changed");
    }
    let Some(observations) = observed else {
        return verdict.skip(Step::LintHeadCases, super::NO_OBSERVATIONS);
    };
    verdict.reach(Step::LintHeadCases, tools);
    for reason in observations.failures_of(Step::LintHeadCases) {
        verdict.fail(Step::LintHeadCases, format!("observing failed: {reason}"));
    }
    let cases = match cases(head, "head") {
        Ok(cases) if cases.is_empty() => {
            // As the base's corpus step: no case means nothing could be judged, and once merged
            // the base check would stop every later PR below `lints/`.
            let reason = format!("the head has no UI cases in {UI_DIRECTORY}");
            return verdict.fail(Step::LintHeadCases, reason);
        }
        Ok(cases) => cases,
        Err(reason) => {
            let message = format!("{reason}; the ratchet cannot compile the head's cases");
            return verdict.record(Finding::new(UI_DIRECTORY, Check::LintCorpus, message));
        }
    };
    let run = observations.runs_of(UI_DIRECTORY, HEAD_CASES).next();
    let missing = "the observations hold no run of the head's lint library on the head's cases";
    let library = match verdict.inject(Step::LintHeadCases, tools, run.ok_or(missing)) {
        Ok(library) => library,
        Err(reason) => return verdict.fail(Step::LintHeadCases, reason),
    };
    let all = parse_json(&library.stdout);
    let errors = all.iter().filter(|diagnostic| diagnostic.level == "error").count();
    let what = "the head's lint library on the head's cases";
    if let Err(reason) = exits_agree(what, library.exit, errors) {
        return verdict.fail(Step::LintHeadCases, reason);
    }
    // Without the declarations, the errors the `.stderr` files expect are still judged, before
    // the step fails (ADR-0022, point 3: findings first).
    let declared = lints::declared(head);
    let names: BTreeSet<&str> = declared.iter().flatten().map(|lint| lint.name.as_str()).collect();
    let lints: Vec<Diagnostic> =
        all.iter().filter(|diagnostic| names.contains(diagnostic.lint.as_str())).cloned().collect();
    let as_in_base = unchanged_cases(base, &cases);
    verdict.ran(Check::LintCorpus);
    for mismatch in mismatches(&cases, &all, &lints, "head") {
        // A module file that the PR changed changes the case's output, as the case would.
        let is_unchanged =
            as_in_base.contains(&mismatch.case) && same_in_base(base, head, &mismatch.file);
        let case = if is_unchanged { HeadCase::AsInBase } else { HeadCase::Changed };
        let message = head_case_message(&mismatch, case);
        verdict.record(Finding::new(&mismatch.place, Check::LintCorpus, message));
    }
    if let Err(error) = declared {
        let reason = format!("cannot read the head's lint declarations: {error}");
        verdict.fail(Step::LintHeadCases, reason);
    }
}

/// The name of each of the head's `cases` whose source and `.stderr` are as in the base; none if
/// the base's cases cannot be read.
fn unchanged_cases(base: &Path, cases: &[UiCase]) -> Vec<String> {
    assert!(!cases.is_empty(), "the head's cases are judged only when there are some");
    // A base whose cases cannot be read has none in common; the lint-corpus step says why.
    let base_cases = self::cases(base, "base").unwrap_or_default();
    cases.iter().filter(|case| base_cases.contains(case)).map(|case| case.stem.clone()).collect()
}

/// Whether `file`, below `lints/ui/`, holds the same bytes in the base and the head; false if
/// either cannot be read.
fn same_in_base(base: &Path, head: &Path, file: &str) -> bool {
    assert!(!file.is_empty(), "a mismatch names the file of its place");
    let read = |tree: &Path| fs::read(tree.join(UI_DIRECTORY).join(file)).ok();
    let in_base = read(base);
    in_base.is_some() && in_base == read(head)
}

/// Whether one of the head's own UI cases, with its `.stderr`, is as in the base.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HeadCase {
    /// The case and its `.stderr` are as in the base: the PR did not bring them.
    AsInBase,
    /// The PR brought or changed the case, or its `.stderr`.
    Changed,
}

/// The finding's message for a `mismatch` of the head's own case, which `case` says the PR
/// brought or not.
fn head_case_message(mismatch: &Mismatch, case: HeadCase) -> String {
    let unchanged = case == HeadCase::AsInBase;
    let problem = &mismatch.problem;
    let cause = if unchanged && mismatch.missing {
        "This case and its `.stderr` are as in the base. If the base's own lint-corpus check \
         fails too, the base is broken, and a code owner decides how it is repaired; otherwise \
         the PR's lint library no longer reports what the base's does: restore the diagnostic; \
         the lint-library step reports a missing lint diagnostic too"
    } else if unchanged {
        "This case and its `.stderr` are as in the base. If the base's own lint-corpus check \
         fails too, the base is broken, and a code owner decides how it is repaired; otherwise \
         the PR's change to the lint library adds this diagnostic: bless the case's `.stderr` \
         again"
    } else {
        "Either the `.stderr` is stale, and the UI test fails too: bless it again; or the UI \
         test and the ratchet compile this case differently: make it compile alike in both, \
         or make the UI test's flags in `lints/src/lib.rs` match the ratchet's"
    };
    format!(
        "{problem}, compiled in edition {UI_EDITION} as the ratchet compiles the cases. Once \
         merged, this would give every PR below `lints/` no verdict (ADR-20261202-1304). \
         {cause}"
    )
}

/// The lint diagnostics of the base's own library on its cases, after checking that they
/// reproduce the base's `.stderr` files, and on the [`PROBE`], which must hold an error: a
/// probe that the base's lints do not report shows nothing end to end.
fn base_expectations(
    base: &Path,
    cases: &[UiCase],
    tools: &Tools<'_>,
) -> Result<(Vec<Diagnostic>, Vec<Diagnostic>), String> {
    let package = tools.work.join("ui-base");
    write_package(&package, "nami-ratchet-ui", cases)
        .and_then(|()| write_probe(&package))
        .map_err(|error| format!("cannot write {}: {error}", package.display()))?;
    let (output, other) = run_library(tools, base, "base", &package)?;
    let all = parse_json(&String::from_utf8_lossy(&output.stdout));
    let declared = lints::declared(base)
        .map_err(|error| format!("cannot read the base's lint declarations: {error}"))?;
    let names: BTreeSet<String> = declared.into_iter().map(|lint| lint.name).collect();
    let (probe, expected): (Vec<Diagnostic>, Vec<Diagnostic>) = all
        .iter()
        .filter(|diagnostic| names.contains(&diagnostic.lint))
        .cloned()
        .partition(|diagnostic| diagnostic.file == PROBE_FILE);
    reproduces_expectations(cases, &all, &expected).map_err(|problem| {
        format!("{problem}; the base's library output: {}", super::tail(&other, QUOTED_LINES))
    })?;
    if !probe.iter().any(|diagnostic| diagnostic.level == "error") {
        return Err(format!(
            "the base's lint library reports no error on the probe in {PROBE_FILE}, so the end \
             to end check cannot show that `xtask dylint` lints integration tests; make `PROBE` \
             in xtask/src/ratchet/lint.rs code that the base's lints report. The base's library \
             output: {}",
            super::tail(&other, QUOTED_LINES)
        ));
    }
    Ok((expected, probe))
}

/// Fails, for no verdict, unless the exit code of a dylint run agrees with the errors it
/// printed: 0 with none, an error code with some. An error exit without an error diagnostic is
/// a run that broke, and a clean exit beside an error diagnostic is output that cannot be
/// trusted; neither shows what the lints report.
fn exits_agree(what: &str, exit: Option<i32>, errors: usize) -> Result<(), String> {
    match exit {
        Some(0) if errors == 0 => Ok(()),
        Some(code) if code != 0 && errors > 0 => Ok(()),
        Some(0) => Err(format!("{what} exited 0 and printed {errors} error diagnostic(s)")),
        Some(code) => Err(format!(
            "{what} exited {code} without an error diagnostic, so it did not run the lints"
        )),
        None => Err(format!("{what} was killed")),
    }
}

/// Judges one planting of an end-to-end run, `planted`, a case or the probe, which is planted in
/// `directory` of a crate, against the base's diagnostics on it: only what the run reports at
/// the planting's own path counts.
fn judge_dylint(
    run: &Run,
    planted: &Covered,
    directory: &str,
    expected: &[&Diagnostic],
) -> Result<Vec<Finding>, String> {
    let directories = [EXAMPLES, BENCHES, TESTS];
    assert!(directories.contains(&directory), "a case is planted in {directory}");
    assert!(run.covers.contains(planted), "a planting is judged on the run that holds it");
    let Covered { subject, placement } = planted;
    let parts: Vec<&str> = placement.split('/').collect();
    let in_a_crate = matches!(parts.as_slice(), ["crates", _, kind, _] if *kind == directory);
    if !in_a_crate || !is_plain_relative(Path::new(placement)) {
        return Err(format!("{subject} was planted at {placement}, not in {directory}/"));
    }
    // Without escapes, so that a finding quotes no color either.
    let printed = without_escapes(&format!("{}\n{}", run.stdout, run.stderr));
    let parsed = parse_located(&printed);
    let errors = parsed.iter().filter(|diagnostic| diagnostic.level == "error").count();
    exits_agree(&format!("the head's `xtask dylint` on {subject}"), run.exit, errors).map_err(
        |reason| format!("{reason}, in a run that holds {} planting(s)", run.covers.len()),
    )?;
    let output = quoted_output(&printed, &parsed, &run.covers);
    let found: BTreeSet<(String, u32, u32)> = parsed
        .into_iter()
        .filter(|located| located.path == *placement)
        .map(|located| (located.level, located.line, located.column))
        .collect();
    let mut findings = Vec::new();
    for diagnostic in expected {
        if found.contains(&(diagnostic.level.clone(), diagnostic.line, diagnostic.column)) {
            continue;
        }
        let (line, column) = (diagnostic.line, diagnostic.column);
        let (place, what, site) = if directory == TESTS {
            let what = format!(
                "the ratchet's probe, an integration test, breaks `{}` at {line}:{column}",
                diagnostic.lint
            );
            (PROBE_SUBJECT.to_owned(), what, format!("on the probe at {line}:{column}"))
        } else {
            let what = format!("this case breaks `{}` here", diagnostic.lint);
            let place = format!("{UI_DIRECTORY}/{}:{line}:{column}", diagnostic.file);
            (place.clone(), what, format!("at {place}"))
        };
        let message = format!(
            "planted at {placement} in the head tree, {what}, and the head's `cargo xtask \
             dylint` does not report it; the PR changes which code dylint checks, such as the \
             targets it selects (ADR-0022). {output}"
        );
        let lost = format!("no {} by `xtask dylint` {site}", diagnostic.level);
        let cut = Cut::of_lint(&diagnostic.lint, lost);
        findings.push(Finding::new(&place, Check::EndToEnd, message).with_cuts([cut]));
    }
    Ok(findings)
}

/// What a finding quotes of `printed`, the output of an end-to-end run that held `covers` and
/// whose diagnostics are `parsed`: the first error outside the planted files, if there is one,
/// which stops the planted ones from being compiled when it is in a crate they need, such as a
/// new lint that fires on a crate's library; then the output's last lines.
fn quoted_output(printed: &str, parsed: &[Located], covers: &[Covered]) -> String {
    assert!(!covers.is_empty(), "the run held a planting");
    let last = format!("Output: {}", super::tail(printed, 4));
    let is_planted = |path: &str| covers.iter().any(|covered| covered.placement == path);
    let outside = parsed.iter().find(|entry| entry.level == "error" && !is_planted(&entry.path));
    let Some(Located { path, line, column, .. }) = outside else {
        return last;
    };
    let arrow = format!("--> {path}:{line}:{column}");
    let mut heading = "error";
    for text in printed.lines() {
        if text.starts_with("error") || text.starts_with("warning") {
            heading = text;
        } else if text.trim() == arrow && heading.starts_with("error") {
            break;
        } else {
            // Any other line of the output, or a warning at the same place.
        }
    }
    format!(
        "The first error outside the planted files, which can stop them from being compiled: \
         {heading} {arrow}. {last}"
    )
}

/// Writes a package named `name` with one target per UI case: a binary, or a test for a test
/// harness.
fn write_package(directory: &Path, name: &str, cases: &[UiCase]) -> io::Result<()> {
    assert!(!cases.is_empty(), "a package needs a target");
    if directory.exists() {
        fs::remove_dir_all(directory)?;
    }
    fs::create_dir_all(directory)?;
    let mut manifest: Vec<String> = vec![format!(
        "# Written by `cargo xtask ratchet`: lint UI cases as targets.\n[package]\n\
         name = \"{name}\"\nversion = \"0.0.0\"\nedition = \"{UI_EDITION}\"\n\
         publish = false\nautobins = false\nautotests = false\nautoexamples = false\n\
         autobenches = false\n"
    )];
    for case in cases {
        let kind = if case.is_test { "test" } else { "bin" };
        let harness = if case.is_test { "" } else { "test = false\n" };
        let stem = &case.stem;
        manifest.push(format!("\n[[{kind}]]\nname = \"{stem}\"\npath = \"{stem}.rs\"\n{harness}"));
        fs::write(directory.join(format!("{stem}.rs")), &case.text)?;
    }
    manifest.push("\n[workspace]\n".to_owned());
    fs::write(directory.join("Cargo.toml"), manifest.concat())
}

/// Adds the [`PROBE`] to the package that [`write_package`] wrote in `directory`: a test target
/// in [`PROBE_FILE`], below the package root as an integration test is in a crate.
fn write_probe(directory: &Path) -> io::Result<()> {
    let manifest = directory.join("Cargo.toml");
    let written = fs::read_to_string(&manifest)?;
    assert!(!written.contains(PROBE_TARGET), "the package has no probe yet");
    let text = format!("{written}\n[[test]]\nname = \"{PROBE_TARGET}\"\npath = \"{PROBE_FILE}\"\n");
    let file = directory.join(PROBE_FILE);
    fs::create_dir_all(file.parent().unwrap_or(directory))?;
    fs::write(&file, PROBE)?;
    fs::write(&manifest, text)
}

/// Compiles the package with the lint library of the tree at `root`, once [`check_lock`] has
/// passed. Returns cargo's output, and its non-JSON output for the findings.
///
/// Each side builds in its own target directory: the two libraries have the same file name, and
/// cargo would take one for the other. The library's fingerprint goes into `DYLINT_RUSTFLAGS`,
/// as `cargo xtask dylint` does, because cargo does not check the package again when only the
/// library changed, and replays the diagnostics of the last library instead (ADR-0018).
fn run_library(
    tools: &Tools<'_>,
    root: &Path,
    side: &str,
    package: &Path,
) -> Result<(Output, String), String> {
    check_lock(tools, root, side)?;
    let fingerprint = dylint::fingerprint(root)
        .map_err(|error| format!("cannot read the {side}'s lint library: {error}"))?;
    // The package lies outside the tree, so cargo is told the toolchain of the tree's root;
    // cargo-dylint builds and runs the library with the one that `lints/` pins.
    let mut command = super::cargo(&tools.cargo, root, package)?;
    let _command = command
        .args(["dylint", "--path"])
        .arg(root.join("lints"))
        .args(["--all", "--manifest-path"])
        .arg(package.join("Cargo.toml"))
        .args(["--", "--bins", "--tests", "--keep-going", "--message-format=json"])
        .env("CARGO_TARGET_DIR", tools.work.join(format!("lint-target-{side}")))
        .env("DYLINT_RUSTFLAGS", dylint::rustflags(None, fingerprint));
    let output = super::output(&mut command, "`cargo dylint` on the UI cases")?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let other = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stderr),
        stdout.lines().filter(|line| !line.starts_with('{')).collect::<Vec<_>>().join("\n")
    );
    Ok((output, other))
}

/// Fails unless the lint library of the tree at `root` builds from the `lints/Cargo.lock` that
/// the tree holds. `cargo dylint` has no `--locked`, and the arguments after its `--` go to the
/// UI-case package, so it would rewrite a stale lock as it builds the library, and the verdict
/// would rest on a lock the tree does not hold (ADR-0001). `cargo metadata --locked` fails on a
/// lock that would change or is missing, and writes none. It runs with the toolchain that
/// `lints/rust-toolchain.toml` pins, named by [`super::cargo`], so that the library's own
/// toolchain reads the lock, as it does when `cargo dylint` builds the library. A tree without a
/// `lints/` directory fails too.
fn check_lock(tools: &Tools<'_>, root: &Path, side: &str) -> Result<(), String> {
    assert!(root.is_absolute(), "the {side} tree has an absolute path");
    assert!(side == "base" || side == "head", "a side is the base or the head: {side}");
    let library = root.join("lints");
    if !fs::symlink_metadata(&library).is_ok_and(|metadata| metadata.is_dir()) {
        return Err(format!("the {side} has no `lints/` directory, so it has no lint library"));
    }
    let mut command = super::cargo(&tools.cargo, &library, &library)?;
    let _command = command
        .args(["metadata", "--locked", "--format-version", "1", "--manifest-path"])
        .arg(library.join("Cargo.toml"));
    let output = super::output(&mut command, "`cargo metadata --locked` on the lint library")?;
    if output.status.success() {
        return Ok(());
    }
    Err(format!(
        "`cargo metadata --locked` failed in the {side}'s `lints/`, so its library is not built \
         (ADR-0001). If cargo's error below says it cannot update or create the lock file, the \
         {side}'s `lints/Cargo.lock` is stale or missing: run `cargo metadata --format-version 1` \
         in `lints/` and commit the lock it writes; otherwise cargo could not fetch a dependency \
         or find the toolchain: {}",
        super::tail(&String::from_utf8_lossy(&output.stderr), QUOTED_LINES)
    ))
}

/// Checks that the base's library, run through this harness, gives what the base's `.stderr`
/// files say ([`mismatches`]). Otherwise the harness and the UI test disagree, and nothing can
/// be judged: the first mismatch is the error.
fn reproduces_expectations(
    cases: &[UiCase],
    all: &[Diagnostic],
    lints: &[Diagnostic],
) -> Result<(), String> {
    match mismatches(cases, all, lints, "base").into_iter().next() {
        Some(mismatch) => Err(mismatch.problem),
        None => Ok(()),
    }
}

/// A place where a library's run and the `.stderr` files disagree.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Mismatch {
    /// The case whose compilation or `.stderr` disagrees.
    case: String,
    /// The file the place is in, below `lints/ui/`: the case's own, or a module file it declares.
    file: String,
    /// `lints/ui/<file>.rs:line:column`: in the case's file, or in a module file it declares.
    place: String,
    /// What is wrong there.
    problem: String,
    /// True if the `.stderr` expects an error that the run lacks; false if the run reports a
    /// lint diagnostic that the `.stderr` does not hold.
    missing: bool,
}

/// Where the `side`'s library, run through this harness, disagrees with the `side`'s `.stderr`
/// files, as each place and what is wrong there, case by case: each located error of the case's
/// `.stderr` that its compilation does not report, then each lint diagnostic of its compilation
/// that its `.stderr` does not locate. Both are in the case's file, or in a file of a module it
/// declares, which its `.stderr` names `$DIR/<file>.rs` and which is a case of its own too:
/// the case's compilation is the run's target of its name. `all` is every diagnostic of the run,
/// and `lints` those of the `side`'s own lints.
fn mismatches(
    cases: &[UiCase],
    all: &[Diagnostic],
    lints: &[Diagnostic],
    side: &str,
) -> Vec<Mismatch> {
    assert!(side == "base" || side == "head", "a side is the base or the head: {side}");
    let mut found = Vec::new();
    for case in cases {
        // The case's own compilation, in its file and in any module file it declares.
        let ours = |diagnostic: &&Diagnostic| diagnostic.target == case.stem;
        let key = |diagnostic: &Diagnostic| {
            let (file, level) = (diagnostic.file.clone(), diagnostic.level.clone());
            (file, level, diagnostic.line, diagnostic.column)
        };
        let written: BTreeSet<(String, String, u32, u32)> = parse_located(&case.stderr)
            .into_iter()
            .map(|located| {
                let file = located.path.strip_prefix("$DIR/").unwrap_or(&located.path);
                (file.to_owned(), located.level, located.line, located.column)
            })
            .collect();
        let compiled: BTreeSet<(String, String, u32, u32)> =
            all.iter().filter(ours).map(key).collect();
        for (file, _, line, column) in
            written.iter().filter(|entry| entry.1 == "error" && !compiled.contains(*entry))
        {
            let place = format!("{UI_DIRECTORY}/{file}:{line}:{column}");
            let problem = format!(
                "the {side}'s library does not report {place}, which the {side}'s .stderr of {} \
                 expects",
                case.stem
            );
            let (stem, in_file) = (case.stem.clone(), file.clone());
            found.push(Mismatch { case: stem, file: in_file, place, problem, missing: true });
        }
        let unwritten = lints.iter().filter(ours).filter(|lint| !written.contains(&key(lint)));
        for diagnostic in unwritten {
            let (file, line, column) = (&diagnostic.file, diagnostic.line, diagnostic.column);
            let place = format!("{UI_DIRECTORY}/{file}:{line}:{column}");
            let problem = format!(
                "the {side}'s library reports `{}` at {place}, compiling {}, which the {side}'s \
                 .stderr does not expect",
                diagnostic.lint, case.stem
            );
            let (stem, in_file) = (case.stem.clone(), file.clone());
            found.push(Mismatch { case: stem, file: in_file, place, problem, missing: false });
        }
    }
    assert!(
        cases.windows(2).all(|pair| matches!(pair, [first, second] if first.stem < second.stem)),
        "the cases are sorted by name, each once, so the mismatches are in their order"
    );
    found
}

/// One finding for each base diagnostic that the head's library does not report.
fn missing_diagnostics(
    expected: &[Diagnostic],
    actual: &[Diagnostic],
    head_output: &str,
) -> Vec<Finding> {
    let reported: BTreeSet<&Diagnostic> = actual.iter().collect();
    let mut findings: Vec<Finding> = expected
        .iter()
        .filter(|diagnostic| !reported.contains(diagnostic))
        .map(|diagnostic| {
            let place = format!(
                "{UI_DIRECTORY}/{}:{}:{}",
                diagnostic.file, diagnostic.line, diagnostic.column
            );
            let message = format!(
                "the base's `{0}` reports an {1} here and the head's lint library does not, so \
                 the PR loosens `{0}`; make it report this case again (ADR-0022)",
                diagnostic.lint, diagnostic.level
            );
            let lost = format!("no {} at {place}", diagnostic.level);
            let cut = Cut::of_lint(&diagnostic.lint, lost);
            Finding::new(&place, Check::LintCorpus, message).with_cuts([cut])
        })
        .collect();
    if reported.is_empty() && !expected.is_empty() {
        let message = format!(
            "the head's lint library reported nothing on the base's UI cases; does it build? {}",
            super::tail(head_output, QUOTED_LINES)
        );
        findings.push(Finding::new(UI_DIRECTORY, Check::LintCorpus, message));
    }
    findings
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::os::unix::fs::symlink;
    use std::path::Path;
    use std::{fs, slice};

    use super::{
        Diagnostic, Located, UiCase, cases, is_test_case, judge_dylint, missing_diagnostics,
        parse_json, parse_located, plan, reproduces_expectations,
    };
    use crate::ratchet::corpus;
    use crate::ratchet::observations::{Covered, Run};
    use crate::tidy::scratch::Scratch;

    /// A planting of `subject` at `placement`.
    fn covered(subject: &str, placement: &str) -> Covered {
        Covered { subject: subject.to_owned(), placement: placement.to_owned() }
    }

    /// A recorded `xtask dylint` run that held `covers`, which exited with `exit` and printed
    /// `stderr`, as the observer records a shared run.
    fn shared_run(covers: &[Covered], exit: Option<i32>, stderr: &str) -> Run {
        Run {
            subject: "lints/ui".to_owned(),
            placement: String::new(),
            covers: covers.to_vec(),
            mode: "dylint".to_owned(),
            exit,
            stdout: String::new(),
            stderr: stderr.to_owned(),
        }
    }

    /// A diagnostic of `lint` at `level`, at `place`, written `file:line:column`, reported by
    /// the target named after the file.
    fn diagnostic(place: &str, lint: &str, level: &str) -> Diagnostic {
        let parts: Vec<&str> = place.split(':').collect();
        let [file, line_text, column_text] = parts.as_slice() else {
            panic!("`{place}` is not `file:line:column`");
        };
        let line = line_text.parse().expect("a line number");
        let column = column_text.parse().expect("a column number");
        let target = Path::new(file).file_stem().and_then(|stem| stem.to_str());
        Diagnostic {
            target: target.expect("a file name").to_owned(),
            file: (*file).to_owned(),
            line,
            column,
            lint: lint.to_owned(),
            level: level.to_owned(),
        }
    }

    // Goal: the lint corpus's stream is its own: apart from the tidy corpus's for one seed, and
    // different for different seeds, including seeds that differ only in the stream's bits.
    #[test]
    fn the_lint_stream_is_its_own() {
        let first = |seed: u64| super::rng(seed).next_u64();
        let seeds = [0, 1, super::LINT_STREAM, super::HEAD_CASES_STREAM, u64::MAX];
        for (index, seed) in seeds.iter().enumerate() {
            assert_ne!(first(*seed), corpus::rng(*seed).next_u64(), "{seed}");
            let head_cases = super::Rng::new(*seed ^ super::HEAD_CASES_STREAM).next_u64();
            assert_ne!(first(*seed), head_cases, "the head cases' stream, {seed}");
            for other in seeds.iter().skip(index + 1) {
                assert_ne!(first(*seed), first(*other), "{seed} and {other}");
            }
        }
    }

    // Goal: lint diagnostics are read from cargo's JSON at their primary span, with the target
    // compiled; messages without a code or a target, other reasons and broken lines are skipped.
    #[test]
    fn json_diagnostics_are_read() {
        let span = |primary: bool, file: &str, line: u32, column: u32| {
            format!(
                "{{\"is_primary\":{primary},\"file_name\":\"{file}\",\"line_start\":{line},\
                 \"column_start\":{column}}}"
            )
        };
        let spans = format!("[{},{}]", span(false, "a.rs", 1, 1), span(true, "main.rs", 4, 9));
        let message = |code: &str, level: &str| {
            format!(
                "{{\"reason\":\"compiler-message\",\"target\":{{\"name\":\"main\"}},\
                 \"message\":{{\"code\":{code},\
                 \"level\":\"{level}\",\"spans\":{spans}}}}}"
            )
        };
        let text = [
            message("{\"code\":\"nami_recursion\",\"explanation\":null}", "error"),
            message("null", "error"),
            message("{\"code\":\"nami_recursion\"}", "error")
                .replace("\"target\":{\"name\":\"main\"},", ""),
            "{\"reason\":\"compiler-artifact\"}".to_owned(),
            "{broken".to_owned(),
            "   Compiling nami".to_owned(),
        ]
        .join("\n");
        assert_eq!(parse_json(&text), [diagnostic("main.rs:4:9", "nami_recursion", "error")]);
    }

    // Goal: colored human output, as rustc 1.100 prints it with `--color always`, gives the
    // located diagnostics of the same output without color, and malformed escapes lose no
    // diagnostic.
    #[test]
    fn colored_diagnostics_are_read() {
        let plain = "error[E0308]: mismatched types\n --> c.rs:1:26\n  |\n\
                     warning: unused\n  --> crates/a/examples/x.rs:2:3\n";
        let colored = "\u{1b}[1m\u{1b}[91merror[E0308]\u{1b}[0m\u{1b}[1m: mismatched types\
                       \u{1b}[0m\n \u{1b}[1m\u{1b}[94m--> \u{1b}[0mc.rs:1:26\n  \u{1b}[1m\
                       \u{1b}[94m|\u{1b}[0m\n\u{1b}[0m\u{1b}[1m\u{1b}[33mwarning\u{1b}[0m: \
                       unused\n\u{1b}[0m  \u{1b}[0m\u{1b}[1m\u{1b}[38;5;12m--> \u{1b}[0m\
                       crates/a/examples/x.rs:2:3\n";
        assert_eq!(parse_located(colored), parse_located(plain));
        assert_eq!(parse_located(plain).len(), 2, "both diagnostics are read");
        assert_eq!(super::without_escapes(colored), plain);
        // Malformed sequences: one ends at its line, and loses neither the next line's
        // first character nor the header that sets the level.
        let unended = "\u{1b}[\nerror: x\n  --> c.rs:1:1\n";
        let error =
            Located { level: "error".to_owned(), path: "c.rs".to_owned(), line: 1, column: 1 };
        assert_eq!(parse_located(unended), [error], "the error after it is read");
        let between = "error: a\n\u{1b}[\nwarning: b\n  --> p.rs:1:1\n";
        let warning =
            Located { level: "warning".to_owned(), path: "p.rs".to_owned(), line: 1, column: 1 };
        assert_eq!(parse_located(between), [warning], "the warning keeps its level");
    }

    // Goal: located diagnostics are read from human output, with the level of the header they
    // follow; a summary without a location takes none.
    #[test]
    fn located_diagnostics_are_read() {
        let text = "warning: function cannot return\n  --> $DIR/main.rs:48:5\n   |\n\
                    error: `direct` is recursive\n  --> $DIR/main.rs:4:1\n\
                    error: aborting due to 1 previous error\n\
                    error[E0425]: cannot find value\n --> crates/solver/examples/x.rs:2:3\n\
                    note: a note\n  --> elsewhere.rs:1:1\n";
        let located = |level: &str, path: &str, line: u32, column: u32| Located {
            level: level.to_owned(),
            path: path.to_owned(),
            line,
            column,
        };
        assert_eq!(
            parse_located(text),
            [
                located("warning", "$DIR/main.rs", 48, 5),
                located("error", "$DIR/main.rs", 4, 1),
                located("error", "crates/solver/examples/x.rs", 2, 3),
            ]
        );
    }

    // Goal: the judge reads the head's cases without following a link: `lints/ui`, `lints` or a
    // case that is a symbolic link is an error; the first two name the side, a case its path.
    #[cfg(unix)]
    #[test]
    fn ui_cases_are_never_read_through_a_link() {
        let elsewhere = Scratch::new("ratchet-ui-elsewhere");
        elsewhere.write("ui/main.rs", "fn main() {}\n");
        let head = Scratch::new("ratchet-ui-linked");
        head.write("lints/src/lib.rs", "\n");
        let link = |from: &Path, target: &str| {
            symlink(from, head.root().join(target)).expect("a link");
        };
        link(&elsewhere.root().join("ui"), "lints/ui");
        let directory = cases(head.root(), "head").expect_err("lints/ui is a link");
        assert!(directory.contains("the head's lints/ui is a symbolic link"), "{directory}");
        fs::remove_file(head.root().join("lints/ui")).expect("the link");
        head.write("lints/ui/other.rs", "fn main() {}\n");
        link(&elsewhere.root().join("ui/main.rs"), "lints/ui/main.rs");
        let case = cases(head.root(), "head").expect_err("a case is a link");
        assert!(case.contains("lints/ui/main.rs goes through a symbolic link"), "{case}");
        let linked = Scratch::new("ratchet-ui-linked-lints");
        symlink(elsewhere.root(), linked.root().join("lints")).expect("a link");
        let lints = cases(linked.root(), "head").expect_err("lints is a link");
        assert!(lints.contains("the head's lints is a symbolic link"), "{lints}");
    }

    // Goal: cases are read in order with their expected output; `--test` makes a test harness,
    // and any other compiler flag or a name that is not a target name is an error.
    #[test]
    fn ui_cases_are_read() {
        let base = Scratch::new("ratchet-ui-cases");
        base.write("lints/ui/main.rs", "fn main() {}\n");
        base.write("lints/ui/main.stderr", "error: x\n");
        base.write("lints/ui/sums.rs", "// compile-flags: --test\n");
        let found = cases(base.root(), "base").unwrap();
        let summary: Vec<(&str, bool, &str)> = found
            .iter()
            .map(|case| (case.stem.as_str(), case.is_test, case.stderr.as_str()))
            .collect();
        assert_eq!(summary, [("main", false, "error: x\n"), ("sums", true, "")]);
        assert_eq!(
            is_test_case("// compile-flags: --edition 2021"),
            Err("--edition 2021".to_owned())
        );
        base.write("lints/ui/Bad-Name.rs", "");
        assert!(
            cases(base.root(), "base").unwrap_err().contains("the base's"),
            "not a target name"
        );
    }

    // Goal: an entry of lints/ui that is not a case or a case's expected output is an error
    // naming it, since the UI test compiles the cases in a subdirectory too, and skips them all
    // when it finds `compiletest-ignore-dir`.
    #[test]
    fn ui_entries_other_than_cases_are_refused() {
        let base = Scratch::new("ratchet-ui-entries");
        base.write("lints/ui/main.rs", "fn main() {}\n");
        base.write("lints/ui/main.stderr", "error: x\n");
        base.write("lints/ui/nested/inner.rs", "fn main() {}\n");
        let nested = cases(base.root(), "base").unwrap_err();
        assert!(nested.contains("the base's lints/ui/nested is a directory"), "{nested}");
        fs::remove_dir_all(base.root().join("lints/ui/nested")).expect("the directory");
        base.write("lints/ui/compiletest-ignore-dir", "");
        let ignore = cases(base.root(), "head").unwrap_err();
        assert!(
            ignore.contains("the head's lints/ui/compiletest-ignore-dir is neither a case"),
            "{ignore}"
        );
        fs::remove_file(base.root().join("lints/ui/compiletest-ignore-dir")).expect("the file");
        assert_eq!(cases(base.root(), "base").unwrap().len(), 1, "the case alone is read");
    }

    // Goal: a symbolic link in lints/ui is refused whatever its name, since the UI test follows
    // one to a directory and compiles the cases there, even when it is named like an expected
    // output that no case reads.
    #[cfg(unix)]
    #[test]
    fn a_link_in_ui_is_refused_whatever_its_name() {
        let base = Scratch::new("ratchet-ui-linked-entry");
        base.write("lints/ui/main.rs", "fn main() {}\n");
        base.write("lints/src/extra/inner.rs", "fn main() {}\n");
        let target = base.root().join("lints/src/extra");
        symlink(&target, base.root().join("lints/ui/x.stderr")).expect("a link");
        let linked = cases(base.root(), "base").unwrap_err();
        assert!(
            linked.contains("the base's lints/ui/x.stderr goes through a symbolic link"),
            "{linked}"
        );
    }

    // Goal: a package is written afresh: a case of an earlier package in the same directory is
    // gone, and a path that is a file is an error, not a panic.
    #[test]
    fn packages_are_written_afresh() {
        let case = |stem: &str| UiCase {
            stem: stem.to_owned(),
            is_test: false,
            text: String::new(),
            stderr: String::new(),
        };
        let scratch = Scratch::new("ratchet-ui-package");
        let directory = scratch.root().join("package");
        super::write_package(&directory, "cases", &[case("a"), case("b")]).expect("written");
        assert!(directory.join("b.rs").exists(), "the first package has `b`");
        super::write_package(&directory, "cases", &[case("a")]).expect("written again");
        assert!(directory.join("a.rs").exists(), "the second package has `a`");
        assert!(!directory.join("b.rs").exists(), "the earlier package's case is gone");
        let file = scratch.root().join("a-file");
        fs::write(&file, "").expect("a file");
        assert!(
            super::write_package(&file, "cases", &[case("a")]).is_err(),
            "a file is no package"
        );
    }

    // Goal: a test-harness case is planted as a benchmark, which cargo compiles with `--test`
    // as the UI test does, so that a lint that fires only inside `#[test]` is checked; any
    // other case as an example; and the probe, drawn after the cases, as an integration test
    // in `tests/`. The same seed draws the same placements.
    #[test]
    fn test_harness_cases_are_planted_as_benchmarks() {
        let case = |stem: &str, is_test: bool| UiCase {
            stem: stem.to_owned(),
            is_test,
            text: String::new(),
            stderr: String::new(),
        };
        let cases = [case("main", false), case("in_test", true)];
        let crates = || Ok(vec!["crates/a".to_owned(), "crates/b".to_owned()]);
        let (_, drawn) = plan(&cases, crates(), &mut super::rng(5));
        let placements = drawn.unwrap();
        let directories: Vec<&str> = placements
            .cases
            .iter()
            .chain([&placements.probe])
            .map(|placement| placement.split('/').nth(2).unwrap_or_default())
            .collect();
        assert_eq!(directories, ["examples", "benches", "tests"], "{placements:?}");
        // The draws replayed: the name, a crate and a stem per case, then the probe's.
        let mut replay = super::rng(5);
        let _name = replay.stem();
        let crate_directories = crates().unwrap();
        for _case in &cases {
            let _drawn = (replay.pick(&crate_directories), replay.stem());
        }
        let probe = format!("{}/tests/{}.rs", replay.pick(&crate_directories), replay.stem());
        assert_eq!(placements.probe, probe, "the probe is drawn after the cases");
        assert_eq!(plan(&cases, crates(), &mut super::rng(5)).1, Ok(placements));
        assert!(plan(&cases, Err("none".to_owned()), &mut super::rng(5)).1.is_err());
    }

    // Goal: the probe is an integration test that the base's package compiles as cargo compiles
    // it in a crate: a test target in `tests/` below the package root, beside the cases.
    #[test]
    fn the_probe_is_an_integration_test_of_the_base_s_package() {
        let scratch = Scratch::new("ratchet-probe-package");
        let case = UiCase {
            stem: "main".to_owned(),
            is_test: false,
            text: "fn main() {}\n".to_owned(),
            stderr: String::new(),
        };
        let package = scratch.root().join("package");
        super::write_package(&package, "ui", slice::from_ref(&case)).unwrap();
        super::write_probe(&package).unwrap();
        let manifest = fs::read_to_string(package.join("Cargo.toml")).unwrap();
        let target = "[[test]]\nname = \"ratchet-probe\"\npath = \"tests/probe.rs\"\n";
        assert!(manifest.ends_with(target), "{manifest}");
        assert!(manifest.contains("autotests = false"), "only the targets written: {manifest}");
        let probe = fs::read_to_string(package.join("tests/probe.rs")).unwrap();
        assert_eq!(probe, super::PROBE, "the probe as planted in a crate");
        assert!(probe.contains("countdown(n - 1)"), "the probe recurses: {probe}");
    }

    // Goal: the base's run is trusted only if it reproduces the base's `.stderr`: a located
    // error there that the run lacks, or a lint diagnostic of the run not written there, stops
    // the ratchet.
    #[test]
    fn the_harness_must_reproduce_the_base() {
        let case = UiCase {
            stem: "main".to_owned(),
            is_test: false,
            text: String::new(),
            stderr: "error: `a` is recursive\n  --> $DIR/main.rs:4:1\n\
                     warning: other\n  --> $DIR/main.rs:9:1\n"
                .to_owned(),
        };
        let lint = diagnostic("main.rs:4:1", "nami_recursion", "error");
        let all = [lint.clone(), diagnostic("main.rs:9:1", "unconditional_recursion", "warning")];
        let one = slice::from_ref(&case);
        assert_eq!(reproduces_expectations(one, &all, slice::from_ref(&lint)), Ok(()));
        let error = reproduces_expectations(one, &[], &[]).expect_err("nothing compiled");
        assert!(error.contains("does not report lints/ui/main.rs:4:1"), "{error}");
        let extra = diagnostic("main.rs:7:1", "nami_recursion", "error");
        let unwritten = reproduces_expectations(one, &all, &[lint, extra]).expect_err("unwritten");
        assert!(unwritten.contains("reports `nami_recursion` at lints/ui/main.rs:7:1"), "{error}");
    }

    // Goal: every mismatch between a run and the `.stderr` files is listed, case by case, at
    // its place and naming the side: the head's new case whose error the run lacks, as a case
    // written for edition 2015 can in edition 2024, and a lint diagnostic that no `.stderr` holds.
    #[test]
    fn every_mismatch_of_the_head_s_cases_is_listed() {
        let case = |stem: &str, stderr: &str| UiCase {
            stem: stem.to_owned(),
            is_test: false,
            text: String::new(),
            stderr: stderr.to_owned(),
        };
        let cases = [
            case("drop", "error: `holder` is recursive\n  --> $DIR/drop.rs:20:5\n"),
            case("loops", "error: a loop\n  --> $DIR/loops.rs:3:1\n"),
        ];
        let unwritten = diagnostic("loops.rs:8:2", "nami_unbounded_for", "error");
        let all = [diagnostic("loops.rs:3:1", "nami_unbounded_for", "error"), unwritten.clone()];
        let found = super::mismatches(&cases, &all, &all, "head");
        let places: Vec<&str> = found.iter().map(|mismatch| mismatch.place.as_str()).collect();
        assert_eq!(places, ["lints/ui/drop.rs:20:5", "lints/ui/loops.rs:8:2"]);
        assert!(found[0].problem.contains("the head's library does not report"), "{found:?}");
        assert!(found[0].missing, "an expected error that the run lacks: {found:?}");
        let not_written = &found[1];
        assert!(not_written.problem.contains("which the head's .stderr does not expect"));
        assert!(!not_written.missing, "a diagnostic that no .stderr holds: {found:?}");
        let reproduced = super::mismatches(&cases[1..], &all[..1], &all[..1], "head");
        assert_eq!(reproduced, Vec::new(), "a run that reproduces the `.stderr` has none");
    }

    // Goal: a case that declares a module in a file of its own is judged on its own compilation,
    // in the module's file too, where its `.stderr` names `$DIR/<file>.rs`; the module's file,
    // a case of its own, is judged on its own compilation against its own `.stderr`.
    #[test]
    fn a_case_s_module_file_is_judged_with_the_case() {
        let case = |stem: &str, stderr: &str| UiCase {
            stem: stem.to_owned(),
            is_test: false,
            text: String::new(),
            stderr: stderr.to_owned(),
        };
        let cases = [
            case("gate", "error: gated\n  --> $DIR/gate_module.rs:8:5\n"),
            case("gate_module", ""),
        ];
        let own = diagnostic("gate_module.rs:8:5", "nami_test_gate_in_body", "error");
        let of_case = Diagnostic { target: "gate".to_owned(), ..own.clone() };
        let reproduced =
            super::mismatches(&cases, slice::from_ref(&of_case), slice::from_ref(&of_case), "head");
        assert_eq!(reproduced, Vec::new(), "the case's report in its module's file is its own");
        let found = super::mismatches(&cases, slice::from_ref(&own), slice::from_ref(&own), "head");
        let seen: Vec<(&str, &str, bool)> = found
            .iter()
            .map(|mismatch| (mismatch.case.as_str(), mismatch.place.as_str(), mismatch.missing))
            .collect();
        let place = "lints/ui/gate_module.rs:8:5";
        assert_eq!(seen, [("gate", place, true), ("gate_module", place, false)], "{found:?}");
    }

    // Goal: a case planted alone is expected to report only its own compilation's diagnostics in
    // its own file: not those it reported in a module file it declares, nor those another case's
    // compilation reported in its file.
    #[test]
    fn a_planted_case_expects_only_its_own_diagnostics_in_its_file() {
        let case = |stem: &str| UiCase {
            stem: stem.to_owned(),
            is_test: false,
            text: String::new(),
            stderr: String::new(),
        };
        let lint = "nami_test_gate_in_body";
        let in_case = diagnostic("gate.rs:13:5", lint, "error");
        let in_module = diagnostic("gate_module.rs:8:5", lint, "error");
        let in_module_of_case = Diagnostic { target: "gate".to_owned(), ..in_module.clone() };
        let in_case_of_other = Diagnostic { target: "other".to_owned(), ..in_case.clone() };
        let expected = [in_case.clone(), in_module_of_case, in_case_of_other, in_module.clone()];
        let of_gate = super::planted_expectation(&expected, &case("gate"));
        assert_eq!(of_gate, [&in_case], "the case's own, in its own file");
        let of_module = super::planted_expectation(&expected, &case("gate_module"));
        assert_eq!(of_module, [&in_module], "the module's case, compiled as a case of its own");
    }

    // Goal: a file is the same in the base only when both trees hold it with the same bytes, so
    // a case whose module file the PR changed is not labelled as in the base.
    #[test]
    fn a_module_file_the_pr_changed_is_not_as_in_the_base() {
        let base = Scratch::new("ratchet-ui-same-base");
        let head = Scratch::new("ratchet-ui-same-head");
        base.write("lints/ui/gate_module.rs", "mod a;\n");
        head.write("lints/ui/gate_module.rs", "mod a;\n");
        base.write("lints/ui/changed.rs", "fn a() {}\n");
        head.write("lints/ui/changed.rs", "fn b() {}\n");
        head.write("lints/ui/added.rs", "fn a() {}\n");
        let same = |file: &str| super::same_in_base(base.root(), head.root(), file);
        assert!(same("gate_module.rs"), "the same bytes in both");
        assert!(!same("changed.rs"), "changed by the PR");
        assert!(!same("added.rs"), "added by the PR");
        assert!(!same("missing.rs"), "in neither tree");
    }

    // Goal: a missing diagnostic is a finding at its place; a head that reports nothing at all
    // gets one more finding that quotes its output, and nothing expected means no finding.
    #[test]
    fn missing_diagnostics_are_findings() {
        let expected = [diagnostic("main.rs:4:1", "nami_recursion", "error")];
        let places = |actual: &[Diagnostic]| -> Vec<String> {
            let findings = missing_diagnostics(&expected, actual, "error: cannot build");
            findings.into_iter().map(|finding| finding.place).collect()
        };
        assert_eq!(places(&[]), ["lints/ui/main.rs:4:1", "lints/ui"]);
        let other = diagnostic("main.rs:9:1", "nami_recursion", "error");
        assert_eq!(places(slice::from_ref(&other)), ["lints/ui/main.rs:4:1"]);
        assert_eq!(places(&expected), Vec::<String>::new());
        assert!(missing_diagnostics(&[], &[], "").is_empty(), "nothing expected");
    }

    // Goal: an end-to-end run counts only in its case's directory of a crate at a plain path,
    // and only when its exit code agrees with the errors it printed: not when it was killed,
    // exited 0 beside an error, or failed without one. There, each expected diagnostic must be
    // at the planted path.
    #[test]
    fn end_to_end_runs_are_read_strictly() {
        let alone = |run: &Run| run.covers.first().cloned().expect("a run holds a planting");
        let judge_dylint = |run: &Run, expected: &[&Diagnostic]| {
            judge_dylint(run, &alone(run), "examples", expected)
        };
        let run = |placement: &str, exit: Option<i32>, stderr: &str| {
            shared_run(&[covered("lints/ui/main.rs", placement)], exit, stderr)
        };
        let expected = diagnostic("main.rs:4:1", "nami_recursion", "error");
        let placement = "crates/a/examples/r1.rs";
        let printed = "error: recursive\n  --> crates/a/examples/r1.rs:4:1\n";
        assert_eq!(judge_dylint(&run(placement, Some(101), printed), &[&expected]), Ok(Vec::new()));
        assert_eq!(judge_dylint(&run(placement, Some(0), ""), &[&expected]).unwrap().len(), 1);
        assert!(judge_dylint(&run(placement, None, printed), &[&expected]).is_err(), "killed");
        let clean_exit = judge_dylint(&run(placement, Some(0), printed), &[&expected]).unwrap_err();
        assert!(clean_exit.contains("exited 0 and printed 1 error"), "{clean_exit}");
        let broke =
            judge_dylint(&run(placement, Some(101), "error: could not compile"), &[&expected]);
        assert!(broke.unwrap_err().contains("exited 101 without an error diagnostic"));
        let colored = "\u{1b}[1m\u{1b}[91merror\u{1b}[0m: recursive\n  --> \
                       crates/a/examples/r1.rs:9:9\n";
        let quoted = judge_dylint(&run(placement, Some(101), colored), &[&expected]).unwrap();
        assert_eq!(quoted.len(), 1, "read in color, the error is at another place");
        assert!(quoted.iter().all(|f| !f.message.contains('\u{1b}')), "quoted without color");
        assert!(judge_dylint(&run("crates/a/src/r1.rs", Some(101), printed), &[]).is_err());
        assert!(judge_dylint(&run("docs/examples/r1.rs", Some(101), printed), &[]).is_err());
        assert!(judge_dylint(&run("crates/../examples/r1.rs", Some(101), printed), &[]).is_err());
        let bench = "crates/a/benches/r1.rs";
        let in_bench = "error: recursive\n  --> crates/a/benches/r1.rs:4:1\n";
        let benchmark = run(bench, Some(101), in_bench);
        let as_bench = super::judge_dylint(&benchmark, &alone(&benchmark), "benches", &[&expected]);
        assert_eq!(as_bench, Ok(Vec::new()), "a test harness is judged in benches/");
        assert!(judge_dylint(&run(bench, Some(101), in_bench), &[]).is_err(), "not an example");
        let in_examples = run(placement, Some(101), printed);
        let example = super::judge_dylint(&in_examples, &alone(&in_examples), "benches", &[]);
        assert!(example.unwrap_err().contains("not in benches/"), "not a benchmark");
    }

    // Goal: in a run that holds several plantings, each is judged only on what the run reports
    // at its own path: a diagnostic at another planting's path does not count for it, and an
    // exit that disagrees says how many plantings the run holds (ADR-20261216-0922, point 2).
    #[test]
    fn a_shared_run_judges_each_planting_at_its_own_path() {
        let (first, second) = ("crates/a/examples/r1.rs", "crates/b/examples/r2.rs");
        let plantings = [covered("lints/ui/main.rs", first), covered("lints/ui/other.rs", second)];
        let expected = diagnostic("main.rs:4:1", "nami_recursion", "error");
        let printed = "error: recursive\n  --> crates/a/examples/r1.rs:4:1\n";
        let run = shared_run(&plantings, Some(101), printed);
        let judge = |planting: &Covered| judge_dylint(&run, planting, "examples", &[&expected]);
        assert_eq!(judge(&plantings[0]), Ok(Vec::new()), "reported at its own path");
        let elsewhere = judge(&plantings[1]).unwrap();
        let places: Vec<&str> = elsewhere.iter().map(|finding| finding.place.as_str()).collect();
        assert_eq!(
            places,
            ["lints/ui/main.rs:4:1"],
            "the other path does not count: {elsewhere:?}"
        );
        assert!(elsewhere[0].message.contains(second), "names its own placement: {elsewhere:?}");
        let clean = shared_run(&plantings, Some(0), printed);
        let disagrees = judge_dylint(&clean, &plantings[1], "examples", &[]).unwrap_err();
        let named = "`xtask dylint` on lints/ui/other.rs exited 0 and printed 1 error \
                     diagnostic(s), in a run that holds 2 planting(s)";
        assert!(disagrees.contains(named), "{disagrees}");
    }

    // Goal: a finding quotes the first error outside the planted files, with its place, not a
    // planted file's error nor a warning before it, and quotes only the output's end without one.
    #[test]
    fn a_finding_quotes_the_first_error_outside_the_planted_files() {
        let planting = covered("lints/ui/main.rs", "crates/a/examples/r1.rs");
        let expected = diagnostic("main.rs:4:1", "nami_recursion", "error");
        let message = |stderr: &str| {
            let run = shared_run(slice::from_ref(&planting), Some(101), stderr);
            let findings = judge_dylint(&run, &planting, "examples", &[&expected]).unwrap();
            assert_eq!(findings.len(), 1, "the case is still not reported: {findings:?}");
            findings[0].message.clone()
        };
        let planted = "warning: unused\n --> crates/a/src/b.rs:1:1\n\
                       error: planted\n --> crates/a/examples/r1.rs:9:9\n\
                       warning: same place\n --> crates/a/src/lib.rs:44:9\n";
        let library = "error: no such loop\n  --> crates/a/src/lib.rs:44:9\n\
                       error: later\n --> crates/a/src/lib.rs:50:1\n";
        let quoted = message(&format!("{planted}{library}a\nb\nc\nd\n"));
        let first =
            "compiled: error: no such loop --> crates/a/src/lib.rs:44:9. Output: a | b | c | d";
        assert!(quoted.ends_with(first), "{quoted}");
        let alone = message(&format!("{planted}a\nb\nc\nd\n"));
        assert!(alone.ends_with("(ADR-0022). Output: a | b | c | d"), "{alone}");
    }

    // Goal: the plantings of one directory share one run unless two are at one path; a planting
    // of another directory, or one that clashes with one in every run of its directory, opens one
    // more run, and each run keeps the order in which its plantings were drawn
    // (ADR-20261216-0922, points 1 and 3).
    #[test]
    fn plantings_of_one_directory_share_a_run_unless_they_clash() {
        let case_at = |placement: &str| covered("lints/ui/main.rs", placement);
        let together = [
            case_at("crates/a/examples/r1.rs"),
            case_at("crates/a/examples/r2.rs"),
            case_at("crates/a/examples/r3.rs"),
        ];
        let one = super::shared_runs(&together, &[false; 3]);
        assert_eq!(one, [vec![0, 1, 2]], "one run for one directory: {one:?}");
        let apart = [
            case_at("crates/a/examples/r1.rs"),
            case_at("crates/b/examples/r2.rs"),
            case_at("crates/a/benches/r3.rs"),
            case_at("crates/a/tests/r4.rs"),
            case_at("crates/a/examples/r5.rs"),
        ];
        let split = super::shared_runs(&apart, &[false; 5]);
        assert_eq!(
            split,
            [vec![0, 4], vec![1], vec![2], vec![3]],
            "a run per directory: {split:?}"
        );
        let clashing = [
            case_at("crates/a/examples/r1.rs"),
            case_at("crates/a/examples/r1.rs"),
            case_at("crates/a/examples/r2.rs"),
            case_at("crates/a/examples/r1.rs/r9.rs"),
            case_at("crates/a/examples/r1.rs"),
        ];
        let opened = super::shared_runs(&clashing, &[false; 5]);
        let expected = [vec![0, 2], vec![1], vec![3], vec![4]];
        assert_eq!(opened, expected, "a clash opens a run: {opened:?}");
        assert!(super::shared_runs(&[], &[]).is_empty(), "nothing planted, no run");
    }

    // Goal: a case that reports no error goes in a run of its own, after the shared runs, also
    // beside other plantings of its directory and one at its path, so that the run's exit is its
    // own (ADR-20261216-0922, point 3).
    #[test]
    fn a_case_without_an_error_runs_alone() {
        let case_at = |placement: &str| covered("lints/ui/main.rs", placement);
        let plantings = [
            case_at("crates/a/examples/r1.rs"),
            case_at("crates/a/examples/r2.rs"),
            case_at("crates/a/examples/r3.rs"),
            case_at("crates/a/examples/r2.rs"),
            case_at("crates/a/tests/r4.rs"),
        ];
        let runs = super::shared_runs(&plantings, &[false, true, false, true, false]);
        assert_eq!(
            runs,
            [vec![0, 2], vec![4], vec![1], vec![3]],
            "each quiet case alone: {runs:?}"
        );
        let alone = super::shared_runs(&plantings[..2], &[true, true]);
        assert_eq!(alone, [vec![0], vec![1]], "quiet cases never share: {alone:?}");
    }

    // Goal: a case reports an error when its `.stderr` locates one in its own file; a warning
    // there, an error in a module file it declares, and no `.stderr` at all do not count.
    #[test]
    fn a_case_reports_an_error_only_in_its_own_file() {
        let with = |stderr: &str| UiCase {
            stem: "quiet".to_owned(),
            is_test: false,
            text: String::new(),
            stderr: stderr.to_owned(),
        };
        let error = "error: recursive\n  --> $DIR/quiet.rs:3:1\n";
        assert!(super::reports_an_error(&with(error)), "an error in its own file");
        let warning = "warning: recursive\n  --> $DIR/quiet.rs:3:1\n";
        assert!(!super::reports_an_error(&with(warning)), "a warning is no error");
        let elsewhere = "error: recursive\n  --> $DIR/quiet_module.rs:3:1\n";
        assert!(!super::reports_an_error(&with(elsewhere)), "a module file is not planted");
        assert!(!super::reports_an_error(&with("")), "no .stderr, no error");
    }

    // Goal: the probe's run counts only directly in a crate's `tests/`, where cargo compiles it
    // as an integration test, and each diagnostic the base's library reports on the probe that
    // the head's `xtask dylint` does not is a finding at the wrapper, which names the probe.
    #[test]
    fn the_probe_is_judged_in_tests() {
        let run = |placement: &str, exit: Option<i32>, stderr: &str| {
            shared_run(&[covered("xtask/src/dylint.rs", placement)], exit, stderr)
        };
        let expected = diagnostic("tests/probe.rs:3:1", "nami_recursion", "error");
        let placement = "crates/a/tests/r1.rs";
        let printed = "error: recursive\n  --> crates/a/tests/r1.rs:3:1\n";
        let judge = |probe: &Run| {
            let planted = probe.covers.first().expect("the probe's run holds it");
            judge_dylint(probe, planted, "tests", &[&expected])
        };
        assert_eq!(judge(&run(placement, Some(101), printed)), Ok(Vec::new()), "reported");
        let missing = judge(&run(placement, Some(0), "")).unwrap();
        let places: Vec<&str> = missing.iter().map(|finding| finding.place.as_str()).collect();
        assert_eq!(places, ["xtask/src/dylint.rs"], "{missing:?}");
        assert!(missing[0].message.contains("the ratchet's probe, an integration test"));
        assert!(missing[0].message.contains("`nami_recursion` at 3:1"), "{missing:?}");
        let nested = "crates/a/tests/sub/r1.rs";
        assert!(judge(&run(nested, Some(0), "")).unwrap_err().contains("not in tests/"));
        let example = "crates/a/examples/r1.rs";
        assert!(judge(&run(example, Some(0), "")).unwrap_err().contains("not in tests/"));
    }
}
