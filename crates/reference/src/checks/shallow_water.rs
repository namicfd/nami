//! The shallow water equations' contract as the shared checks drive it, and their own checks:
//! admissible states and a bed that stays where it is (ADR-0007, the invariants tier).
//!
//! [`SteppedShallowWater`] wraps a [`ShallowWaterScheme`], which the check steps one step at a
//! time. It reads each state from the conserved averages with arithmetic only: the velocity hu/h,
//! and the celerity c = √(gh) through [`square_root`]. A state that is not admissible, h ≤ 0, fails
//! [`Check::Admissible`] whichever check ran, right after finite first, so that no check takes a
//! root of a negative number or compares an unphysical state.
//!
//! The rows of a run are kept in the global frame, as the scheme reports them, and the states are
//! read in the face frame of the problem's axis ([`ShallowWaterVariable::in_frame`]). The lake at
//! rest, which the property `well_balanced` selects, is in `super::lake`. Rotation is the check
//! that every system shares, on two more cases, over a bed that is not flat ([`rotation`]).

use base::index::CellCount;

use super::contracts::{Contract, OneAxis, Reading, Total, Variable, far_cells_of, reach_per_step};
use super::euler::square_root;
use super::steps::{Course, STEP_LIMIT, Stepwise, Stride, drive_through};
use super::symmetry::Mirror;
use super::{Case, Check, Failure, Shared, each_run, finished, invariants, symmetry};
use crate::contract::{
    Axis, Boundary, Courant, InitialAverages, Method, ShallowWaterInitial, ShallowWaterProblem,
    ShallowWaterScheme, ShallowWaterVariable, System, largest_magnitude, shallow_water_row,
};
use crate::shallow_water::crossflow;
use crate::shallow_water::smooth::{SmoothRun, SmoothWave};
use crate::thresholds::{COURANT_NUMBER, SHALLOW_WATER_BED_ROUNDING, SHALLOW_WATER_SPEED_ROUNDING};

/// The resolutions at which [`rotation`] runs the flows over a bump, the coarser two that they are
/// published at. A case needs two, and a comparison of bits needs no finer grid.
const BUMP_RESOLUTIONS: [u32; 2] = [64, 128];

/// Every average that a run of the case produces, at its start and after each step, has h > 0.
///
/// The wrapper makes the comparison after every step of every check ([`SteppedShallowWater`]), so
/// this check runs each case to its end and passes on what it finds.
pub(super) fn admissible<S: ShallowWaterScheme>(
    cases: &[Case<ShallowWaterInitial>],
    shared: &mut Shared,
) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the admissibility check runs at least one case");
    each_run::<SteppedShallowWater<S>, _>(cases, shared, |case, problem, place| {
        let check = Check::Admissible;
        let ended = finished::<SteppedShallowWater<S>>(place, &problem, case, check)?;
        let inadmissible = inadmissible_cell(&ended.averages);
        assert_eq!(inadmissible, None, "the wrapper judged the state the run ended at");
        Ok(())
    })
}

/// The totals are conserved, as `invariants::conservation` holds those of every system, and the bed
/// keeps its height in every cell of every run.
///
/// The normal momentum is held only over a flat bed, since another exerts a force, and no total of
/// an outflow run over a bed that is not flat, whose state at the boundaries may not be constant
/// ([`Total::inflow`]).
pub(super) fn conservation<S: ShallowWaterScheme>(
    cases: &[Case<ShallowWaterInitial>],
    method: Method,
    shared: &mut Shared,
) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the conservation check runs at least one case");
    invariants::conservation::<SteppedShallowWater<S>>(cases, method, shared)?;
    bed_kept::<SteppedShallowWater<S>>(cases, method, shared)
}

