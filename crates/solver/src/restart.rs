//! Checkpoints and restart, which refuse a different build (ADR-0041, points 7 and 8).
//!
//! **A checkpoint** is an output time of an output of kind `checkpoint`, a directory
//! `<run>/<name>/NNNNNN.ndf` (`crate::output`): it holds the exact bits of each block's interior
//! cells, the time, the steps, the build fields and the resolved configuration. `restart
//! <checkpoint>` (`crate::cli`) reads it ([`read`]), compares its build with the running one
//! ([`checked`]), reads its configuration with the command line's `--set`s, sets the solver's
//! state, time and steps from it (`Solver::restore` in `crate::time_loop`), and runs on to the end
//! time. The checkpoint holds no ghost cells: each stage of a step fills them before it reads
//! them. A problem binary that compiles several combinations chooses, before the comparison, the
//! one that the checkpoint's configuration names, so a restart runs the combination of the
//! checkpoint's run, and the comparison of the `combination` field holds it to the type that the
//! build which wrote the checkpoint ran.
//!
//! The restart writes each checkpoint output and each reduction (`crate::reduction`) of the
//! configuration on from the output time that `Schedule::output_after` in `crate::cli` gives for
//! the checkpoint's time, under the number that a run from time 0 gives it, and refuses a restart
//! whose first output would replace the checkpoint. An earlier run's output of the same number is
//! replaced whole. In the file of each `scalars` output in its run's directory, it keeps the lines
//! of the steps before the checkpoint's, and that step's own line only when the step falls on the
//! output's interval, cuts the rest, and appends its own ([`diagnostics_kept`]).
//!
//! **Bit for bit.** A `--set` on restart may change only what cannot change bits: the end time,
//! the run's directory, the memory budget (`crate::cli::RESTART_KEYS`), the step intervals of the
//! `scalars` outputs, and the keys of a reduction besides its kind and time interval, such as a
//! cast's precision, which decide what it stores of the state. A time interval may not change,
//! of a checkpoint output or of a reduction: its output times shorten steps. With the same build,
//! the restarted run's outputs then hold the same bits, times and step counts as the uninterrupted
//! run's (ADR-0041, point 8), when the checkpoint is one of the uninterrupted run's outputs, a
//! state that run passes through: an output of the middle of a run, or the last output of a run
//! stopped by `time.end` at a time that is a whole number of the intervals of a checkpoint output
//! or a reduction in `f64`, unless another of them has a time one float before it. A stopped run
//! folds that time into its end time, and the uninterrupted run stops at both: with intervals of
//! 0.1 and 0.3, a run stopped at `9 × 0.1 = 0.9` does not stop at `3 × 0.3 = 0.8999999999999999`. A
//! run stopped at another time took a last step shortened to it, which the uninterrupted run does
//! not take, so it is another run, and the restart goes on from its state as a run from that state
//! does. Its first output is the one that `output_after` gives, whose doc states the rule in
//! floats: with an interval of 0.1 and an end time of 1.0, output 4, at 0.4, after a stop at 0.3,
//! with output 3 at `3 × 0.1 = 0.30000000000000004`, a float later, and output 3, at `3 ×
//! 0.1`, after a stop at 0.25. Its outputs are at the uninterrupted run's times, and their step
//! counts and values may differ from that run's: the values by rounding after a stop one float
//! before an output time, and by the scheme's truncation error after a stop between output times.
//! [`diagnostics_kept`] says when a `scalars` file is the uninterrupted run's, and names the cases
//! where it is not.
//!
//! **At the checkpoint's own time** a restart writes no output. A run of several outputs whose
//! times coincide writes them one after another, the reductions after the checkpoints, so one that
//! was killed between two of them lacks the second, and a restart from the first does not write it.
//!
//! **What refuses a restart.** A difference in a field that affects bits ([`COMPARED`]): the
//! results version, the `rustc` version, the `Cargo.lock` hash and the compiled combination. The
//! format's major version, the fifth such field, is compared by `ndf::read`, which refuses an
//! output of another one before its fields are read. The commit, the tree state, the target and
//! its CPU flags are recorded and not compared: ADR-0041 promises the same bits across them. A
//! refusal is an operating error ([`Reason::Build`]), never a panic.
//!
//! **`--allow-different-build`** restarts anyway, from a checkpoint of the same major version of
//! the format: it cannot override the reader's refusal of another one. Every checkpoint of the
//! restarted run then names the fields that differed in its index's `different_build`, together
//! with those that the checkpoint's own `different_build` named ([`Checkpoint::different_build`]):
//! once a run has crossed builds, each later checkpoint says so, also after a restart by the same
//! build.

