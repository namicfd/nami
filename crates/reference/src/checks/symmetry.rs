//! The symmetry and determinism checks, all bitwise (ADR-0007, the symmetry and determinism tier;
//! ADR-0042, point 4), and translation invariance, the periodic boundary's bitwise check.
//!
//! The comparisons are of bits, never of values within a tolerance: a scheme whose answer
//! depends on the run, the direction, the axis or where the data lies on the periodic grid by even
//! one rounding fails.

use base::index::CellCount;

use super::contracts::Contract;
use super::{Case, Check, Failure, Run, each_run, run};
use crate::contract::Axis;

/// Two runs of the same problem, on two new schemes, give the same averages, steps and
/// wave-speed bound, bitwise.
pub(super) fn determinism<C: Contract>(cases: &[Case]) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the determinism check runs at least one case");
    each_run::<C, _>(cases, |case, problem| {
        let first = run::<C>(&problem, case.end_time(), Check::Determinism, case.label())?;
        let second = run::<C>(&problem, case.end_time(), Check::Determinism, case.label())?;
        assert_eq!(first.averages.len(), second.averages.len(), "both runs keep the cells");
        let context = C::describe(&problem, case.label());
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

/// The problem reflected about x = ½ gives the reflected averages, bitwise, as the contract
/// mirrors it: for advection the initial data reversed and the speed negated, with the averages
/// compared reflected; for Burgers the initial data reversed and negated, since −u(1 − x, t)
/// solves Burgers' equation when u(x, t) does, with the averages compared reflected and
/// negated.
pub(super) fn mirror_symmetry<C: Contract>(cases: &[Case]) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the mirror check runs at least one case");
    each_run::<C, _>(cases, |case, problem| {
        let check = Check::MirrorSymmetry;
        let forward = run::<C>(&problem, case.end_time(), check, case.label())?;
        let initial_mirrored = C::mirror_initial(C::initial(&problem));
        let mirror = C::mirror(&problem, &initial_mirrored);
        let mirrored = run::<C>(&mirror, case.end_time(), check, case.label())?;
        let context = C::describe(&problem, case.label());
        compare(&forward, &mirrored.averages, C::MIRROR).map_err(|difference| Failure {
            check,
            message: format!("{context}: the mirrored run differs, {difference}"),
        })?;
        same_steps(&forward, &mirrored, check, &context)
    })
}

/// The problem along y and along z gives the averages and steps of the problem along x, bitwise.
///
/// Each of the three runs must also lie along its problem's axis, N cells along it and one along
/// each other axis, as the scheme reports them: else a scheme that ignored the axis and always
/// ran along x would pass, its three runs being one run.
pub(super) fn rotation<C: Contract>(cases: &[Case]) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the rotation check runs at least one case");
    each_run::<C, _>(cases, |case, problem| {
        let along_x = run::<C>(&problem, case.end_time(), Check::Rotation, case.label())?;
        lies_along::<C>(&along_x, &problem, &C::describe(&problem, case.label()))?;
        for axis in [Axis::AlongY, Axis::AlongZ] {
            let rotated = C::along(&problem, axis);
            let along = run::<C>(&rotated, case.end_time(), Check::Rotation, case.label())?;
            let context = C::describe(&rotated, case.label());
            lies_along::<C>(&along, &rotated, &context)?;
            compare(&along_x, &along.averages, Comparison::Same).map_err(|difference| Failure {
                check: Check::Rotation,
                message: format!("{context}: differs from the run along x, {difference}"),
            })?;
            same_steps(&along_x, &along, Check::Rotation, &context)?;
        }
        Ok(())
    })
}

/// The problem from its initial data moved by N/2 cells gives the averages moved alike and the
/// same steps, bitwise, the periodic boundary's check for both systems (`super::boundary_checks`).
///
/// A scheme that treats every cell alike on a periodic grid commutes with a cyclic shift of its
/// data, since every cell's update is the same arithmetic on the same values, and max |ū|, which
/// sets a Burgers step, does not depend on the order of the cells. A wrong wrap treats the face
/// at x = 0 differently, so the run whose data crosses x = 0 differs from the one whose data lies
/// there moved by half a period, wherever that face's flux depends on the state the wrap gets
/// wrong. An upwind flux depends on the left state only where the waves move right, and on the
/// right one only where they move left, so the cases must make the flux at x = 0 depend on each
/// of its states in turn: advection runs both signs of a, and among Burgers' cases the negated
/// smooth profile is the one that makes it depend on the right state (`crate::burgers::cases`).
pub(super) fn translation_invariance<C: Contract>(cases: &[Case]) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "translation invariance runs at least one case");
    each_run::<C, _>(cases, |case, problem| {
        let check = Check::TranslationInvariance;
        let rotation = C::initial(&problem).cells().value().div_euclid(2);
        let initial_moved = C::initial(&problem).rotated(rotation);
        let start = C::initial(&problem).averages().iter();
        let moves = initial_moved
            .averages()
            .iter()
            .zip(start)
            .any(|(moved, average)| moved.to_bits() != average.to_bits());
        let label = case.label();
        assert!(moves, "half a period moves the data of {label}, so the second run is another");
        let translated = C::translated(&problem, &initial_moved);
        let forward = run::<C>(&problem, case.end_time(), check, case.label())?;
        let moved = run::<C>(&translated, case.end_time(), check, case.label())?;
        let context = C::describe(&problem, case.label());
        translation_verdict(&forward.averages, &moved.averages, rotation)
            .map_err(|message| Failure { check, message: format!("{context}: {message}") })?;
        same_steps(&forward, &moved, check, &context)
    })
}

