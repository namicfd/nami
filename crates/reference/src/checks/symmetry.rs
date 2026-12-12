//! The symmetry and determinism checks, all bitwise (ADR-0007, the symmetry and determinism tier;
//! ADR-0042, point 4).
//!
//! The comparisons are of bits, never of values within a tolerance: a scheme whose answer
//! depends on the run, the direction or the axis by even one rounding fails.

use base::index::CellCount;

use super::{Case, Check, Failure, Run, describe, each_run, run};
use crate::contract::{Axis, Courant, Problem, Scheme};

/// Two runs of the same problem, on two new schemes, give the same averages, steps and
/// wave-speed bound, bitwise.
pub(super) fn determinism<S: Scheme>(cases: &[Case]) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the determinism check runs at least one case");
    each_run(cases, |case, problem| {
        let first = run::<S>(&problem, case.end_time(), Check::Determinism, case.label())?;
        let second = run::<S>(&problem, case.end_time(), Check::Determinism, case.label())?;
        assert_eq!(first.averages.len(), second.averages.len(), "both runs keep the cells");
        let context = describe(&problem, case.label());
        compare(&first, &second.averages, Comparison::Same).map_err(|difference| Failure {
            check: Check::Determinism,
            message: format!("{context}: a second run differs, {difference}"),
        })?;
        same_steps(&first, &second, Check::Determinism, &context)?;
        if first.wave_speed.to_bits() == second.wave_speed.to_bits() {
            Ok(())
        } else {
            Err(Failure {
                check: Check::Determinism,
                message: format!(
                    "{context}: the wave-speed bounds of two runs differ, {:e} and {:e}",
                    first.wave_speed, second.wave_speed,
                ),
            })
        }
    })
}

/// The problem reflected about x = ½, with the initial data reversed and the speed negated,
/// gives the reflected averages, bitwise.
pub(super) fn mirror_symmetry<S: Scheme>(cases: &[Case]) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the mirror check runs at least one case");
    each_run(cases, |case, problem| {
        let forward = run::<S>(&problem, case.end_time(), Check::MirrorSymmetry, case.label())?;
        let initial_mirrored = problem.initial().mirrored();
        assert_eq!(initial_mirrored.cells(), problem.cells(), "the mirror keeps the cells");
        let mirror = Problem::new(
            problem.axis(),
            -problem.speed(),
            Courant(problem.courant()),
            &initial_mirrored,
        );
        let mirrored = run::<S>(&mirror, case.end_time(), Check::MirrorSymmetry, case.label())?;
        let context = describe(&problem, case.label());
        compare(&forward, &mirrored.averages, Comparison::Reflected).map_err(|difference| {
            Failure {
                check: Check::MirrorSymmetry,
                message: format!("{context}: the mirrored run differs, {difference}"),
            }
        })?;
        same_steps(&forward, &mirrored, Check::MirrorSymmetry, &context)
    })
}

/// The problem along y and along z gives the averages and steps of the problem along x, bitwise.
///
/// Each of the three runs must also lie along its problem's axis, N cells along it and one along
/// each other axis, as the scheme reports them: else a scheme that ignored the axis and always
/// ran along x would pass, its three runs being one run.
pub(super) fn rotation<S: Scheme>(cases: &[Case]) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the rotation check runs at least one case");
    each_run(cases, |case, problem| {
        let along_x = run::<S>(&problem, case.end_time(), Check::Rotation, case.label())?;
        lies_along(&along_x, &problem, &describe(&problem, case.label()))?;
        for axis in [Axis::AlongY, Axis::AlongZ] {
            let rotated =
                Problem::new(axis, problem.speed(), Courant(problem.courant()), problem.initial());
            let along = run::<S>(&rotated, case.end_time(), Check::Rotation, case.label())?;
            let context = describe(&rotated, case.label());
            lies_along(&along, &rotated, &context)?;
            compare(&along_x, &along.averages, Comparison::Same).map_err(|difference| Failure {
                check: Check::Rotation,
                message: format!("{context}: differs from the run along x, {difference}"),
            })?;
            same_steps(&along_x, &along, Check::Rotation, &context)?;
        }
        Ok(())
    })
}

/// The scheme of `run` reported the cells of `problem`: N along its axis, one along each other.
fn lies_along(run: &Run, problem: &Problem<'_>, context: &str) -> Result<(), Failure> {
    assert!(!context.is_empty(), "a failure names its run");
    let kept = CellCount::from_usize(run.averages.len());
    assert_eq!(kept, problem.cells(), "the run keeps its cells");
    let mismatch = Axis::ALL.into_iter().zip(run.cells).find(|(axis, cells)| {
        let expected = if *axis == problem.axis() { problem.cells() } else { CellCount::new(1) };
        *cells != expected
    });
    match mismatch {
        None => Ok(()),
        Some((axis, cells)) => Err(Failure {
            check: Check::Rotation,
            message: format!(
                "{context}: the scheme reports {} cells along {axis}, so it does not run along {}",
                cells.value(),
                problem.axis(),
            ),
        }),
    }
}

/// How a run's averages map onto another's.
#[derive(Clone, Copy, Debug)]
enum Comparison {
    /// Cell i matches cell i.
    Same,
    /// Cell i matches cell N − 1 − i: the other run is the mirror image.
    Reflected,
}

/// Compares `run`'s averages with `other` bitwise, cell by cell as `comparison` maps them.
///
/// # Errors
///
/// The first cell that differs and both values, as a phrase for an `ERROR` line.
fn compare(run: &Run, other: &[f64], comparison: Comparison) -> Result<(), String> {
    assert_eq!(run.averages.len(), other.len(), "the runs have the same cells");
    let matched: Box<[f64]> = match comparison {
        Comparison::Same => other.iter().copied().collect(),
        Comparison::Reflected => other.iter().rev().copied().collect(),
    };
    assert_eq!(matched.len(), run.averages.len(), "every cell is matched");
    let difference = run
        .averages
        .iter()
        .zip(matched.iter())
        .enumerate()
        .find(|(_, (average, other_average))| average.to_bits() != other_average.to_bits());
    match difference {
        None => Ok(()),
        Some((position, (average, other_average))) => Err(format!(
            "cell {position} is {average:e} against {other_average:e} ({comparison:?})"
        )),
    }
}

/// Both runs took the same number of steps.
fn same_steps(run: &Run, other: &Run, check: Check, context: &str) -> Result<(), Failure> {
    assert!(!context.is_empty(), "a failure names its run");
    assert!(
        matches!(check, Check::Determinism | Check::MirrorSymmetry | Check::Rotation),
        "only a bitwise check compares two runs' steps, not {check}",
    );
    if run.steps == other.steps {
        Ok(())
    } else {
        Err(Failure {
            check,
            message: format!("{context}: {} steps against {}", other.steps, run.steps),
        })
    }
}