use core::error::Error;
use core::fmt;
use std::path::Path;

use ndf::error::Error as NdfError;
use ndf::index;

use crate::build_fields::BuildFields;
use crate::config::echo;
use crate::output::{self, Output};
use crate::time_loop::StepCount;

/// The fields of the index's `[build]` that affect bits and that [`differences`] compares, in
/// the index's order. The format's major version is compared by the reader.
pub const COMPARED: [&str; 4] = ["results_version", "rustc", "cargo_lock", "combination"];

/// The fix that a refused restart names.
const FIX_BUILD: &str = "restart with the build that wrote the checkpoint, or pass \
                         --allow-different-build to accept results whose bits may differ";

/// The running build, as a restart compares it with a checkpoint.
#[derive(Clone, Copy, Debug)]
pub struct Running<'build> {
    /// The results version of the running build: `crate::output::RESULTS_VERSION`.
    pub results_version: u32,
    /// The build fields of the running build: `BuildFields::current()`.
    pub build: &'build BuildFields,
    /// The type names of the compiled combination, as the outputs record them.
    pub combination: &'build str,
}

/// Whether a restart accepts a checkpoint of a different build: `--allow-different-build`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DifferentBuild {
    /// A difference in a field of [`COMPARED`] refuses the restart: the default.
    Refused,
    /// The restart goes on, and its outputs record the fields that differed.
    Allowed,
}

/// A compared field in which a checkpoint differs from the running build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Difference {
    /// The field's key in the index: one of [`COMPARED`].
    pub field: &'static str,
    /// The checkpoint's value.
    pub checkpoint: Box<str>,
    /// The running build's value.
    pub running: Box<str>,
}

/// A checkpoint that a restart may start from: read, and its build compared.
#[derive(Clone, Debug, PartialEq)]
pub struct Checkpoint {
    /// The directory it was read from, `NNNNNN.ndf`, as the command line names it.
    pub path: Box<Path>,
    /// The output that holds it.
    pub output: Output,
    /// The steps that the run had taken, which fit in a [`StepCount`].
    pub steps: StepCount,
    /// What the restarted run's outputs record as their `different_build`: the fields that the
    /// checkpoint's `different_build` named and those in which it differs from the running
    /// build, in the order of [`COMPARED`], separated by commas; empty if none.
    pub different_build: Box<str>,
}

/// A checkpoint that a restart refuses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestartError {
    /// What is wrong, for code that reacts to it.
    pub reason: Reason,
    /// One line: the checkpoint's path, what is wrong and the fix.
    pub message: Box<str>,
}

/// What is wrong with a refused checkpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// It cannot be read as a checkpoint, or its index holds what no run writes.
    Read,
    /// A build that differs in a field of [`COMPARED`] wrote it, and the restart was not told
    /// to allow that.
    Build,
}

impl fmt::Display for RestartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        assert!(!self.message.is_empty(), "a restart error has a message");
        assert!(!self.message.contains('\n'), "a restart error's message is one line");
        f.write_str(&self.message)
    }
}

impl Error for RestartError {}

impl From<NdfError> for RestartError {
    /// The reader's error, whose message names the path and the fix already.
    fn from(error: NdfError) -> Self {
        assert!(!error.message.is_empty(), "an output error has a message");
        Self { reason: Reason::Read, message: error.message }
    }
}

/// Reads the checkpoint in the directory `path`, without comparing its build.
///
/// [`checked`] compares it next. In between, a problem binary that compiles several
/// combinations reads the checkpoint's configuration, to choose the combination of the
/// checkpoint's run (`crate::cli`).
///
/// # Errors
///
/// [`Reason::Read`] when it cannot be read as a checkpoint (`crate::output::read`).
pub fn read(path: &Path) -> Result<Output, RestartError> {
    assert!(!path.as_os_str().is_empty(), "the command line names the checkpoint");
    let output = output::read(path)?;
    assert!(!output.blocks.is_empty(), "a checkpoint holds a block");
    Ok(output)
}

