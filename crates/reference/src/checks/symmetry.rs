//! The symmetry and determinism checks, all bitwise (ADR-0007, the symmetry and determinism tier;
//! ADR-0042, point 4), and translation invariance, the periodic boundary's bitwise check.
//!
//! The comparisons are of bits, never of values within a tolerance: a scheme whose answer
//! depends on the run, the direction, the axis or where the data lies on the periodic grid by even
//! one rounding fails.

use base::index::CellCount;

use super::contracts::{Contract, OneAxis, named, rows};
use super::{Case, Check, Failure, Run, Shared, each_run, finished, run};
use crate::contract::{Axis, Boundary, InitialAverages};

/// Two runs of the same problem, on two new schemes, give the same averages, steps and wave-speed
/// bound, bitwise.
///
/// Both are this check's own, made one after the other: against a shared run, made before other
/// runs, a scheme whose result alternates from one instance to the next could agree with itself.
pub(crate) fn determinism<C: Contract>(
    cases: &[Case<C::Initial>],
    shared: &mut Shared,
) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the determinism check runs at least one case");
    each_run::<C, _>(cases, shared, |case, problem, _| {
        let first = run::<C>(&problem, case.end_time(), Check::Determinism, case.label())?;
        let second = run::<C>(&problem, case.end_time(), Check::Determinism, case.label())?;
        assert_eq!(first.averages.len(), second.averages.len(), "both runs keep the cells");
        let context = C::describe(&problem, case.label());
        compare::<C>(&first, &second.averages, Relation::Same).map_err(|difference| Failure {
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

/// The problem reflected about the middle of the domain along each axis that it varies along
/// ([`Contract::active_axes`]) gives the reflected averages, bitwise, as the contract mirrors it.
/// In 1D the axis is x: for advection the initial data reversed and the speed negated, with the
/// averages compared reflected; for Burgers the initial data reversed and negated, since −u(1 − x,
/// t) solves Burgers' equation when u(x, t) does, with the averages compared reflected and
/// negated; for Euler the initial data reversed and only the normal momentum negated, since
/// (ρ, −u, v, w, p)(1 − x, t) solves the Euler equations when (ρ, u, v, w, p)(x, t) does, with
/// the averages compared alike; for shallow water as for Euler, the bed reversed with the depth,
/// since (h, −u, v, b)(1 − x, t) solves its equations when (h, u, v, b)(x, t) does. The same holds
/// along each axis of a box, with the momentum along that axis negated.
pub(crate) fn mirror_symmetry<C: Contract>(
    cases: &[Case<C::Initial>],
    shared: &mut Shared,
) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the mirror check runs at least one case");
    each_run::<C, _>(cases, shared, |case, problem, place| {
        let check = Check::MirrorSymmetry;
        let forward = finished::<C>(place, &problem, case, check)?;
        let axes = C::active_axes(&problem);
        assert!(!axes.is_empty(), "a problem varies along at least one axis");
        for axis in axes {
            let initial_mirrored = C::mirror_initial(C::initial(&problem), axis);
            assert_eq!(initial_mirrored.cells(), C::initial(&problem).cells(), "cells are kept");
            let mirror = C::mirror(&problem, &initial_mirrored);
            let mirrored = run::<C>(&mirror, case.end_time(), check, case.label())?;
            let context = C::describe(&problem, case.label());
            let back = C::reflected(&problem, &mirrored.averages, axis);
            compare::<C>(forward, &back, Relation::Mirror(axis)).map_err(|difference| Failure {
                check,
                message: format!("{context}: the run mirrored along {axis} differs, {difference}"),
            })?;
            same_steps(forward, &mirrored, check, &context)?;
        }
        Ok(())
    })
}

/// The problem along y and along z gives the averages and steps of the problem along x, bitwise.
/// Euler's velocity and momentum turn with the axes, by the cyclic permutation that takes x to
/// the axis (ADR-0042, point 4), and the averages are turned back before the comparison. Shallow
/// water is turned to y alone ([`OneAxis::TURNS`]), since z is its vertical.
///
/// Each of the runs must also lie along its problem's axis, N cells along it and one along
/// each other axis, as the scheme reports them: else a scheme that ignored the axis and always
/// ran along x would pass, its runs being one run.
pub(super) fn rotation<C: OneAxis>(
    cases: &[Case<C::Initial>],
    shared: &mut Shared,
) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the rotation check runs at least one case");
    each_run::<C, _>(cases, shared, |case, problem, place| {
        let along_x = finished::<C>(place, &problem, case, Check::Rotation)?;
        lies_along::<C>(along_x, &problem, &C::describe(&problem, case.label()))?;
        assert!(C::TURNS.contains(&Axis::AlongY), "every system runs along y too");
        for axis in C::TURNS.iter().copied() {
            let turned = C::turn_initial(C::initial(&problem), axis);
            let rotated = C::along(&problem, &turned, axis);
            assert_eq!(C::axis(&rotated), axis, "the run lies along the axis asked for");
            let along = run::<C>(&rotated, case.end_time(), Check::Rotation, case.label())?;
            let context = C::describe(&rotated, case.label());
            lies_along::<C>(&along, &rotated, &context)?;
            let turned_back = C::turned_back(&along.averages, axis);
            compare::<C>(along_x, &turned_back, Relation::Same).map_err(|difference| Failure {
                check: Check::Rotation,
                message: format!("{context}: differs from the run along x, {difference}"),
            })?;
            same_steps(along_x, &along, Check::Rotation, &context)?;
        }
        Ok(())
    })
}

/// The problem from its initial data moved by N/2 cells gives the averages moved alike and the
/// same steps, bitwise, the periodic boundary's check for every system
/// (`super::boundary_checks`). It runs the periodic problems of the cases, of which there must be
/// one, and passes over the outflow ones, whose data cannot move round the grid.
///
/// A scheme that treats every cell alike on a periodic grid commutes with a cyclic shift of its
/// data, since every cell's update is the same arithmetic on the same values, and max |ū|, which
/// sets a Burgers step, or max(|ū| + c), which sets an Euler one, does not depend on the order of
/// the cells. A wrong wrap treats the face at x = 0 differently, so the run whose data crosses x =
/// 0 differs from the one whose data lies there moved by half a period, wherever that face's flux
/// depends on the state the wrap gets wrong. An upwind flux depends on the left state only where
/// the waves move right, and on the right one only where they move left, so the cases must make the
/// flux at x = 0 depend on each of its states in turn: advection runs both signs of a, and among
/// Burgers' cases the negated smooth profile is the one that makes it depend on the right state
/// (`crate::burgers::cases`).
pub(super) fn translation_invariance<C: OneAxis>(
    cases: &[Case<C::Initial>],
    shared: &mut Shared,
) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "translation invariance runs at least one case");
    let mut periodic_runs = 0_u32;
    each_run::<C, _>(cases, shared, |case, problem, place| {
        let check = Check::TranslationInvariance;
        if C::boundary(&problem) != Boundary::Periodic {
            return Ok(());
        }
        // #[gamma::skip(literal.int_increment, reason = "only whether it is 0 is read")]
        periodic_runs += 1;
        let initial = C::initial(&problem);
        let rotation = initial.cells().value().div_euclid(2);
        let initial_moved = C::rotated(initial, rotation);
        let moves = (initial_moved.values().iter().zip(initial.values()))
            .any(|(moved, average)| moved.to_bits() != average.to_bits());
        let label = case.label();
        assert!(moves, "half a period moves the data of {label}, so the second run is another");
        let translated = C::translated(&problem, &initial_moved);
        let forward = finished::<C>(place, &problem, case, check)?;
        let moved = run::<C>(&translated, case.end_time(), check, case.label())?;
        let context = C::describe(&problem, case.label());
        for ((variable, row), (_, row_moved)) in
            rows::<C>(&forward.averages).zip(rows::<C>(&moved.averages))
        {
            translation_verdict(row, row_moved, rotation).map_err(|phrase| {
                let message = format!("{context}: {}", named::<C>(variable, &phrase));
                Failure { check, message }
            })?;
        }
        same_steps(forward, &moved, check, &context)
    })?;
    assert!(periodic_runs > 0, "translation invariance needs a periodic case");
    Ok(())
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
    let expected = result.iter().skip(split).chain(
        // #[gamma::skip(expr.increment, reason = "zip reads no cell past the last")]
        result.iter().take(split),
    );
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
fn lies_along<C: OneAxis>(
    run: &Run,
    problem: &C::Problem<'_>,
    context: &str,
) -> Result<(), Failure> {
    assert!(!context.is_empty(), "a failure names its run");
    let (cells_along, axis_along) = (C::initial(problem).cells(), C::axis(problem));
    for (_, row) in rows::<C>(&run.averages) {
        assert_eq!(CellCount::from_usize(row.len()), cells_along, "the run keeps its cells");
    }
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

/// What a run is to the one it is compared with.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Relation {
    /// The same run: every variable compares as [`Comparison::Same`].
    Same,
    /// The mirror image along an axis, with its cells put back in the order of the run's own
    /// ([`Contract::reflected`]): every variable compares as its own [`Mirror`] says.
    Mirror(Axis),
}

/// What becomes of a variable in the mirror image of a run, beside the order of its cells.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Mirror {
    /// It keeps its value.
    Kept,
    /// It is negated in the mirror image along this axis, and kept in that along any other: a
    /// component of the momentum, or Burgers' ū, whose runs are mirrored along x alone.
    NegatedAlong(Axis),
}

