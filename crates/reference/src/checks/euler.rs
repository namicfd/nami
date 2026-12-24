//! The Euler equations' contract as the shared checks drive it, and their own check, admissible
//! states (ADR-0007, the invariants tier, positivity).
//!
//! [`SteppedEuler`] wraps an [`EulerScheme`], which the check steps one step at a time. It reads
//! each state from the conserved averages with arithmetic only: the pressure of the γ-law, and
//! the sound speed c = √(γp/ρ) through [`square_root`]. A state that is not admissible, ρ ≤ 0 or
//! p ≤ 0, fails [`Check::Admissible`] whichever check ran, right after finite first, so that no
//! check takes a root of a negative number or compares an unphysical state.
//!
//! The rows of a run are kept in the global frame, as the scheme reports them, and the states are
//! read in the face frame of the problem's axis ([`EulerVariable::in_frame`]).

use base::index::CellCount;

use super::contracts::{Contract, Reading, Total, Variable};
use super::steps::{Course, STEP_LIMIT, Stepwise, Stride, drive_through};
use super::symmetry::Comparison;
use super::{Case, Check, Failure, Shared, each_run, finished};
use crate::contract::{
    Axis, Boundary, Courant, EulerInitial, EulerProblem, EulerScheme, EulerVariable, Method,
    System, euler_row, pressure,
};
use crate::thresholds::{COURANT_NUMBER, EULER_SPEED_ROUNDING};

/// The least value that [`square_root`] takes, 2⁻¹⁰⁰ rounded up.
const ROOT_ARGUMENT_MIN: f64 = 1.0e-30;

/// The largest value that [`square_root`] takes, 2¹⁰⁰ rounded down.
const ROOT_ARGUMENT_MAX: f64 = 1.0e30;

/// The most iterations of [`square_root`]. From (1 + x)/2 the iterate halves until it is near the
/// root, about ½ |log₂ x| times, and then doubles its correct digits, 6 times at most: enough for x
/// from 2⁻¹⁰⁰ to 2¹⁰⁰.
const ROOT_ITERATIONS_MAX: u32 = 60;

/// Every average that a run of the case produces, at its start and after each step, has ρ > 0 and
/// p > 0.
///
/// The wrapper makes the comparison after every step of every check ([`SteppedEuler`]), so this
/// check runs each case to its end and passes on what it finds.
pub(super) fn admissible<S: EulerScheme>(
    cases: &[Case<EulerInitial>],
    shared: &mut Shared,
) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the admissibility check runs at least one case");
    each_run::<SteppedEuler<S>, _>(cases, shared, |case, problem, place| {
        let ended = finished::<SteppedEuler<S>>(place, &problem, case, Check::Admissible)?;
        let (axis, gamma) = (problem.axis(), problem.gamma());
        let inadmissible = inadmissible_cell(&ended.averages, axis, gamma);
        assert_eq!(inadmissible, None, "the wrapper judged the state the run ended at");
        Ok(())
    })
}

/// The square root of `value`, between [`ROOT_ARGUMENT_MIN`] and [`ROOT_ARGUMENT_MAX`], by Newton's
/// method, with arithmetic only (`crate::thresholds`).
///
/// The iterates y ← ½ (y + x/y) fall from (1 + x)/2 ≥ √x to the root, so the iteration has
/// converged when one no longer falls. Each iterate is at least √x but for its own rounding: the
/// quotient's, which counts half, and the sum's, 1.5u in all, and the one that no longer falls is
/// at most as much above it.
pub(crate) fn square_root(value: f64) -> f64 {
    assert!(value >= ROOT_ARGUMENT_MIN, "{value:e} is below the values a root is taken of");
    assert!(value <= ROOT_ARGUMENT_MAX, "{value:e} is above the values a root is taken of");
    root_within(value, ROOT_ITERATIONS_MAX)
}

/// [`square_root`] in at most `iterations_max` iterations, asserting that they converge.
pub(crate) fn root_within(value: f64, iterations_max: u32) -> f64 {
    assert!(value.is_finite(), "a root is taken of a finite value, not {value}");
    assert!(value > 0.0, "a root is taken of a positive value, not {value}");
    let mut root = f64::midpoint(1.0, value);
    let mut converged = false;
    for _ in 0..iterations_max {
        let next = f64::midpoint(root, value / root);
        if next >= root {
            converged = true;
            break;
        }
        root = next;
    }
    assert!(converged, "the root of {value} converges within {iterations_max} iterations");
    root
}