/// The checkpoint `output`, read from `path`, with its build compared with `running`. A build
/// that differs in a field of [`COMPARED`] is refused unless `different_build` is
/// [`DifferentBuild::Allowed`].
///
/// # Errors
///
/// [`Reason::Read`] when its step count does not fit in a [`StepCount`], or when its
/// `different_build` names a field outside [`COMPARED`]; [`Reason::Build`] for a build that
/// differs and is not allowed.
pub fn checked(
    path: &Path,
    output: Output,
    running: Running<'_>,
    different_build: DifferentBuild,
) -> Result<Checkpoint, RestartError> {
    let index = &output.index;
    let refused = |reason: Reason, problem: &str, fix: &str| {
        let shown = echo(&path.to_string_lossy());
        let message = format!("{shown}: {problem}; {fix}");
        assert!(!message.contains('\n'), "a restart error is one line (ADR-0041): {message}");
        RestartError { reason, message: message.into_boxed_str() }
    };
    let Ok(steps) = u32::try_from(index.moment.steps) else {
        let problem = format!("the checkpoint's {} steps do not fit in u32", index.moment.steps);
        return Err(refused(Reason::Read, &problem, "it is damaged; write it again"));
    };
    let build = &index.description.build;
    let found = differences(build, running);
    let record = recorded(&build.different_build, &found)
        .map_err(|problem| refused(Reason::Read, &problem, "it is damaged; write it again"))?;
    if !found.is_empty() && different_build == DifferentBuild::Refused {
        return Err(refused(Reason::Build, &refusal(&found), FIX_BUILD));
    }
    let blocks = u32::try_from(output.blocks.len()).expect("a count of blocks fits in u32");
    assert_eq!(blocks, index.table.count, "the reader gives the values of every block");
    let checkpoint = Checkpoint {
        path: Box::from(path),
        steps: StepCount::new(steps),
        different_build: record.into_boxed_str(),
        output,
    };
    Ok(checkpoint)
}

/// The start of the file `text` of a `scalars` output that a restart from a checkpoint after
/// `steps` steps keeps.
///
/// It keeps the lines of the steps before the checkpoint's, and the line of that step itself
/// when the step falls on the output's interval, `interval` steps. The lines after them are
/// those of steps after the checkpoint's, of the end of a run stopped at the checkpoint, or of
/// the checkpoint's step when it does not fall on `interval`, which another interval than the
/// earlier run's gives. A last line without its line break, which a run cut short leaves, is
/// dropped too.
///
/// The kept lines are those that the uninterrupted run writes up to the checkpoint, so that the
/// restarted run's lines, appended to them, make that run's file, when the checkpoint is a state
/// that run passes through (the module's **Bit for bit**), the restart writes into the directory
/// of the run that wrote the checkpoint, and `interval` is that run's. In the following cases, not:
///
/// - From the end of a run stopped at a time that is not a whole number of the intervals of a
///   checkpoint output or a reduction in `f64`, such as 0.25 or 0.3 with an interval of 0.1, or one
///   float after a time of another of them, such as 0.9 with 0.1 and 0.3, the kept line of the
///   checkpoint's step, when it falls on the interval, is the stopped run's line of its shortened
///   last step, and the restart's lines go on from that run's state.
/// - In another directory, the restart keeps the lines of the output's file there, if any: in a
///   directory without one, nothing, so the file holds only the restart's lines.
/// - With another interval, the kept lines follow the earlier one and the restart's the new one,
///   and the new one decides whether the checkpoint's own line stays: from 3 to 2 at a checkpoint
///   after 9 steps, the file holds the lines of steps 3 and 6, then 10, 12 and on; the line of step
///   9 is cut, and the restart does not write it again.
///
/// # Errors
///
/// What is wrong, naming the line, when a whole line kept so far does not start with its step.
pub fn diagnostics_kept(text: &str, steps: StepCount, interval: u32) -> Result<&str, String> {
    assert!(interval > 0, "the output's step interval is positive");
    let checkpoint = u64::from(steps.value());
    let mut kept = 0;
    for (line, number) in text.split_inclusive('\n').zip(1_u32..) {
        // #[gamma::skip(loop.break_to_continue, reason = "only the last line can lack its break")]
        let Some(body) = line.strip_suffix('\n') else {
            break;
        };
        let digits = body.strip_prefix("{\"step\":").and_then(|rest| rest.split_once(','));
        let step = digits.and_then(|(count, _)| count.parse::<u64>().ok()).ok_or_else(|| {
            format!("line {number} is not a line of diagnostics with its step: `{body}`")
        })?;
        let on_interval = checkpoint.is_multiple_of(u64::from(interval));
        if step > checkpoint || (step == checkpoint && !on_interval) {
            break;
        }
        kept += line.len();
    }
    let lines = text.get(..kept).expect("the kept lines lie within the file");
    assert!(lines.is_empty() || lines.ends_with('\n'), "a restart keeps whole lines");
    Ok(lines)
}