/// The bed of the shallow water contract `C` keeps its height in every cell of every run.
///
/// It is a variable of the state with zero flux and no source. Each cell's height may move by at
/// most `crate::thresholds::SHALLOW_WATER_BED_ROUNDING` · max |b| per stage. That holds its total
/// too, and also fails a scheme that moves the bed from cell to cell.
pub(crate) fn bed_kept<C: Contract>(
    cases: &[Case<C::Initial>],
    method: Method,
    shared: &mut Shared,
) -> Result<(), Failure> {
    assert_eq!(C::SYSTEM, System::ShallowWater, "only shallow water has a bed");
    let check = Check::Conservation { method };
    each_run::<C, _>(cases, shared, |case, problem, place| {
        let ended = finished::<C>(place, &problem, case, check)?;
        let initial = C::initial(&problem).values();
        let start = shallow_water_row(initial, ShallowWaterVariable::Bed);
        let end = shallow_water_row(&ended.averages, ShallowWaterVariable::Bed);
        assert_eq!(start.len(), end.len(), "a run keeps its cells");
        let stages = f64::from(ended.steps) * f64::from(method.stages());
        assert!(stages >= 1.0, "a run to a later time takes a step");
        let allowed = SHALLOW_WATER_BED_ROUNDING * largest_magnitude(start) * stages;
        assert!(allowed >= 0.0, "the bed's margin {allowed} is not negative");
        let moved = start.iter().zip(end).enumerate().find(|(_, (before, after))| {
            let kept = (*after - *before).abs() <= allowed;
            !kept
        });
        let Some((position, (before, after))) = moved else { return Ok(()) };
        Err(Failure {
            check,
            message: format!(
                "{}: the bed of cell {position} moves from {before:e} to {after:e} in {} steps, \
                 by more than {allowed:e}",
                C::describe(&problem, case.label()),
                ended.steps,
            ),
        })
    })
}

/// The problem along y gives the averages and steps of the problem along x, bitwise, as
/// `symmetry::rotation` holds every system, on `cases` and on the steady flow over a bump, without
/// and with a transverse velocity (`crate::shallow_water::crossflow`).
///
/// The check sets up the flows itself, as the lake at rest does its lakes: the published cases
/// (`crate::shallow_water::cases`) have a flat bed, over which a source that is wrong along y alone
/// may be 0, and no other check of a scheme with one axis runs it along y. An error over the bed
/// that grows with the transverse velocity shows on the second flow alone.
pub(super) fn rotation<S: ShallowWaterScheme>(
    cases: &[Case<ShallowWaterInitial>],
    shared: &mut Shared,
) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the rotation check runs at least one case");
    symmetry::rotation::<SteppedShallowWater<S>>(cases, shared)?;
    let wave = SmoothWave::Steady;
    let initials = BUMP_RESOLUTIONS.map(|cells| SmoothRun::new(wave, cells).initial());
    assert!(!initials.iter().any(ShallowWaterInitial::is_flat), "the bump is not flat");
    let crossed = BUMP_RESOLUTIONS.map(|cells| crossflow::initial(CellCount::new(cells)));
    let over_a_bump = [
        Case::new(wave.label(), wave.end_time(), initials.into()),
        Case::new(crossflow::LABEL, wave.end_time(), crossed.into()),
    ];
    symmetry::rotation::<SteppedShallowWater<S>>(&over_a_bump, &mut Shared::new(&over_a_bump, 1))
}

/// One cell's state in the face frame, admissible.
#[derive(Clone, Copy, Debug)]
struct Water {
    /// The depth h.
    depth: f64,
    /// The velocity: the normal component u, then the transverse v.
    velocity: [f64; 2],
    /// The celerity c = √(gh).
    celerity: f64,
    /// The height b of the bed.
    bed: f64,
}

impl Water {
    /// The state of the averages `cell`, in the face frame, asserting it admissible.
    fn new(cell: [f64; 4], gravity: f64) -> Self {
        let [depth, normal, transverse, bed] = cell;
        assert!(depth > 0.0, "the depth {depth} was judged admissible");
        assert!(gravity > 0.0, "g = {gravity} is positive");
        let velocity = [normal / depth, transverse / depth];
        Self { depth, velocity, celerity: square_root(gravity * depth), bed }
    }