/// One cell's state in the face frame, admissible.
#[derive(Clone, Copy, Debug)]
struct Gas {
    /// The density ρ.
    density: f64,
    /// The velocity: the normal component u, then the transverse v and w.
    velocity: [f64; 3],
    /// The pressure p.
    pressure: f64,
    /// The total energy density E.
    energy: f64,
    /// The sound speed c = √(γp/ρ).
    sound: f64,
}

impl Gas {
    /// The state of the conserved averages `cell`, in the face frame, asserting it admissible.
    fn new(cell: [f64; 5], gamma: f64) -> Self {
        let [density, normal, second, third, energy] = cell;
        let pressure = pressure(gamma, cell);
        assert!(density > 0.0, "the density {density} was judged admissible");
        assert!(pressure > 0.0, "the pressure {pressure} was judged admissible");
        let velocity = [normal / density, second / density, third / density];
        let sound = square_root(gamma * pressure / density);
        Self { density, velocity, pressure, energy, sound }
    }

    /// The physical flux along the normal: (ρu, ρu² + p, ρuv, ρuw, u(E + p)).
    fn flux(&self) -> [f64; 5] {
        let [normal, second, third] = self.velocity;
        let mass = self.density * normal;
        let energy = normal * (self.energy + self.pressure);
        assert!(mass.is_finite(), "the mass flux of an admissible state is finite");
        assert!(energy.is_finite(), "the energy flux of an admissible state is finite");
        [mass, mass * normal + self.pressure, mass * second, mass * third, energy]
    }
}

/// The largest of each quantity over a set of states, which set the scales of the margins.
#[derive(Clone, Copy, Debug)]
struct Extent {
    /// The largest density R.
    density: f64,
    /// The largest signal speed S = |u| + c.
    speed: f64,
    /// The largest |v| and |w|, V₁ and V₂.
    transverse: [f64; 2],
    /// The largest pressure P.
    pressure: f64,
    /// The largest |u| + c E/e, with e = p/(γ − 1): the W of
    /// `crate::thresholds::EULER_SPEED_ROUNDING`.
    width: f64,
}

impl Extent {
    /// The extent of the states of `averages`, the five variables in the global frame, for the
    /// problem along `axis`.
    fn spanning(averages: &[f64], axis: Axis, gamma: f64) -> Self {
        let nothing =
            Self { density: 0.0, speed: 0.0, transverse: [0.0; 2], pressure: 0.0, width: 0.0 };
        let extent = cells_in_frame(averages, axis).iter().fold(nothing, |largest, cell| {
            let gas = Gas::new(*cell, gamma);
            let [normal, second, third] = gas.velocity.map(f64::abs);
            let motion = normal * normal + second * second + third * third;
            let heat = gas.pressure / (gamma - 1.0);
            // E/e as 1 + K/e, at least 1 also in rounded arithmetic, which a quotient of the two
            // energies is not for a gas at rest.
            let ratio = 1.0 + 0.5 * gas.density * motion / heat;
            largest.joined(&Self {
                density: gas.density,
                speed: normal + gas.sound,
                transverse: [second, third],
                pressure: gas.pressure,
                width: normal + gas.sound * ratio,
            })
        });
        assert!(extent.speed > 0.0, "an admissible state has a sound speed");
        assert!(extent.width >= extent.speed, "E/e is at least 1");
        extent
    }

    /// The larger of each quantity of the two extents.
    fn joined(&self, other: &Self) -> Self {
        let larger = |own: f64, new: f64| if new > own { new } else { own };
        let ([own_second, own_third], [new_second, new_third]) =
            (self.transverse, other.transverse);
        let joined = Self {
            density: larger(self.density, other.density),
            speed: larger(self.speed, other.speed),
            transverse: [larger(own_second, new_second), larger(own_third, new_third)],
            pressure: larger(self.pressure, other.pressure),
            width: larger(self.width, other.width),
        };
        assert!(joined.density >= self.density, "a maximum never falls");
        assert!(joined.speed >= self.speed, "a maximum never falls");
        joined
    }