/// The fields of [`COMPARED`] in which `checkpoint` differs from `running`, in that order.
#[must_use]
pub fn differences(checkpoint: &index::BuildFields, running: Running<'_>) -> Box<[Difference]> {
    let compared: [(&str, String, String); 4] = [
        (
            "results_version",
            checkpoint.results_version.to_string(),
            running.results_version.to_string(),
        ),
        ("rustc", checkpoint.rustc.to_string(), running.build.rustc.to_string()),
        ("cargo_lock", checkpoint.cargo_lock.to_string(), running.build.cargo_lock.to_string()),
        ("combination", checkpoint.combination.to_string(), running.combination.to_string()),
    ];
    let fields = compared.iter().map(|(field, _, _)| *field);
    assert!(fields.eq(COMPARED), "the comparison follows COMPARED");
    let found: Box<[Difference]> = compared
        .into_iter()
        .zip(COMPARED)
        .filter(|((_, ours, theirs), _)| ours != theirs)
        .map(|((_, ours, theirs), field)| Difference {
            field,
            checkpoint: ours.into_boxed_str(),
            running: theirs.into_boxed_str(),
        })
        .collect();
    assert!(found.len() <= COMPARED.len(), "each compared field differs at most once");
    found
}

/// What a refusal says about `differences`: each field, with the checkpoint's value and the
/// running build's.
#[must_use]
pub fn refusal(differences: &[Difference]) -> String {
    assert!(!differences.is_empty(), "a refusal names a difference");
    let named: Vec<String> = differences
        .iter()
        .map(|difference| {
            let Difference { field, checkpoint, running } = difference;
            let shown = echo(checkpoint);
            format!("{field} is \"{shown}\" in the checkpoint and \"{running}\" here")
        })
        .collect();
    let text = format!(
        "the checkpoint was written by a build that differs in what affects bits: {}",
        named.join(", ")
    );
    assert!(!text.contains('\n'), "a refusal is one line");
    text
}

/// The `different_build` of the restarted run's outputs: the fields that `previous`, the
/// checkpoint's own `different_build`, names, and those of `differences`, in the order of
/// [`COMPARED`], separated by commas.
///
/// # Errors
///
/// What is wrong when `previous` is not empty and names a field outside [`COMPARED`].
pub fn recorded(previous: &str, differences: &[Difference]) -> Result<String, String> {
    let named: Vec<&str> =
        if previous.is_empty() { Vec::new() } else { previous.split(',').collect() };
    if let Some(unknown) = named.iter().find(|field| !COMPARED.contains(field)) {
        return Err(format!(
            "the checkpoint's different_build names `{}`, not one of {}",
            echo(unknown),
            COMPARED.join(", ")
        ));
    }
    let fields: Vec<&str> = COMPARED
        .into_iter()
        .filter(|field| {
            named.contains(field) || differences.iter().any(|found| found.field == *field)
        })
        .collect();
    assert!(fields.len() >= differences.len(), "every difference is recorded");
    assert!(named.iter().all(|field| fields.contains(field)), "every named field is recorded");
    Ok(fields.join(","))
}

#[cfg(test)]
mod tests {
    use core::slice;
    use std::path::Path;

    use ndf::blocks::{RECORD_BYTES, TableShape};
    use ndf::index;

    use super::{
        COMPARED, Difference, DifferentBuild, Reason, Running, checked, diagnostics_kept,
        differences, recorded, refusal,
    };
    use crate::build_fields::BuildFields;
    use crate::output::{Output, RESULTS_VERSION, unit_mesh, variables};
    use crate::time_loop::StepCount;

    /// The combination that the tests' running build compiled.
    const COMBINATION: &str = "solver::problem::AdvectionDonorCellLlf";