    /// The physical flux along the normal: (hu, hu² + ½gh², huv, 0).
    fn flux(&self, gravity: f64) -> [f64; 4] {
        let [normal, transverse] = self.velocity;
        let mass = self.depth * normal;
        let pressure = 0.5 * gravity * self.depth * self.depth;
        assert!(mass.is_finite(), "the mass flux of an admissible state is finite");
        assert!(pressure > 0.0, "water has a positive pressure");
        [mass, mass * normal + pressure, mass * transverse, 0.0]
    }
}

/// The largest of each quantity over a set of states, which set the scales of the margins.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Extent {
    /// The largest depth H.
    pub(crate) depth: f64,
    /// The largest signal speed S = |u| + c.
    pub(crate) speed: f64,
    /// The largest |v|, V.
    transverse: f64,
    /// The largest |b|, B.
    pub(crate) bed: f64,
}

impl Extent {
    /// The extent of the states of `averages`, the four variables in the global frame, for the
    /// problem along `axis`.
    pub(crate) fn spanning(averages: &[f64], axis: Axis, gravity: f64) -> Self {
        let nothing = Self { depth: 0.0, speed: 0.0, transverse: 0.0, bed: 0.0 };
        let extent = cells_in_frame(averages, axis).iter().fold(nothing, |largest, cell| {
            let water = Water::new(*cell, gravity);
            let [normal, transverse] = water.velocity.map(f64::abs);
            largest.joined(&Self {
                depth: water.depth,
                speed: normal + water.celerity,
                transverse,
                bed: water.bed.abs(),
            })
        });
        assert!(extent.depth > 0.0, "an admissible state has water");
        assert!(extent.speed > 0.0, "and so a celerity");
        extent
    }

    /// The larger of each quantity of the two extents.
    pub(crate) fn joined(&self, other: &Self) -> Self {
        // #[gamma::skip(relational.gt_to_ge, reason = "a tie is between equal values")]
        let larger = |own: f64, new: f64| if new > own { new } else { own };
        let joined = Self {
            depth: larger(self.depth, other.depth),
            speed: larger(self.speed, other.speed),
            transverse: larger(self.transverse, other.transverse),
            bed: larger(self.bed, other.bed),
        };
        assert!(joined.depth >= self.depth, "a maximum never falls");
        assert!(joined.speed >= self.speed, "a maximum never falls");
        joined
    }

    /// The scale of each total per cell, in the face frame
    /// (`crate::thresholds::CONSERVATION_CONSTANT_SHALLOW_WATER`).
    fn scales(&self) -> [f64; 4] {
        let Self { depth, speed, transverse, bed } = *self;
        assert!(depth > 0.0, "an admissible run has water");
        assert!(bed >= 0.0, "a magnitude is not negative");
        [depth, speed * (depth + bed), depth * transverse, bed]
    }
}

/// The four averages of each cell of `averages`, the variables in the global frame one after
/// another, put in the face frame of `axis`.
fn cells_in_frame(averages: &[f64], axis: Axis) -> Box<[[f64; 4]]> {
    let frame = ShallowWaterVariable::in_frame(axis);
    let [depth, normal, transverse, bed] =
        frame.map(|variable| shallow_water_row(averages, variable));
    let cells: Box<[[f64; 4]]> = depth
        .iter()
        .zip(normal)
        .zip(transverse.iter().zip(bed))
        .map(|((mass, along), (across, height))| [*mass, *along, *across, *height])
        .collect();
    assert_eq!(cells.len(), depth.len(), "every cell has its four averages");
    assert!(!cells.is_empty(), "a run has at least one cell");
    cells
}

/// `values`, one per variable in the face frame of `axis`, put in the global order of
/// [`ShallowWaterVariable::ALL`].
fn global<T: Copy>(values: [T; 4], axis: Axis) -> [T; 4] {
    let frame = ShallowWaterVariable::in_frame(axis);
    assert_eq!(frame.first(), Some(&ShallowWaterVariable::Depth), "the depth comes first");
    assert_eq!(frame.last(), Some(&ShallowWaterVariable::Bed), "and the bed last");
    ShallowWaterVariable::ALL.map(|variable| {
        let found = frame.iter().zip(values).find(|(named, _)| **named == variable);
        let Some((_, value)) = found else { unreachable!("a face frame holds every variable") };
        value
    })
}