    /// The scale of each total per cell, in the face frame
    /// (`crate::thresholds::CONSERVATION_CONSTANT_EULER`).
    fn scales(&self, gamma: f64) -> [f64; 5] {
        let Self { density, speed, transverse: [second, third], pressure, .. } = *self;
        assert!(gamma > 1.0, "the γ-law has γ above 1");
        let motion = speed * speed + second * second + third * third;
        let energy = pressure / (gamma - 1.0) + density * motion;
        assert!(energy > 0.0, "an admissible run has a positive energy scale");
        [density, density * speed, density * second, density * third, energy]
    }
}

/// The five averages of each cell of `averages`, the variables in the global frame one after
/// another, put in the face frame of `axis`.
fn cells_in_frame(averages: &[f64], axis: Axis) -> Box<[[f64; 5]]> {
    let rows = EulerVariable::in_frame(axis).map(|variable| euler_row(averages, variable));
    let [density, normal, second, third, energy] = rows;
    let cells_each = rows.iter().all(|row| row.len() == density.len());
    assert!(cells_each, "every variable has the same cells");
    let momenta = normal.iter().zip(second).zip(third);
    let cells: Box<[[f64; 5]]> = density
        .iter()
        .zip(momenta)
        .zip(energy)
        .map(|((mass, ((along, across), upward)), total)| [*mass, *along, *across, *upward, *total])
        .collect();
    assert_eq!(cells.len(), density.len(), "every cell has its five averages");
    cells
}

/// `values`, one per variable in the face frame of `axis`, put in the global order of
/// [`EulerVariable::ALL`].
fn global(values: [f64; 5], axis: Axis) -> [f64; 5] {
    let frame = EulerVariable::in_frame(axis);
    assert_eq!(frame.first(), Some(&EulerVariable::Density), "the density comes first");
    assert_eq!(frame.last(), Some(&EulerVariable::Energy), "and the energy last");
    EulerVariable::ALL.map(|variable| {
        let found = frame.iter().zip(values).find(|(named, _)| **named == variable);
        let Some((_, value)) = found else { unreachable!("a face frame holds every variable") };
        value
    })
}

/// The first cell of `averages` that is not admissible, as a phrase for an `ERROR` line. The
/// comparisons are written so that a NaN is not admissible.
///
/// The cells are read in the face frame of the problem's `axis`, as [`Extent::spanning`] reads
/// them, so that the two judge the same pressure, bit for bit: it depends in its last digits on
/// the order in which the momenta are summed.
fn inadmissible_cell(averages: &[f64], axis: Axis, gamma: f64) -> Option<String> {
    assert!(gamma > 1.0, "the γ-law has γ above 1");
    let cells = cells_in_frame(averages, axis);
    assert!(!cells.is_empty(), "a run has at least one cell");
    cells.iter().enumerate().find_map(|(position, cell)| {
        let [density, ..] = *cell;
        if density > 0.0 {
            let pressure = pressure(gamma, *cell);
            let kept = pressure > 0.0;
            (!kept).then(|| format!("the pressure of cell {position} is {pressure:e}"))
        } else {
            Some(format!("the density of cell {position} is {density:e}"))
        }
    })
}

/// The number of cells at each end of the axis, the lesser of the two, that hold the same
/// averages as the end cell, bit for bit, in every variable: the far states.
fn far_cells(averages: &[f64]) -> u32 {
    let cells = cells_in_frame(averages, Axis::AlongX);
    let bits = |cell: &[f64; 5]| cell.map(f64::to_bits);
    let (Some(first), Some(last)) = (cells.first(), cells.last()) else {
        unreachable!("a run has at least one cell")
    };
    let low = cells.iter().take_while(|cell| bits(cell) == bits(first)).count();
    let high = cells.iter().rev().take_while(|cell| bits(cell) == bits(last)).count();
    let far = CellCount::from_usize(if low < high { low } else { high }).value();
    assert!(far >= 1, "the end cell holds its own averages");
    far
}