    /// The build fields of a checkpoint that the running build of the tests wrote.
    fn recorded_build() -> index::BuildFields {
        let BuildFields { commit, tree, rustc, cargo_lock, target, cpu_flags } =
            BuildFields::current();
        assert!(!rustc.is_empty(), "the running build names its compiler");
        index::BuildFields {
            results_version: RESULTS_VERSION,
            commit,
            tree: tree.text().into(),
            rustc,
            cargo_lock,
            target,
            cpu_flags,
            combination: COMBINATION.into(),
            different_build: "".into(),
        }
    }

    // Goal: a checkpoint of the running build differs in nothing, and one that differs in each
    // field of COMPARED differs in exactly that field, with both values.
    #[test]
    fn each_compared_field_is_a_difference() {
        let build = BuildFields::current();
        let running =
            Running { results_version: RESULTS_VERSION, build: &build, combination: COMBINATION };
        assert!(
            differences(&recorded_build(), running).is_empty(),
            "the same build differs in nothing"
        );
        for field in COMPARED {
            let mut checkpoint = recorded_build();
            match field {
                "results_version" => checkpoint.results_version += 1,
                "rustc" => checkpoint.rustc = "rustc 0.1.0 (made up)".into(),
                "cargo_lock" => checkpoint.cargo_lock = "fnv1a64:0000000000000000".into(),
                "combination" => checkpoint.combination = "AnotherCombination".into(),
                other => panic!("COMPARED names {other}, which this test does not change"),
            }
            let found = differences(&checkpoint, running);
            assert_eq!(found.len(), 1, "{field}: one difference");
            let difference = found.first().expect("one difference");
            assert_eq!(difference.field, field, "the difference names its field");
            assert_ne!(difference.checkpoint, difference.running, "{field}: the values differ");
        }
        assert_eq!(COMPARED, ["results_version", "rustc", "cargo_lock", "combination"]);
    }

    // Goal: the commit, the tree state, the target and the CPU flags are recorded but do not
    // refuse a restart (ADR-0041, point 7).
    #[test]
    fn the_commit_tree_and_target_are_not_compared() {
        let build = BuildFields::current();
        let running =
            Running { results_version: RESULTS_VERSION, build: &build, combination: COMBINATION };
        let mut checkpoint = recorded_build();
        checkpoint.commit = "0123456789abcdef0123456789abcdef01234567".into();
        checkpoint.tree = "made-up".into();
        checkpoint.target = "made-up-target-triple".into();
        checkpoint.cpu_flags = "made-up".into();
        assert_ne!(checkpoint, recorded_build(), "the build fields differ");
        assert!(differences(&checkpoint, running).is_empty(), "none of them is compared");
    }

    // Goal: a refusal names each field that differs with both values, on one line.
    #[test]
    fn a_refusal_names_each_field_and_both_values() {
        let found = [
            Difference {
                field: "rustc",
                checkpoint: "rustc 1.0".into(),
                running: "rustc 2.0".into(),
            },
            Difference { field: "combination", checkpoint: "A".into(), running: "B".into() },
        ];
        let text = refusal(&found);
        assert!(
            text.contains("rustc is \"rustc 1.0\" in the checkpoint and \"rustc 2.0\" here"),
            "{text}"
        );
        assert!(text.contains("combination is \"A\" in the checkpoint and \"B\" here"), "{text}");
        assert!(!text.contains('\n'), "one line: {text}");
    }

    // Goal: the recorded fields are those the checkpoint named and those that differ now, once
    // each, in the order of COMPARED; a name outside COMPARED is refused.
    #[test]
    fn the_recorded_fields_join_the_checkpoints_and_the_new_ones() {
        let rustc = Difference { field: "rustc", checkpoint: "a".into(), running: "b".into() };
        assert_eq!(recorded("", &[]).as_deref(), Ok(""), "nothing differs, nothing is recorded");
        assert_eq!(recorded("", slice::from_ref(&rustc)).as_deref(), Ok("rustc"));
        assert_eq!(
            recorded("combination", slice::from_ref(&rustc)).as_deref(),
            Ok("rustc,combination")
        );
        assert_eq!(recorded("rustc", &[rustc]).as_deref(), Ok("rustc"), "each field once");
        assert_eq!(recorded("rustc", &[]).as_deref(), Ok("rustc"), "a crossing stays recorded");
        let error = recorded("rustc,commit", &[]).expect_err("commit is not compared");
        assert!(error.contains("names `commit`"), "{error}");
    }