/// The first cell of `averages` that is not admissible, as a phrase for an `ERROR` line. The
/// comparison is written so that a NaN is not admissible.
pub(crate) fn inadmissible_cell(averages: &[f64]) -> Option<String> {
    let depths = shallow_water_row(averages, ShallowWaterVariable::Depth);
    assert!(!depths.is_empty(), "a run has at least one cell");
    let found = depths.iter().enumerate().find(|(_, depth)| {
        let admissible = **depth > 0.0;
        !admissible
    });
    let phrase =
        found.map(|(position, depth)| format!("the depth of cell {position} is {depth:e}"));
    assert!(phrase.as_ref().is_none_or(|text| !text.is_empty()), "a phrase says what it saw");
    phrase
}

/// The averages of `scheme`, the four variables in the order of [`ShallowWaterVariable::ALL`].
fn averages_of<S: ShallowWaterScheme>(scheme: &S, cells: CellCount) -> Box<[f64]> {
    let averages: Box<[f64]> = ShallowWaterVariable::ALL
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

/// The rate at which each total grows by what flows in through the ends of the axis, in the global
/// frame, for as long as the far states last; none for a total that changes by an unknown amount
/// ([`Total::inflow`]).
fn filling(problem: &ShallowWaterProblem<'_>, averages: &[f64]) -> [Option<f64>; 4] {
    let (axis, gravity) = (problem.axis(), problem.gravity());
    let flat = problem.initial().is_flat();
    let rates = match (problem.boundary(), flat) {
        (Boundary::Periodic, true) => [Some(0.0); 4],
        // The bed's force moves the normal momentum.
        (Boundary::Periodic, false) => [Some(0.0), None, Some(0.0), Some(0.0)],
        (Boundary::Outflow, true) => {
            let cells = cells_in_frame(averages, axis);
            let (Some(first), Some(last)) = (cells.first(), cells.last()) else {
                unreachable!("a run has at least one cell")
            };
            let mut rates = Water::new(*first, gravity).flux(gravity);
            for (rate, leaving) in rates.iter_mut().zip(Water::new(*last, gravity).flux(gravity)) {
                *rate -= leaving;
            }
            rates.map(Some)
        }
        (Boundary::Outflow, false) => [None; 4],
    };
    let finite = rates.iter().flatten().all(|rate| rate.is_finite());
    assert!(finite, "the fluxes of the far states are finite");
    assert!(!flat || rates.iter().all(Option::is_some), "over a flat bed every total is known");
    global(rates, axis)
}

/// A scheme for the shallow water equations in a run, which the check steps one step at a time.
#[derive(Debug)]
pub(crate) struct SteppedShallowWater<S> {
    /// The scheme.
    scheme: S,
    /// The axis the problem lies along.
    axis: Axis,
    /// The Courant number ν.
    courant: f64,
    /// The gravitational acceleration g.
    gravity: f64,
    /// The boundary at both ends.
    boundary: Boundary,
    /// The cells N, a power of two (`super::Case`).
    cells: CellCount,
    /// The current averages, the four variables one after another in the global frame.
    averages: Box<[f64]>,
    /// The extent of the current averages.
    current: Extent,
    /// The extent of all the states the run has passed through, the initial one included.
    largest: Extent,
    /// The cells at each end that hold the far state at the start ([`far_cells_of`]).
    far: u32,
    /// The rate at which each total grows by the inflow, in the global frame ([`filling`]).
    filling: [Option<f64>; 4],
    /// The steps the check has driven: the calls of [`ShallowWaterScheme::step_toward`].
    driven: u32,
}

impl<S: ShallowWaterScheme> Stepwise for SteppedShallowWater<S> {
    const SPEED: &'static str = "max(|ū| + c)";

    fn step(&mut self, time: f64, check: Check, context: &str) -> Result<Stride, Failure> {
        assert!(self.driven < STEP_LIMIT, "a run takes at most STEP_LIMIT steps");
        let start = self.scheme.time();
        assert!(start < time, "a step is driven only toward a later time, {start} < {time}");
        let speed = self.current.speed;
        let full = self.courant / (f64::from(self.cells.value()) * speed);
        assert!(full > 0.0, "a full step moves time forward");
        assert!(full.is_finite(), "water has a celerity, so its step is finite");
        let speed_slack = SHALLOW_WATER_SPEED_ROUNDING * speed;
        let full_slack = SHALLOW_WATER_SPEED_ROUNDING * full;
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
        if let Some(phrase) = inadmissible_cell(&averages) {
            return fail(Check::Admissible, &phrase);
        }
        self.averages = averages;
        self.current = Extent::spanning(&self.averages, self.axis, self.gravity);
        self.largest = self.largest.joined(&self.current);
        let steps = self.scheme.steps();
        Ok(Stride { speed, speed_slack, full, full_slack, start, end, bound, steps, driven })
    }

    fn time(&self) -> f64 {
        let time = self.scheme.time();
        assert!(time.is_finite(), "a run's time is finite, as each step checks");
        assert!(time >= 0.0, "a run starts at time 0");
        time
    }
}

impl<S: ShallowWaterScheme> Contract for SteppedShallowWater<S> {
    type Initial = ShallowWaterInitial;
    type Problem<'initial> = ShallowWaterProblem<'initial>;

    const SYSTEM: System = System::ShallowWater;
    const VARIABLES: &'static [Variable] = &[
        Variable { name: "h", mirror: Mirror::Kept },
        Variable { name: "hu along x", mirror: Mirror::NegatedAlong(Axis::AlongX) },
        Variable { name: "hu along y", mirror: Mirror::Kept },
        Variable { name: "b", mirror: Mirror::Kept },
    ];

    fn problems(initial: &ShallowWaterInitial) -> Box<[ShallowWaterProblem<'_>]> {
        let problem = ShallowWaterProblem::new(Axis::AlongX, Courant(COURANT_NUMBER), initial);
        assert_eq!(problem.cells(), initial.cells(), "the run keeps the cells");
        assert_eq!(problem.axis(), Axis::AlongX, "the checks turn a problem from x");
        Box::new([problem])
    }

    fn mirror_initial(initial: &ShallowWaterInitial, axis: Axis) -> ShallowWaterInitial {
        assert_eq!(axis, Axis::AlongX, "data along x is mirrored along it");
        initial.mirrored()
    }

    fn mirror<'mirrored>(
        problem: &ShallowWaterProblem<'_>,
        mirrored: &'mirrored ShallowWaterInitial,
    ) -> ShallowWaterProblem<'mirrored> {
        assert_eq!(mirrored.cells(), problem.cells(), "the mirror keeps the cells");
        assert_eq!(problem.axis(), Axis::AlongX, "the mirror negates the x momentum");
        ShallowWaterProblem::new(problem.axis(), Courant(problem.courant()), mirrored)
    }

    fn boundary(problem: &ShallowWaterProblem<'_>) -> Boundary {
        problem.boundary()
    }

    fn initial<'initial>(problem: &Self::Problem<'initial>) -> &'initial ShallowWaterInitial {
        problem.initial()
    }

    fn describe(problem: &ShallowWaterProblem<'_>, label: &str) -> String {
        assert!(!label.is_empty(), "a case has a name");
        let cells = problem.cells().value();
        assert!(cells >= super::CELLS_COARSEST, "a check runs at N ≥ 32");
        format!("{label}, N = {cells}, along {}", problem.axis())
    }

    fn start(problem: &ShallowWaterProblem<'_>) -> Self {
        let scheme = S::new(problem);
        assert_eq!(scheme.steps(), 0, "a new scheme has taken no step");
        assert_eq!(scheme.time().to_bits(), 0.0_f64.to_bits(), "a new scheme is at time 0");
        let (axis, gravity) = (problem.axis(), problem.gravity());
        let averages: Box<[f64]> = ShallowWaterVariable::ALL
            .iter()
            .flat_map(|variable| problem.initial().averages(*variable))
            .copied()
            .collect();
        let current = Extent::spanning(&averages, axis, gravity);
        assert!(current.speed > 0.0, "still water has a celerity");
        Self {
            scheme,
            axis,
            courant: problem.courant(),
            gravity,
            boundary: problem.boundary(),
            cells: problem.cells(),
            far: far_cells_of(&averages, System::ShallowWater),
            filling: filling(problem, &averages),
            averages,
            current,
            largest: current,
            driven: 0,
        }
    }

    fn advance_to(
        &mut self,
        time: f64,
        check: Check,
        context: &str,
    ) -> Result<Box<[Stride]>, Failure> {
        assert!(time >= self.time(), "{context}: a run does not go back in time");
        assert!(time.is_finite(), "{context}: a run ends at a finite time");
        drive_through(self, Course { time, steps_most: STEP_LIMIT, check, context })
    }

    /// On an outflow run over a flat bed, stops before the first step in which a signal of the
    /// scheme could have crossed the far cells to a face, as Euler's does. Over a bed that is not
    /// flat it takes no step, since the inflow is unknown from the start ([`filling`]).
    fn advance_accounted(
        &mut self,
        time: f64,
        check: Check,
        context: &str,
    ) -> Result<Box<[Stride]>, Failure> {
        let Check::Conservation { method } = check else {
            unreachable!("only conservation accounts for the totals, not {check}")
        };
        assert_eq!(self.driven, 0, "{context}: the far states last from the start of a run");
        // #[gamma::skip(iter.any_to_all, reason = "an outflow run knows all four or none")]
        let known = self.filling.iter().any(Option::is_some);
        match self.boundary {
            Boundary::Periodic => self.advance_to(time, check, context),
            Boundary::Outflow if known => {
                let steps_most = self.far.div_euclid(reach_per_step(method));
                assert!(steps_most >= 1, "{context}: the far states last at least one step");
                drive_through(self, Course { time, steps_most, check, context })
            }
            Boundary::Outflow => Ok(Box::new([])),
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
        let scales = global(self.largest.scales(), self.axis);
        assert!(scales.iter().all(|scale| *scale >= 0.0), "a scale is not negative");
        let totals: Box<[Total]> = scales
            .iter()
            .zip(self.filling)
            .map(|(scale, rate)| {
                let inflow = rate.map(|known| cells * (time * known));
                Total { scale: cells * scale, inflow }
            })
            .collect();
        assert_eq!(totals.len(), Self::VARIABLES.len(), "each variable has a total");
        totals
    }
}