impl Mirror {
    /// How the averages of the mirror image along `axis` compare with the run's.
    fn about(self, axis: Axis) -> Comparison {
        match self {
            Self::NegatedAlong(own) if own == axis => Comparison::Negated,
            Self::NegatedAlong(_) | Self::Kept => Comparison::Same,
        }
    }
}

/// How a run's averages of one variable match another's, cell by cell.
#[derive(Clone, Copy, Debug)]
enum Comparison {
    /// Each cell matches the other run's.
    Same,
    /// Each cell matches the negation of the other run's: that is the mirror image, and the
    /// variable Burgers' ū or a system's normal momentum, which it negates. The sign of a zero
    /// is not compared: x − x is +0 whatever the sign of x, so a correct scheme's zero and its
    /// mirror's are both +0, where negating one would give −0. Every other value is compared
    /// bit for bit.
    Negated,
}

/// Compares `run`'s averages with `other` bitwise, variable by variable and cell by cell as
/// `relation` maps them.
///
/// # Errors
///
/// The first cell that differs and both values, as a phrase for an `ERROR` line.
pub(crate) fn compare<C: Contract>(
    run: &Run,
    other: &[f64],
    relation: Relation,
) -> Result<(), String> {
    assert_eq!(run.averages.len(), other.len(), "the runs have the same cells");
    assert!(!other.is_empty(), "there are averages to compare");
    for ((variable, row), (_, other_row)) in rows::<C>(&run.averages).zip(rows::<C>(other)) {
        let comparison = match relation {
            Relation::Same => Comparison::Same,
            Relation::Mirror(axis) => variable.mirror.about(axis),
        };
        compare_row(row, other_row, comparison).map_err(|phrase| named::<C>(variable, &phrase))?;
    }
    Ok(())
}

/// Compares one variable's cells `row` with `other` bitwise, cell by cell as `comparison` maps
/// them.
///
/// # Errors
///
/// The first cell that differs and both values, as a phrase for an `ERROR` line.
fn compare_row(row: &[f64], other: &[f64], comparison: Comparison) -> Result<(), String> {
    assert_eq!(row.len(), other.len(), "the runs have the same cells");
    let (own, matched): (Box<[f64]>, Box<[f64]>) = match comparison {
        Comparison::Same => (row.into(), other.into()),
        Comparison::Negated => (
            row.iter().map(|average| 0.0 + average).collect(),
            other.iter().map(|average| 0.0 - average).collect(),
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

#[cfg(test)]
mod edge_tests;