/// The cells that data can cross in one step of `method`: per stage one for donor cell, whose face
/// flux reads the cell on each side, and two for PLM, whose slopes read one cell more.
fn reach_per_step(method: Method) -> u32 {
    let reach = match method {
        Method::DonorCellForwardEuler => 1,
        Method::Plm { .. } => 2,
    };
    let crossed = reach * u32::from(method.stages());
    assert!(crossed >= 1, "a step reads the neighbouring cells");
    assert!(crossed <= 6, "two cells in each of at most three stages");
    crossed
}

/// The averages of `scheme`, the five variables in the order of [`EulerVariable::ALL`].
fn averages_of<S: EulerScheme>(scheme: &S, cells: CellCount) -> Box<[f64]> {
    let averages: Box<[f64]> = EulerVariable::ALL
        .iter()
        .flat_map(|variable| {
            let row = scheme.cell_averages(*variable);
            assert_eq!(CellCount::from_usize(row.len()), cells, "a run keeps its cells");
            row.iter().copied()
        })
        .collect();
    assert!(!averages.is_empty(), "a run has at least one cell");
    averages
}

/// A scheme for the Euler equations in a run, which the check steps one step at a time.
#[derive(Debug)]
pub(crate) struct SteppedEuler<S> {
    /// The scheme.
    scheme: S,
    /// The axis the problem lies along.
    axis: Axis,
    /// The Courant number ν.
    courant: f64,
    /// The ratio of specific heats γ.
    gamma: f64,
    /// The boundary at both ends.
    boundary: Boundary,
    /// The cells N, a power of two (`super::Case`).
    cells: CellCount,
    /// The current averages, the five variables one after another in the global frame.
    averages: Box<[f64]>,
    /// The extent of the current averages.
    current: Extent,
    /// The extent of all the states the run has passed through, the initial one included.
    largest: Extent,
    /// The cells at each end that hold the far state at the start ([`far_cells`]).
    far: u32,
    /// The rate at which the far states' fluxes fill the domain on an outflow run, the flux of the
    /// low one less that of the high one, in the global frame; 0 on a periodic run.
    filling: [f64; 5],
    /// The steps the check has driven: the calls of [`EulerScheme::step_toward`].
    driven: u32,
}

impl<S: EulerScheme> Stepwise for SteppedEuler<S> {
    const SPEED: &'static str = "max(|ū| + c)";

    fn step(&mut self, time: f64, check: Check, context: &str) -> Result<Stride, Failure> {
        assert!(self.driven < STEP_LIMIT, "a run takes at most STEP_LIMIT steps");
        let start = self.scheme.time();
        assert!(start < time, "a step is driven only toward a later time, {start} < {time}");
        let Extent { speed, width, .. } = self.current;
        let full = self.courant / (f64::from(self.cells.value()) * speed);
        let speed_slack = EULER_SPEED_ROUNDING * width;
        let full_slack = full * (speed_slack / speed);
        self.scheme.step_toward(time);
        self.driven += 1;
        let (end, bound, driven) = (self.scheme.time(), self.scheme.wave_speed_max(), self.driven);
        let averages = averages_of(&self.scheme, self.cells);
        let fail = |found: Check, phrase: &str| {
            let message = format!("{context}, in {check} after step {driven}: {phrase}");
            Err(Failure { check: found, message })
        };
        if let Some(phrase) = Self::non_finite(&Reading { averages: &averages, end, bound }) {
            return fail(Check::Finite, &phrase);
        }
        if let Some(phrase) = inadmissible_cell(&averages, self.axis, self.gamma) {
            return fail(Check::Admissible, &phrase);
        }
        self.averages = averages;
        self.current = Extent::spanning(&self.averages, self.axis, self.gamma);
        self.largest = self.largest.joined(&self.current);
        let steps = self.scheme.steps();
        Ok(Stride { speed, speed_slack, full, full_slack, start, end, bound, steps, driven })
    }

    fn time(&self) -> f64 {
        let time = self.scheme.time();
        assert!(time.is_finite(), "a run's time is finite, as each step checks");
        time
    }
}

impl<S: EulerScheme> Contract for SteppedEuler<S> {
    type Initial = EulerInitial;
    type Problem<'initial> = EulerProblem<'initial>;