/// The verdict of translation invariance: `moved` is the result of the run whose initial
/// averages were rotated by `rotation` cells along +x, and must be `result` rotated alike,
/// bitwise.
pub(crate) fn translation_verdict(
    result: &[f64],
    moved: &[f64],
    rotation: u32,
) -> Result<(), String> {
    assert!(!result.is_empty(), "there must be averages to compare");
    let cells = CellCount::from_usize(result.len()).value();
    assert!(rotation < cells, "the rotation {rotation} must be below {cells} cells");
    if moved.len() != result.len() {
        return Err(format!("{} averages after the rotation, not {}", moved.len(), result.len()));
    }
    let split = result.len() - CellCount::new(rotation).to_usize();
    let expected = result.iter().skip(split).chain(result.iter().take(split));
    let differing = (0_u32..)
        .zip(moved.iter().zip(expected))
        .find(|(_, (moved_average, average))| moved_average.to_bits() != average.to_bits());
    if let Some((cell, (moved_average, average))) = differing {
        return Err(format!(
            "rotated by {rotation} cells, cell {cell} is {moved_average:e}, not {average:e}",
        ));
    }
    Ok(())
}

/// The scheme of `run` reported the cells of `problem`: N along its axis, one along each other.
fn lies_along<C: Contract>(
    run: &Run,
    problem: &C::Problem<'_>,
    context: &str,
) -> Result<(), Failure> {
    assert!(!context.is_empty(), "a failure names its run");
    let (cells_along, axis_along) = (C::initial(problem).cells(), C::axis(problem));
    let kept = CellCount::from_usize(run.averages.len());
    assert_eq!(kept, cells_along, "the run keeps its cells");
    let mismatch = Axis::ALL.into_iter().zip(run.cells).find(|(axis, cells)| {
        let expected = if *axis == axis_along { cells_along } else { CellCount::new(1) };
        *cells != expected
    });
    match mismatch {
        None => Ok(()),
        Some((axis, cells)) => Err(Failure {
            check: Check::Rotation,
            message: format!(
                "{context}: the scheme reports {} cells along {axis}, so it does not run along {}",
                cells.value(),
                axis_along,
            ),
        }),
    }
}

/// How a run's averages map onto another's.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Comparison {
    /// Cell i matches cell i.
    Same,
    /// Cell i matches cell N − 1 − i: the other run is the mirror image.
    Reflected,
    /// Cell i matches the negation of cell N − 1 − i: the other run is the mirror image of a
    /// Burgers run, −u(1 − x, t). The sign of a zero is not compared: x − x is +0 whatever the
    /// sign of x, so a correct scheme's zero and its mirror's are both +0, where negating one
    /// would give −0. Every other value is compared bit for bit.
    ReflectedNegated,
}

/// Compares `run`'s averages with `other` bitwise, cell by cell as `comparison` maps them.
///
/// # Errors
///
/// The first cell that differs and both values, as a phrase for an `ERROR` line.
fn compare(run: &Run, other: &[f64], comparison: Comparison) -> Result<(), String> {
    assert_eq!(run.averages.len(), other.len(), "the runs have the same cells");
    let (own, matched): (Box<[f64]>, Box<[f64]>) = match comparison {
        Comparison::Same => (run.averages.clone(), other.iter().copied().collect()),
        Comparison::Reflected => (run.averages.clone(), other.iter().rev().copied().collect()),
        Comparison::ReflectedNegated => (
            run.averages.iter().map(|average| 0.0 + average).collect(),
            other.iter().rev().map(|average| 0.0 - average).collect(),
        ),
    };
    assert_eq!(matched.len(), own.len(), "every cell is matched");
    let difference = own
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
        matches!(
            check,
            Check::Determinism
                | Check::MirrorSymmetry
                | Check::Rotation
                | Check::TranslationInvariance
        ),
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