    // Goal: a restart keeps the lines of the steps before its checkpoint's, and the line of
    // that step only when it falls on the interval: the lines that the uninterrupted run wrote
    // up to there. The end line of a run stopped off the interval, later lines and a last line
    // cut short are cut; a whole line without its step is refused.
    #[test]
    fn a_restart_keeps_the_diagnostics_up_to_its_checkpoint() {
        let lines = [
            "{\"step\":3,\"time\":1e-1}\n",
            "{\"step\":6,\"time\":2e-1}\n",
            "{\"step\":7,\"time\":2.5e-1}\n",
            "{\"step\":9,\"ti",
        ];
        let text = lines.concat();
        let first = |count: usize| lines.get(..count).expect("four lines").concat();
        let kept = |steps: u32| diagnostics_kept(&text, StepCount::new(steps), 3).map(str::len);
        assert_eq!(kept(2), Ok(0), "before the first line, none");
        assert_eq!(kept(6), Ok(first(2).len()), "the checkpoint's own line on the interval");
        assert_eq!(kept(7), Ok(first(2).len()), "not the end line of a run stopped off it");
        assert_eq!(kept(8), Ok(first(3).len()), "the lines before the checkpoint");
        assert_eq!(kept(9), Ok(first(3).len()), "not a line cut short");
        let error =
            diagnostics_kept("{\"step\":3,\"time\":1e-1}\nnot a line\n", StepCount::new(6), 3)
                .expect_err("a line without its step");
        assert!(error.starts_with("line 2 is not a line of diagnostics"), "{error}");
    }

    // Goal: a restart reads no line after the first one it cuts, so a line there without its step
    // refuses nothing.
    #[test]
    fn a_line_after_the_first_cut_one_is_not_read() {
        let text = "{\"step\":3,\"time\":1e-1}\n{\"step\":9,\"time\":3e-1}\nnot a line\n";
        let first = text.split_inclusive('\n').next().expect("three lines");
        assert_eq!(diagnostics_kept(text, StepCount::new(6), 3), Ok(first));
    }

    /// A checkpoint of one cell after `steps` steps, whose build records `different_build`.
    fn checkpoint(steps: u64, different_build: &str) -> Output {
        let description = index::Description {
            output: index::OutputSection {
                name: "restart".into(),
                kind: "checkpoint".into(),
                parameters: Box::default(),
            },
            problem: index::ProblemSection {
                name: "test".into(),
                system: "advection".into(),
                parameters: Box::default(),
            },
            mesh: unit_mesh([1, 1, 1]),
            variables: variables(&["u"]),
            build: index::BuildFields {
                different_build: different_build.into(),
                ..recorded_build()
            },
        };
        assert_eq!(description.variables.len(), 1, "one variable");
        let index = index::Index {
            minor: index::MINOR,
            moment: index::Moment { time: 0.5, steps },
            description,
            table: TableShape { count: 1, record_bytes: RECORD_BYTES },
            file_count: 1,
        };
        Output { index, configuration: "".into(), blocks: Box::new([Box::new([1.0])]) }
    }

    // Goal: a checkpoint whose index holds what no run writes is refused with one line that names
    // the checkpoint, what is wrong and the fix, and the error is shown as that line.
    #[test]
    fn a_damaged_checkpoint_is_refused_with_the_fix() {
        let build = BuildFields::current();
        let running =
            Running { results_version: RESULTS_VERSION, build: &build, combination: COMBINATION };
        let read = |output: Output| {
            checked(Path::new("restart/000001.ndf"), output, running, DifferentBuild::Refused)
        };
        let sound = read(checkpoint(u64::from(u32::MAX), "rustc")).expect("a run writes it");
        assert_eq!(sound.steps, StepCount::new(u32::MAX), "the largest count of steps");
        for (output, problem) in [
            (
                checkpoint(u64::from(u32::MAX) + 1, ""),
                "the checkpoint's 4294967296 steps do not fit in u32",
            ),
            (
                checkpoint(1, "commit"),
                "the checkpoint's different_build names `commit`, not one of results_version, \
                 rustc, cargo_lock, combination",
            ),
        ] {
            let error = read(output).expect_err("no run writes it");
            assert_eq!(error.reason, Reason::Read, "{error}");
            let line = format!("restart/000001.ndf: {problem}; it is damaged; write it again");
            assert_eq!(error.to_string(), line);
        }
    }
}