    const SYSTEM: System = System::Euler;
    const VARIABLES: &'static [Variable] = &[
        Variable { name: "ρ", mirror: Comparison::Reflected },
        Variable { name: "ρu along x", mirror: Comparison::ReflectedNegated },
        Variable { name: "ρu along y", mirror: Comparison::Reflected },
        Variable { name: "ρu along z", mirror: Comparison::Reflected },
        Variable { name: "E", mirror: Comparison::Reflected },
    ];

    fn problems(initial: &EulerInitial) -> Box<[EulerProblem<'_>]> {
        let problem = EulerProblem::new(Axis::AlongX, Courant(COURANT_NUMBER), initial);
        assert_eq!(problem.cells(), initial.cells(), "the run keeps the cells");
        Box::new([problem])
    }

    fn mirror_initial(initial: &EulerInitial) -> EulerInitial {
        initial.mirrored()
    }

    fn mirror<'mirrored>(
        problem: &EulerProblem<'_>,
        mirrored: &'mirrored EulerInitial,
    ) -> EulerProblem<'mirrored> {
        assert_eq!(mirrored.cells(), problem.cells(), "the mirror keeps the cells");
        assert_eq!(problem.axis(), Axis::AlongX, "the mirror negates the x momentum");
        EulerProblem::new(problem.axis(), Courant(problem.courant()), mirrored)
    }

    fn turn_initial(initial: &EulerInitial, axis: Axis) -> EulerInitial {
        initial.turned(axis)
    }

    fn along<'turned>(
        problem: &EulerProblem<'_>,
        turned: &'turned EulerInitial,
        axis: Axis,
    ) -> EulerProblem<'turned> {
        assert_eq!(turned.cells(), problem.cells(), "the turn keeps the cells");
        assert_eq!(problem.axis(), Axis::AlongX, "a problem is turned from x");
        EulerProblem::new(axis, Courant(problem.courant()), turned)
    }

    fn turned_back(averages: &[f64], axis: Axis) -> Box<[f64]> {
        let frame = EulerVariable::in_frame(axis);
        let back: Box<[f64]> =
            frame.iter().flat_map(|variable| euler_row(averages, *variable)).copied().collect();
        assert_eq!(back.len(), averages.len(), "the turn keeps the averages");
        assert!(!back.is_empty(), "a run has at least one cell");
        back
    }

    fn translated<'moved>(
        problem: &EulerProblem<'_>,
        moved: &'moved EulerInitial,
    ) -> EulerProblem<'moved> {
        assert_eq!(moved.cells(), problem.cells(), "the translation keeps the cells");
        assert_eq!(problem.boundary(), Boundary::Periodic, "only a periodic problem moves");
        EulerProblem::new(problem.axis(), Courant(problem.courant()), moved)
    }

    fn rotated(initial: &EulerInitial, rotation: u32) -> EulerInitial {
        initial.rotated(rotation)
    }

    fn boundary(problem: &EulerProblem<'_>) -> Boundary {
        problem.boundary()
    }

    fn initial<'initial>(problem: &Self::Problem<'initial>) -> &'initial EulerInitial {
        problem.initial()
    }

    fn axis(problem: &EulerProblem<'_>) -> Axis {
        problem.axis()
    }

    fn describe(problem: &EulerProblem<'_>, label: &str) -> String {
        assert!(!label.is_empty(), "a case has a name");
        let cells = problem.cells().value();
        assert!(cells >= super::CELLS_COARSEST, "a check runs at N ≥ 32");
        format!("{label}, N = {cells}, along {}", problem.axis())
    }

    fn start(problem: &EulerProblem<'_>) -> Self {
        let scheme = S::new(problem);
        assert_eq!(scheme.steps(), 0, "a new scheme has taken no step");
        assert_eq!(scheme.time().to_bits(), 0.0_f64.to_bits(), "a new scheme is at time 0");
        let (axis, gamma, cells) = (problem.axis(), problem.gamma(), problem.cells());
        let averages: Box<[f64]> = EulerVariable::ALL
            .iter()
            .flat_map(|variable| problem.initial().averages(*variable))
            .copied()
            .collect();
        let filling = match problem.boundary() {
            Boundary::Periodic => [0.0; 5],
            Boundary::Outflow => filling(&averages, axis, gamma),
        };
        let current = Extent::spanning(&averages, axis, gamma);
        Self {
            scheme,
            axis,
            courant: problem.courant(),
            gamma,
            boundary: problem.boundary(),
            cells,
            far: far_cells(&averages),
            averages,
            current,
            largest: current,
            filling,
            driven: 0,
        }
    }

    fn advance_to(
        &mut self,
        time: f64,
        check: Check,
        context: &str,
    ) -> Result<Box<[Stride]>, Failure> {
        drive_through(self, Course { time, steps_most: STEP_LIMIT, check, context })
    }

    /// On an outflow run, stops before the first step in which a signal of the scheme could have
    /// crossed the far cells to a face: through step n nothing has, for n times the cells crossed
    /// per step ([`reach_per_step`]) up to the far cells. Till then each face's flux is that of its
    /// far state.
    fn advance_accounted(
        &mut self,
        time: f64,
        check: Check,
        context: &str,
    ) -> Result<Box<[Stride]>, Failure> {
        let Check::Conservation { method } = check else {
            unreachable!("only conservation accounts for the totals, not {check}")
        };
        match self.boundary {
            Boundary::Periodic => self.advance_to(time, check, context),
            Boundary::Outflow => {
                let steps_most = self.far.div_euclid(reach_per_step(method));
                assert!(steps_most >= 1, "{context}: the far states last at least one step");
                drive_through(self, Course { time, steps_most, check, context })
            }
        }
    }

    fn averages(&self) -> &[f64] {
        &self.averages
    }

    fn cells_along(&self, axis: Axis) -> CellCount {
        self.scheme.cells_along(axis)
    }

    fn steps(&self) -> u32 {
        self.driven
    }

    fn wave_speed(&self) -> f64 {
        self.scheme.wave_speed_max()
    }

    fn totals(&self) -> Box<[Total]> {
        let cells = f64::from(self.cells.value());
        let time = self.time();
        let scales = global(self.largest.scales(self.gamma), self.axis);
        assert!(scales.iter().all(|scale| *scale >= 0.0), "a scale is not negative");
        let [mass, .., energy] = scales;
        assert!(mass > 0.0, "a gas has mass");
        assert!(energy > 0.0, "a gas has energy");
        let totals = scales.iter().zip(self.filling);
        totals
            .map(|(scale, rate)| Total { scale: cells * scale, inflow: cells * (time * rate) })
            .collect()
    }
}