impl<S: ShallowWaterScheme> OneAxis for SteppedShallowWater<S> {
    /// Not z, which is the vertical (ADR-0042, point 4).
    const TURNS: &'static [Axis] = &[Axis::AlongY];

    fn turn_initial(initial: &ShallowWaterInitial, axis: Axis) -> ShallowWaterInitial {
        initial.turned(axis)
    }

    fn along<'turned>(
        problem: &ShallowWaterProblem<'_>,
        turned: &'turned ShallowWaterInitial,
        axis: Axis,
    ) -> ShallowWaterProblem<'turned> {
        assert_eq!(turned.cells(), problem.cells(), "the turn keeps the cells");
        assert_eq!(problem.axis(), Axis::AlongX, "a problem is turned from x");
        ShallowWaterProblem::new(axis, Courant(problem.courant()), turned)
    }

    fn turned_back(averages: &[f64], axis: Axis) -> Box<[f64]> {
        let frame = ShallowWaterVariable::in_frame(axis);
        let back: Box<[f64]> = frame
            .iter()
            .flat_map(|variable| shallow_water_row(averages, *variable))
            .copied()
            .collect();
        assert_eq!(back.len(), averages.len(), "the turn keeps the averages");
        assert!(!back.is_empty(), "a run has at least one cell");
        back
    }

    fn translated<'moved>(
        problem: &ShallowWaterProblem<'_>,
        moved: &'moved ShallowWaterInitial,
    ) -> ShallowWaterProblem<'moved> {
        assert_eq!(moved.cells(), problem.cells(), "the translation keeps the cells");
        assert_eq!(problem.boundary(), Boundary::Periodic, "only a periodic problem moves");
        ShallowWaterProblem::new(problem.axis(), Courant(problem.courant()), moved)
    }

    fn rotated(initial: &ShallowWaterInitial, rotation: u32) -> ShallowWaterInitial {
        initial.rotated(rotation)
    }

    fn axis(problem: &ShallowWaterProblem<'_>) -> Axis {
        problem.axis()
    }
}

