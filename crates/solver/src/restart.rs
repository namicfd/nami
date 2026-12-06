//! Checkpoints and restart, which refuse a different build (ADR-0041, points 7 and 8).
//!
//! **A checkpoint is an output** (`crate::output`). Every output that `run` writes is one: it
//! holds each block's exact bits, the time, the steps, the build fields and the resolved
//! configuration. `restart <checkpoint>` (`crate::cli`) opens it ([`open`]), which compares its
//! build with the running one, reads its configuration with the command line's `--set`s, sets
//! the solver's state, time and steps from it (`Solver::restore` in `crate::time_loop`), and
//! runs on to the end time. It writes the outputs that the uninterrupted run writes after the
//! checkpoint's time, under the same numbers, and appends to the diagnostics. With the same
//! build and configuration, the restarted run's outputs therefore hold the same bits, the same
//! times and the same step counts as the uninterrupted run's (ADR-0041, point 8).
//!
//! **What refuses a restart.** A difference in a field that affects bits ([`COMPARED`]): the
//! results version, the `rustc` version, the `Cargo.lock` hash and the compiled combination.
//! The format version, the fifth such field, is compared by `crate::output::read`, which
//! refuses a file of another layout before its fields can be read. The commit, the tree state,
//! the target and its CPU flags are recorded and not compared: ADR-0041 promises the same bits
//! across them. A refusal is an operating error ([`Reason::Build`]), never a panic.
//!
//! **`--allow-different-build`** restarts anyway. Every output of the restarted run then names
//! the fields that differed in its header's `different_build`, together with those that the
//! checkpoint's own `different_build` named ([`Checkpoint::different_build`]): once a run has
//! crossed builds, each later output says so, also after a restart by the same build.

use core::fmt;
use std::error::Error;
use std::path::Path;

use crate::build_fields::BuildFields;
use crate::output::{self, Header, Output, OutputError};
use crate::time_loop::StepCount;

/// The header fields that affect bits and that [`differences`] compares, in header order. The
/// fifth, `format_version`, is compared by the reader.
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
    /// The field's key in the header: one of [`COMPARED`].
    pub field: &'static str,
    /// The checkpoint's value.
    pub checkpoint: Box<str>,
    /// The running build's value.
    pub running: Box<str>,
}

/// A checkpoint that a restart may start from: read, and its build compared.
#[derive(Clone, Debug, PartialEq)]
pub struct Checkpoint {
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
    /// The file cannot be read as an output, or its header holds what no run writes.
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

impl From<OutputError> for RestartError {
    /// The reader's error, whose message names the path and the fix already.
    fn from(error: OutputError) -> Self {
        assert!(!error.message.is_empty(), "an output error has a message");
        Self { reason: Reason::Read, message: error.message }
    }
}

/// Reads the checkpoint at `path` and compares its build with `running`. A build that differs
/// in a field of [`COMPARED`] is refused unless `different_build` is [`DifferentBuild::Allowed`].
///
/// # Errors
///
/// [`Reason::Read`] when the file cannot be read as an output (`crate::output::read`), when its
/// step count does not fit in a [`StepCount`], or when its `different_build` names a field
/// outside [`COMPARED`]; [`Reason::Build`] for a build that differs and is not allowed.
pub fn open(
    path: &Path,
    running: Running<'_>,
    different_build: DifferentBuild,
) -> Result<Checkpoint, RestartError> {
    let output = output::read(path)?;
    let header = &output.header;
    let refused = |reason: Reason, problem: &str, fix: &str| {
        let message = format!("{}: {problem}; {fix}", path.display()).replace('\n', " ");
        RestartError { reason, message: message.into_boxed_str() }
    };
    let Ok(steps) = u32::try_from(header.steps) else {
        let problem = format!("the checkpoint's {} steps do not fit in u32", header.steps);
        return Err(refused(Reason::Read, &problem, "the file is damaged; write it again"));
    };
    let found = differences(header, running);
    let record = recorded(&header.different_build, &found).map_err(|problem| {
        refused(Reason::Read, &problem, "the file is damaged; write it again")
    })?;
    if !found.is_empty() && different_build == DifferentBuild::Refused {
        return Err(refused(Reason::Build, &refusal(&found), FIX_BUILD));
    }
    assert!(found.len() <= COMPARED.len(), "each compared field differs at most once");
    assert!(
        different_build == DifferentBuild::Allowed || found.is_empty(),
        "a different build is refused unless allowed"
    );
    let checkpoint = Checkpoint {
        steps: StepCount::new(steps),
        different_build: record.into_boxed_str(),
        output,
    };
    Ok(checkpoint)
}

/// The fields of [`COMPARED`] in which `checkpoint` differs from `running`, in that order.
#[must_use]
pub fn differences(checkpoint: &Header, running: Running<'_>) -> Box<[Difference]> {
    let compared: [(&str, String, String); 4] = [
        (
            "results_version",
            checkpoint.results_version.to_string(),
            running.results_version.to_string(),
        ),
        ("rustc", checkpoint.build.rustc.to_string(), running.build.rustc.to_string()),
        (
            "cargo_lock",
            checkpoint.build.cargo_lock.to_string(),
            running.build.cargo_lock.to_string(),
        ),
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
            format!("{field} is \"{checkpoint}\" in the checkpoint and \"{running}\" here")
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
            "the checkpoint's different_build names `{unknown}`, not one of {}",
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

    use super::{COMPARED, Difference, Running, differences, recorded, refusal};
    use crate::build_fields::{BuildFields, TreeState};
    use crate::output::{FORMAT_VERSION, Header, RESULTS_VERSION};

    /// The combination that the tests' running build compiled.
    const COMBINATION: &str = "solver::problem::AdvectionDonorCellLlf";

    /// A header that the running build of the tests wrote.
    fn header() -> Header {
        Header {
            format_version: FORMAT_VERSION,
            results_version: RESULTS_VERSION,
            build: BuildFields::current(),
            combination: COMBINATION.into(),
            different_build: "".into(),
            time: 0.25,
            steps: 40,
            configuration: "[time]\nend = 0.5\n".into(),
            blocks: Box::new([]),
        }
    }

    // Goal: a checkpoint of the running build differs in nothing, and one that differs in each
    // field of COMPARED differs in exactly that field, with both values.
    #[test]
    fn each_compared_field_is_a_difference() {
        let build = BuildFields::current();
        let running =
            Running { results_version: RESULTS_VERSION, build: &build, combination: COMBINATION };
        assert!(differences(&header(), running).is_empty(), "the same build differs in nothing");
        for field in COMPARED {
            let mut checkpoint = header();
            match field {
                "results_version" => checkpoint.results_version += 1,
                "rustc" => checkpoint.build.rustc = "rustc 0.1.0 (made up)".into(),
                "cargo_lock" => checkpoint.build.cargo_lock = "fnv1a64:0000000000000000".into(),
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
        let mut checkpoint = header();
        checkpoint.build.commit = "0123456789abcdef0123456789abcdef01234567".into();
        checkpoint.build.tree =
            if build.tree == TreeState::Dirty { TreeState::Clean } else { TreeState::Dirty };
        checkpoint.build.target = "made-up-target-triple".into();
        checkpoint.build.cpu_flags = "made-up".into();
        assert_ne!(checkpoint.build, build, "the build fields differ");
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
}