/// The flux of the state of the first cell less that of the last, in the global frame.
fn filling(averages: &[f64], axis: Axis, gamma: f64) -> [f64; 5] {
    let cells = cells_in_frame(averages, axis);
    let (Some(first), Some(last)) = (cells.first(), cells.last()) else {
        unreachable!("a run has at least one cell")
    };
    let mut rates = Gas::new(*first, gamma).flux();
    for (rate, leaving) in rates.iter_mut().zip(Gas::new(*last, gamma).flux()) {
        *rate -= leaving;
    }
    assert!(rates.iter().all(|rate| rate.is_finite()), "the fluxes of the far states are finite");
    global(rates, axis)
}

#[cfg(test)]
mod tests {
    use super::{Extent, far_cells, root_within, square_root};
    use crate::contract::{Axis, EulerVariable};

    /// The bits of the fraction of an `f64`.
    const FRACTION_BITS: u64 = (1 << 52) - 1;

    // Goal: the root that the sound speed takes is within two ulps, so that no error far above
    // the 1.5u that the threshold of the speed's rounding counts goes unseen; the 1.5u itself is
    // derived in the root's doc, not tested. Method: for x in [1, 4) with a 53-bit integer m, x = m
    // 2⁻⁵² or m 2⁻⁵¹, and its root y = n 2⁻⁵² in [1, 2), compare squares exactly in `u128`:
    // (n − 2)² < x 2¹⁰⁴ < (n + 2)². Perfect squares must be exact.
    #[test]
    fn the_square_root_is_within_two_ulps() {
        for step in 0_u32..300 {
            let value = 1.0 + f64::from(step) / 100.0;
            let whole = u128::from((value.to_bits() & FRACTION_BITS) | (1 << 52));
            let scaled = if value < 2.0 { whole << 52 } else { whole << 53 };
            let root = square_root(value);
            assert!((1.0..2.0).contains(&root), "the root {root} of {value} lies in [1, 2)");
            let units = u128::from((root.to_bits() & FRACTION_BITS) | (1 << 52));
            assert!((units - 2).pow(2) < scaled, "√{value} = {root} is not too large");
            assert!(scaled < (units + 2).pow(2), "√{value} = {root} is not too small");
        }
        for exact in [0.03125_f64, 0.375, 1.0, 1.5, 37.0, 1024.0] {
            let root = square_root(exact * exact);
            assert_eq!(root.to_bits(), exact.to_bits(), "√({exact}²) is exact");
        }
    }