#[cfg(test)]
mod edge_tests;

#[cfg(test)]
mod tests {
    use super::{Extent, filling};
    use crate::contract::{Axis, Boundary, Courant, ShallowWaterInitial, ShallowWaterProblem};

    // Goal: the extent of a state is what the margins say, in the face frame of the problem's
    // axis. Method: one cell with h = 2, (u, v) = (4, −1), b = −½ and g = 8, whose quantities are
    // exact: c = √16 = 4. Along x the normal speed is 4, along y it is 1.
    #[test]
    fn a_shallow_water_extent_is_read_in_the_face_frame() {
        let averages = [2.0, 8.0, -2.0, -0.5];
        for (axis, expected) in [(Axis::AlongX, [8.0, 1.0]), (Axis::AlongY, [5.0, 4.0])] {
            let extent = Extent::spanning(&averages, axis, 8.0);
            let found = [extent.speed, extent.transverse];
            assert_eq!(found.map(f64::to_bits), expected.map(f64::to_bits), "along {axis}");
            assert_eq!(extent.depth.to_bits(), 2.0_f64.to_bits(), "H along {axis}");
            assert_eq!(extent.bed.to_bits(), 0.5_f64.to_bits(), "B along {axis}");
            let scale = 2.5 * extent.speed;
            assert_eq!(extent.scales()[1].to_bits(), scale.to_bits(), "S (H + B) along {axis}");
        }
    }