    // Goal: a root that runs out of iterations is refused, not returned (AGENTS.md,
    // non-negotiable 1). Method: three iterations for √1000, which starts at 500.5.
    #[test]
    #[should_panic(expected = "converges within 3 iterations")]
    fn a_root_that_does_not_converge_is_refused() {
        let root = root_within(1000.0, 3);
        assert!(root > 0.0, "unreachable: the iteration must be refused");
    }

    // Goal: the extent of a state is what the margins say, in the face frame of the problem's
    // axis. Method: one cell with ρ = 2, v = (4, 1, −1), p = 3 and γ = 3/2, whose quantities are
    // exact: c² = γp/ρ = 9/4; p/(γ − 1) = 6 and E = 6 + 18 = 24, so E/e = 4. Along x the normal
    // speed is 4; along y it is 1 and the transverse ones are, in cyclic order, those of z and x.
    #[test]
    fn an_extent_is_read_in_the_face_frame() {
        let averages = [2.0, 8.0, 2.0, -2.0, 24.0];
        assert_eq!(averages.len(), EulerVariable::ALL.len(), "one cell of each variable");
        let along_x = [2.0, 5.5, 1.0, 1.0, 3.0, 10.0];
        let along_y = [2.0, 2.5, 1.0, 4.0, 3.0, 7.0];
        for (axis, expected) in [(Axis::AlongX, along_x), (Axis::AlongY, along_y)] {
            let Extent { density, speed, transverse: [second, third], pressure, width } =
                Extent::spanning(&averages, axis, 1.5);
            let found = [density, speed, second, third, pressure, width];
            assert_eq!(found.map(f64::to_bits), expected.map(f64::to_bits), "along {axis}");
        }
    }

    // Goal: a gas at rest has an extent, whatever its energy: |u| + c E/e is |u| + c there, and no
    // rounding puts it below. Method: cells at rest with ρ = 1 and E = k 13/16, whose pressures
    // round; for some of them E over the rounded p/(γ − 1) is less than 1.
    #[test]
    fn a_gas_at_rest_has_an_extent() {
        for step in 1_u32..=40 {
            let averages = [1.0, 0.0, 0.0, 0.0, 0.8125 * f64::from(step)];
            let extent = Extent::spanning(&averages, Axis::AlongX, 1.4);
            assert_eq!(extent.width.to_bits(), extent.speed.to_bits(), "both are c at rest");
        }
    }

    // Goal: a value too large for the root's iterations is refused by a message that names it.
    // Method: the root of 10⁴⁰; the assertion fires.
    #[test]
    #[should_panic(expected = "1e40 is above the values a root is taken of")]
    fn a_root_of_a_value_out_of_range_is_refused() {
        let root = square_root(1.0e40);
        assert!(root > 0.0, "unreachable: the value must be refused");
    }

    // Goal: the far states end where the data first differs from the end cell in any variable,
    // which bounds the steps that conservation accounts for on an outflow run. Method: eight
    // cells whose density is uniform and whose energy steps between cells 4 and 5, so that the low
    // side has five far cells and the high one three.
    #[test]
    fn the_far_cells_end_at_the_first_difference() {
        let mut averages = vec![0.0; 40];
        averages[..8].fill(1.0);
        averages[32..37].fill(2.5);
        averages[37..].fill(0.25);
        assert_eq!(far_cells(&averages), 3, "the lesser side has three far cells");
    }
}