    // Goal: conservation holds each total to what the M3 plan's Checks say: every one over a flat
    // bed, all but the normal momentum over another on a periodic grid, and none there with outflow
    // boundaries; and what flows in is the flux of the low far state less that of the high one, in
    // the global frame. Method: two cells along y with h = 1 and 2, momenta (3, 2) and (0, 4) along
    // (x, y) and g = 2, whose fluxes (hv, hv² + ½gh², hvu) are exact: (2, 5, 6) and (4, 12, 0).
    #[test]
    fn the_inflow_is_known_only_where_nothing_else_moves_the_totals() {
        let start = |boundary: Boundary, bed: [f64; 2]| {
            let rows: [Box<[f64]>; 4] =
                [Box::new([1.0, 2.0]), Box::new([3.0, 0.0]), Box::new([2.0, 4.0]), Box::new(bed)];
            ShallowWaterInitial::new(2.0, boundary, rows)
        };
        let rates = |initial: &ShallowWaterInitial| {
            let problem = ShallowWaterProblem::new(Axis::AlongY, Courant(0.5), initial);
            filling(&problem, &[1.0, 2.0, 3.0, 0.0, 2.0, 4.0, 0.0, 0.0])
        };
        let (flat, stepped) = ([0.5, 0.5], [0.0, 0.5]);
        let still = Some(0.0);
        assert_eq!(rates(&start(Boundary::Periodic, flat)), [still; 4], "periodic, flat");
        let forced = [still, still, None, still];
        assert_eq!(rates(&start(Boundary::Periodic, stepped)), forced, "the bed pushes along y");
        let inflow = [Some(-2.0), Some(6.0), Some(-7.0), still];
        assert_eq!(rates(&start(Boundary::Outflow, flat)), inflow, "outflow, flat");
        assert_eq!(rates(&start(Boundary::Outflow, stepped)), [None; 4], "outflow, not flat");
    }
}
