//! The controls of the checks on the vortex and on the oblique waves: donor cell and PLM on a box,
//! unsplit, and bad variants of them (the M4 plan, `m4-reference-vortex`).
//!
//! They are written in `reference`, independently of `kernels` and of the solver. A [`Linear`] does
//! what its [`Recipe`] says. Each stage reads ρ, u, v, w and p, or h, u, v and b, from the averages
//! of every cell, once in the face frame of each active axis. It reconstructs each of them at the
//! cell's two faces along that axis as q ± σ/2, with the slope σ of `crate::checks::plm`, or 0 for
//! donor cell. The flux of a face is one of those of 1D's controls (`crate::euler::controls`,
//! `crate::shallow_water::controls`), or for the wrong γ that of `crate::euler::plm`. A stage
//! subtracts the flux differences along the axes x, y and z, in this order, all from the state that
//! the stage starts from, and then adds the bed's forces in the same order. PLM advances by SSP-RK2
//! or SSP-RK3 and donor cell by forward Euler. Each step is the least over the active axes of ν Δx
//! / max(|ū| + c), the last shortened to end exactly at the time asked for.
//!
//! The scheme reads its recipe at run time, so that one copy of the code serves every row. A
//! [`Choice`] names the recipe of a [`Control`], the scheme that the contract makes from a problem
//! alone.

use core::array::from_fn;
use core::fmt;
use core::marker::PhantomData;

use base::index::CellCount;

use super::systems::Laws;
use super::{BoxProblem, BoxScheme, Euler, Grid, ShallowWater, part, with_part};
use crate::checks::euler::square_root;
use crate::checks::plm::{Central, Fromm, Minmod, Slope, Stages, VanLeer, shu_osher, slope};
use crate::checks::steps::STEP_LIMIT;
use crate::contract::{Axis, Boundary, Limiter, SspRungeKutta, largest_magnitude};
use crate::euler::RiemannSolver;
use crate::euler::controls::{self as gas, Flux as GasFlux};
use crate::euler::exact::{GAMMA, State as Gas, larger};
use crate::euler::plm::WrongGasLlf;
use crate::shallow_water::RiemannSolver as WaterSolver;
use crate::shallow_water::controls::{self as water, Flux as WaterFlux};
use crate::shallow_water::exact::{GRAVITY, State as Water};

/// How PLM reconstructs the states at the faces and how it advances.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Reconstruction {
    /// The limiter of the slopes, or none for Fromm's unlimited central slope.
    pub(crate) limiter: Option<Limiter>,
    /// The integrator.
    pub(crate) integrator: SspRungeKutta,
}

/// The order in which a step takes the axes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sweep {
    /// Every stage takes the fluxes along all axes from one state: unsplit.
    Together,
    /// A full step along each axis after the other, each from what the one before it left.
    InTurn,
    /// As [`Self::InTurn`] in the plane (z, x), and as [`Self::Together`] in any other box.
    InTurnInZx,
    /// None of them: the averages stay as they are.
    Never,
}

/// What a [`Linear`] does, with a flux named by `F`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Recipe<F> {
    /// PLM's reconstruction and integrator, or none for donor cell with forward Euler.
    pub(crate) plm: Option<Reconstruction>,
    /// The flux.
    pub(crate) flux: F,
    /// The order of the axes.
    pub(crate) sweep: Sweep,
}

impl<F> Recipe<F> {
    /// The slope of a cell from its differences `behind` and `ahead`.
    ///
    /// # Symmetric
    ///
    /// Swapping `behind` and `ahead` gives the same result, as with each slope of [`slope`].
    fn slope(&self, behind: f64, ahead: f64) -> f64 {
        assert!(behind.is_finite(), "the difference {behind} is finite");
        assert!(ahead.is_finite(), "the difference {ahead} is finite");
        let Some(Reconstruction { limiter, .. }) = self.plm else {
            return 0.0;
        };
        match limiter {
            None => slope::<Fromm>(behind, ahead),
            Some(Limiter::Minmod) => slope::<Minmod>(behind, ahead),
            Some(Limiter::VanLeer) => slope::<VanLeer>(behind, ahead),
            Some(Limiter::MonotonizedCentral) => slope::<Central>(behind, ahead),
        }
    }
}

/// The flux of a gas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GasChoice {
    /// That of a row with the Riemann solver.
    Row(RiemannSolver),
    /// LLF's flux of a gas of γ = 5/3 ([`WrongGasLlf`]).
    WrongGamma,
}

/// The flux of the water.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WaterChoice {
    /// That of a row with the Riemann solver.
    Row(WaterSolver),
    /// LLF's flux with half the pressure ([`water::HalfGravity`]).
    HalfGravity,
}

/// The flux through a face, in its face frame, with the pressure of the state on either side.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Passage<const VARIABLES: usize> {
    /// The flux.
    pub(crate) flux: [f64; VARIABLES],
    /// The pressure on the low side, then on the high one, as the bed's force takes it: 0 for a
    /// gas, which has no bed.
    pressures: [f64; 2],
}

/// A system as a [`Linear`] solves it. Every state is in the face frame of an axis.
pub(crate) trait Fluid<const VARIABLES: usize>: Laws {
    /// The name of a flux.
    type Flux: Copy + fmt::Debug + PartialEq + 'static;

    /// The system's constant, γ or g, that the fluxes are written for.
    const CONSTANT: f64;

    /// ρ, u, v, w and p, or h, u, v and b, of the averages `conserved`, as the flux `choice` takes
    /// them, asserting them admissible.
    fn primitives(conserved: [f64; VARIABLES], choice: Self::Flux) -> [f64; VARIABLES];

    /// The signal speed |u| + c of the state with the variables `primitives`.
    fn speed(primitives: [f64; VARIABLES], choice: Self::Flux) -> f64;

    /// The flux `choice` between the states with the variables `sides`, the low side's first.
    fn passage(sides: [[f64; VARIABLES]; 2], choice: Self::Flux) -> Passage<VARIABLES>;

    /// What the slopes inside a cell take from the bed's force, from the variables at the cell's
    /// two faces: ½g (`h_lo` + `h_hi`) times the rise of the surface, or 0 for a gas.
    fn inside(faces: [[f64; VARIABLES]; 2]) -> f64;
}

/// The gas with the variables ρ, u, v, w and p.
fn gas_of([density, normal, second, third, pressure]: [f64; 5]) -> Gas {
    assert!(density > 0.0, "the density {density} is positive");
    assert!(pressure > 0.0, "the pressure {pressure} is positive");
    Gas { density, velocity: [normal, second, third], pressure }
}

/// The ratio of specific heats of the gas whose flux is `choice`.
fn gamma_of(choice: GasChoice) -> f64 {
    let gamma = match choice {
        GasChoice::Row(_) => GAMMA,
        GasChoice::WrongGamma => <WrongGasLlf as GasFlux>::GAMMA,
    };
    assert!(gamma > 1.0, "a gas has γ > 1");
    gamma
}

impl Fluid<5> for Euler {
    type Flux = GasChoice;

    const CONSTANT: f64 = GAMMA;

    fn primitives(conserved: [f64; 5], choice: GasChoice) -> [f64; 5] {
        let Gas { density, velocity: [normal, second, third], pressure } =
            Gas::of_gas(conserved, gamma_of(choice));
        assert!(normal.is_finite(), "the velocity {normal} is finite");
        assert!(pressure > 0.0, "the pressure {pressure} is positive");
        [density, normal, second, third, pressure]
    }

    fn speed([density, normal, _, _, pressure]: [f64; 5], choice: GasChoice) -> f64 {
        assert!(density > 0.0, "the density {density} is positive");
        let speed = normal.abs() + square_root(gamma_of(choice) * pressure / density);
        assert!(speed.is_finite(), "the speed {speed} is finite");
        speed
    }

    fn passage([low, high]: [[f64; 5]; 2], choice: GasChoice) -> Passage<5> {
        let face = gas::Face { left: gas_of(low), right: gas_of(high) };
        let flux = match choice {
            GasChoice::Row(RiemannSolver::Llf) => gas::Llf::flux(&face),
            GasChoice::Row(RiemannSolver::Hlle) => gas::Hlle::flux(&face),
            GasChoice::Row(RiemannSolver::Hllc) => gas::Hllc::flux(&face),
            GasChoice::WrongGamma => WrongGasLlf::flux(&face),
        };
        assert!(flux.iter().all(|part| part.is_finite()), "the flux is finite");
        Passage { flux, pressures: [0.0; 2] }
    }

    fn inside([low, high]: [[f64; 5]; 2]) -> f64 {
        assert!(low[0] > 0.0, "the gas has mass at the low face");
        assert!(high[0] > 0.0, "and at the high one");
        0.0
    }
}

impl Fluid<4> for ShallowWater {
    type Flux = WaterChoice;

    const CONSTANT: f64 = GRAVITY;

    fn primitives([depth, along, across, bed]: [f64; 4], _choice: WaterChoice) -> [f64; 4] {
        assert!(depth > 0.0, "the scheme steps from positive depths, not {depth}");
        assert!(bed.is_finite(), "the bed has a height");
        [depth, along / depth, across / depth, bed]
    }

    fn speed([depth, normal, transverse, _]: [f64; 4], _choice: WaterChoice) -> f64 {
        let speed = normal.abs() + Water { depth, velocity: [normal, transverse] }.celerity();
        assert!(speed > 0.0, "water has a celerity");
        assert!(speed.is_finite(), "the speed {speed} is finite");
        speed
    }

    /// The hydrostatic reconstruction: each side loses the depth that lies below the higher bed.
    fn passage([low, high]: [[f64; 4]; 2], choice: WaterChoice) -> Passage<4> {
        let highest = larger(low[3], high[3]);
        let [left, right] = [low, high].map(|[depth, normal, transverse, bed]| {
            let above = depth - (highest - bed);
            assert!(above > 0.0, "the bed is covered on both sides, not by {above}");
            Water { depth: above, velocity: [normal, transverse] }
        });
        let face = water::Face { left, right };
        let flux = match choice {
            WaterChoice::Row(WaterSolver::Llf) => water::Llf::flux(&face),
            WaterChoice::Row(WaterSolver::Hlle) => water::Hlle::flux(&face),
            WaterChoice::Row(WaterSolver::Hllc) => water::Hllc::flux(&face),
            WaterChoice::HalfGravity => water::HalfGravity::flux(&face),
        };
        assert!(flux.iter().all(|part| part.is_finite()), "the flux is finite");
        Passage { flux, pressures: [left.pressure(), right.pressure()] }
    }

    fn inside([low, high]: [[f64; 4]; 2]) -> f64 {
        let rise = (high[0] + high[3]) - (low[0] + low[3]);
        assert!(rise.is_finite(), "the surface has a finite slope");
        0.5 * GRAVITY * (high[0] + low[0]) * rise
    }
}

/// The change of one cell along an axis, in units of a flux, in the face frame of the axis.
#[derive(Clone, Copy, Debug)]
struct Change<const VARIABLES: usize> {
    /// The flux through the high face less that through the low one.
    flux: [f64; VARIABLES],
    /// The bed's force, which the normal momentum gains.
    force: f64,
}

/// A scheme on a box that does what its [`Recipe`] says.
#[derive(Clone, Debug)]
pub(crate) struct Linear<M: Fluid<VARIABLES>, const VARIABLES: usize> {
    /// The recipe.
    recipe: Recipe<M::Flux>,
    /// The averages of each variable, in the order of the system's variables.
    rows: [Box<[f64]>; VARIABLES],
    /// The cells along each axis.
    grid: Grid,
    /// The boundary at both ends of every axis.
    boundary: Boundary,
    /// The Courant number.
    courant: f64,
    /// The time reached.
    time: f64,
    /// The steps taken.
    steps: u32,
    /// The active axes, each with the wave-speed bound of the last step along it, 0 before the
    /// first.
    speeds: Box<[(Axis, f64)]>,
}

impl<M: Fluid<VARIABLES>, const VARIABLES: usize> Linear<M, VARIABLES> {
    /// The scheme `recipe` at the start of `problem`.
    pub(crate) fn new(problem: &BoxProblem<M>, recipe: Recipe<M::Flux>) -> Self {
        let constant = problem.setting.constant;
        assert_eq!(constant.to_bits(), M::CONSTANT.to_bits(), "the fluxes' gas or gravity");
        assert_eq!(M::VARIABLES.len(), VARIABLES, "the scheme holds every variable");
        let grid = Grid::new(Axis::ALL.map(|axis| problem.cells_along(axis).value()));
        Self {
            recipe,
            rows: from_fn(|place| problem.averages(M::VARIABLES[place]).into()),
            grid,
            boundary: problem.boundary(),
            courant: problem.courant(),
            time: 0.0,
            steps: 0,
            speeds: grid.active().iter().map(|axis| (*axis, 0.0)).collect(),
        }
    }

    /// The averages of `variable`.
    pub(crate) fn row(&self, variable: M::Variable) -> &[f64] {
        let found = M::VARIABLES.iter().zip(&self.rows).find(|(held, _)| **held == variable);
        let (_, row) = found.expect("the scheme holds every variable");
        assert_eq!(CellCount::from_usize(row.len()), self.grid.cells(), "an average per cell");
        row
    }

    /// The averages of `variable`, to change.
    fn row_mut(&mut self, variable: M::Variable) -> &mut [f64] {
        let mut rows = M::VARIABLES.iter().zip(&mut self.rows);
        let found = rows.find(|(held, _)| **held == variable);
        let (_, row) = found.expect("the scheme holds every variable");
        assert!(!row.is_empty(), "a box has cells");
        row
    }

    /// The variables that the slopes are taken of, of every cell in the face frame of `axis`.
    fn primitives(&self, axis: Axis) -> Box<[[f64; VARIABLES]]> {
        let frame = M::in_frame(axis);
        assert_eq!(frame.len(), VARIABLES, "a face frame holds every variable");
        let rows: [&[f64]; VARIABLES] = from_fn(|place| self.row(frame[place]));
        let choice = self.recipe.flux;
        let primitives: Box<[[f64; VARIABLES]]> = (0..rows[0].len())
            .map(|cell| M::primitives(from_fn(|place| rows[place][cell]), choice))
            .collect();
        assert_eq!(CellCount::from_usize(primitives.len()), self.grid.cells(), "every cell");
        primitives
    }

    /// The variables at the low and at the high face of the middle one of three `cells`.
    fn faces_of(&self, cells: &[[f64; VARIABLES]]) -> [[f64; VARIABLES]; 2] {
        assert_eq!(cells.len(), 3, "a slope reads the cell and its two neighbours");
        let (before, own, after) = (&cells[0], &cells[1], &cells[2]);
        let half: [f64; VARIABLES] = from_fn(|place| {
            let (behind, ahead) = (own[place] - before[place], after[place] - own[place]);
            0.5 * self.recipe.slope(behind, ahead)
        });
        [from_fn(|place| own[place] - half[place]), from_fn(|place| own[place] + half[place])]
    }

    /// The changes of the cells of one line, from the variables of its `cells` with two ghost
    /// cells at each end.
    fn changes_of_line(&self, cells: &[[f64; VARIABLES]]) -> Box<[Change<VARIABLES>]> {
        assert!(cells.len() >= 5, "a line has a cell and its ghost cells");
        let choice = self.recipe.flux;
        let edges: Box<[[[f64; VARIABLES]; 2]]> =
            cells.windows(3).map(|three| self.faces_of(three)).collect();
        let faces: Box<[Passage<VARIABLES>]> = edges
            .windows(2)
            .map(|pair| {
                assert_eq!(pair.len(), 2, "a face lies between two cells");
                let ([_, left], [right, _]) = (pair[0], pair[1]);
                M::passage([left, right], choice)
            })
            .collect();
        let changes: Box<[Change<VARIABLES>]> = faces
            .windows(2)
            .zip(edges.iter().skip(1))
            .map(|(pair, own)| Change {
                flux: from_fn(|place| pair[1].flux[place] - pair[0].flux[place]),
                force: (pair[1].pressures[0] - pair[0].pressures[1]) - M::inside(*own),
            })
            .collect();
        assert_eq!(changes.len() + 4, cells.len(), "every cell of the line changes");
        changes
    }

    /// The change of every cell along `axis`.
    fn changes(&self, axis: Axis) -> Box<[Change<VARIABLES>]> {
        let primitives = self.primitives(axis);
        let count = self.grid.along(axis);
        assert!(count >= 2, "{axis} is active");
        let [first, second, third, fourth] = match self.boundary {
            Boundary::Periodic => [count - 2, count - 1, 0, 1],
            Boundary::Outflow => [0, 0, count - 1, count - 1],
        };
        let mut changes = vec![Change { flux: [0.0; VARIABLES], force: 0.0 }; primitives.len()];
        let starts = self.grid.positions().filter(|position| part(*position, axis) == 0);
        for start in starts {
            let place = |along: u32| self.grid.offset(with_part(start, axis, along)).to_usize();
            let line: Box<[[f64; VARIABLES]]> = [first, second]
                .into_iter()
                .chain(0..count)
                .chain([third, fourth])
                .map(|along| primitives[place(along)])
                .collect();
            for (along, change) in (0..count).zip(self.changes_of_line(&line)) {
                changes[place(along)] = change;
            }
        }
        assert_eq!(changes.len(), primitives.len(), "every cell changes");
        changes.into()
    }

    /// One forward-Euler stage of length `step` along `axes`, all from the current averages.
    fn stage(&mut self, axes: &[Axis], step: f64) {
        assert!(step > 0.0, "a stage moves time forward");
        assert!(!axes.is_empty(), "the state changes along an axis");
        let changes: Box<[(Axis, Box<[Change<VARIABLES>]>)]> =
            axes.iter().map(|axis| (*axis, self.changes(*axis))).collect();
        for (axis, cells) in &changes {
            let ratio = step * f64::from(self.grid.along(*axis));
            for (place, variable) in M::in_frame(*axis).into_iter().enumerate() {
                let changing = self.row_mut(variable).iter_mut().zip(cells);
                changing.for_each(|(average, change)| *average -= ratio * change.flux[place]);
            }
        }
        for (axis, cells) in &changes {
            let ratio = step * f64::from(self.grid.along(*axis));
            let normal = M::in_frame(*axis)[1];
            for (average, change) in self.row_mut(normal).iter_mut().zip(cells) {
                *average += ratio * change.force;
            }
        }
    }

    /// One step of length `step` along `axes` with the recipe's integrator.
    fn advance(&mut self, axes: &[Axis], step: f64) {
        assert!(step > 0.0, "a step moves time forward");
        let Some(Reconstruction { integrator, .. }) = self.recipe.plm else {
            self.stage(axes, step);
            return;
        };
        let start = self.rows.clone();
        let stages = shu_osher(integrator);
        assert!(stages.len() >= 2, "an integrator of order 2 has two stages or more");
        for weights in stages {
            self.stage(axes, step);
            let Some(combination) = weights else { continue };
            for (row, initial) in self.rows.iter_mut().zip(&start) {
                combination.combine(row, initial);
            }
        }
    }

    /// One step toward `time` ([`BoxScheme::step_toward`]).
    pub(crate) fn step_toward(&mut self, time: f64) {
        assert!(time > self.time, "a step is taken toward a later time");
        let axes = self.grid.active();
        let choice = self.recipe.flux;
        self.speeds = axes
            .iter()
            .map(|axis| {
                let states = self.primitives(*axis);
                let speeds: Box<[f64]> =
                    states.iter().map(|state| M::speed(*state, choice)).collect();
                (*axis, largest_magnitude(&speeds))
            })
            .collect();
        let full = self
            .speeds
            .iter()
            .map(|(axis, speed)| self.courant / (f64::from(self.grid.along(*axis)) * speed))
            .fold(f64::INFINITY, |least, step| if step < least { step } else { least });
        assert!(full.is_finite(), "a sound speed keeps the step finite");
        assert!(full > 0.0, "a full step moves time forward");
        let remaining = time - self.time;
        let last = remaining <= full;
        let step = if last { remaining } else { full };
        let in_zx = *axes == [Axis::AlongX, Axis::AlongZ];
        match (self.recipe.sweep, in_zx) {
            (Sweep::Together, _) | (Sweep::InTurnInZx, false) => self.advance(&axes, step),
            (Sweep::InTurn, _) | (Sweep::InTurnInZx, true) => {
                axes.iter().for_each(|axis| self.advance(&[*axis], step));
            }
            (Sweep::Never, _) => {}
        }
        self.time = if last { time } else { self.time + full };
        self.steps += 1;
    }
}

/// The averages of the scheme `recipe` on `problem` at `time`, one variable after another.
pub(crate) fn evolved<M: Fluid<VARIABLES>, const VARIABLES: usize>(
    problem: &BoxProblem<M>,
    recipe: Recipe<M::Flux>,
    time: f64,
) -> Box<[f64]> {
    let mut scheme = Linear::new(problem, recipe);
    for _ in 0..STEP_LIMIT {
        if scheme.time >= time {
            break;
        }
        scheme.step_toward(time);
    }
    assert_eq!(scheme.time.to_bits(), time.to_bits(), "the run ends at the time asked for");
    let averages: Box<[f64]> =
        M::VARIABLES.iter().flat_map(|variable| scheme.row(*variable)).copied().collect();
    assert_eq!(averages.len(), problem.averages.len(), "a run keeps its cells");
    assert!(averages.iter().all(|average| average.is_finite()), "a control stays finite");
    averages
}

/// The reconstruction and the integrator of a [`Choice`], named at compile time.
pub(crate) trait Family {
    /// PLM's, or none for donor cell with forward Euler.
    const PLM: Option<Reconstruction>;
}

/// Marks donor cell with forward Euler.
#[derive(Debug)]
pub(crate) struct Donor;

impl Family for Donor {
    const PLM: Option<Reconstruction> = None;
}

/// Marks PLM with the slope `L` and the integrator `I`.
#[derive(Debug)]
pub(crate) struct Plm<L, I> {
    /// The slope and the integrator.
    choice: PhantomData<(L, I)>,
}

impl<L: Slope, I: Stages> Family for Plm<L, I> {
    const PLM: Option<Reconstruction> =
        Some(Reconstruction { limiter: L::LIMITER, integrator: I::INTEGRATOR });
}

/// The recipe of a [`Control`] of a system whose fluxes `F` names.
pub(crate) trait Choice<F> {
    /// The recipe.
    const RECIPE: Recipe<F>;
}

/// Names the recipe of the family `S`, the flux `F` of a row, and all axes together.
#[derive(Debug)]
pub(crate) struct Sound<S, F> {
    /// The family and the flux.
    choice: PhantomData<(S, F)>,
}

impl<S: Family, F: gas::Solver> Choice<GasChoice> for Sound<S, F> {
    const RECIPE: Recipe<GasChoice> =
        Recipe { plm: S::PLM, flux: GasChoice::Row(F::SOLVER), sweep: Sweep::Together };
}

impl<S: Family, F: water::Solver> Choice<WaterChoice> for Sound<S, F> {
    const RECIPE: Recipe<WaterChoice> =
        Recipe { plm: S::PLM, flux: WaterChoice::Row(F::SOLVER), sweep: Sweep::Together };
}

/// Names the recipe of `C` with the axes taken one after the other.
#[derive(Debug)]
pub(crate) struct Split<C> {
    /// The recipe.
    choice: PhantomData<C>,
}

impl<F: Copy, C: Choice<F>> Choice<F> for Split<C> {
    const RECIPE: Recipe<F> = Recipe { sweep: Sweep::InTurn, ..C::RECIPE };
}

/// Names the recipe of `C` with the axes taken one after the other in the plane (z, x) alone.
#[derive(Debug)]
pub(crate) struct SplitInZx<C> {
    /// The recipe.
    choice: PhantomData<C>,
}

impl<F: Copy, C: Choice<F>> Choice<F> for SplitInZx<C> {
    const RECIPE: Recipe<F> = Recipe { sweep: Sweep::InTurnInZx, ..C::RECIPE };
}

/// Names the recipe of `C` with a flux for the wrong constant: a gas of γ = 5/3, or water under
/// half the gravity.
#[derive(Debug)]
pub(crate) struct WrongConstant<C> {
    /// The recipe.
    choice: PhantomData<C>,
}

impl<C: Choice<GasChoice>> Choice<GasChoice> for WrongConstant<C> {
    const RECIPE: Recipe<GasChoice> = Recipe { flux: GasChoice::WrongGamma, ..C::RECIPE };
}

impl<C: Choice<WaterChoice>> Choice<WaterChoice> for WrongConstant<C> {
    const RECIPE: Recipe<WaterChoice> = Recipe { flux: WaterChoice::HalfGravity, ..C::RECIPE };
}

/// Names the recipe of `C` with no axis taken, so that no average changes.
#[derive(Debug)]
pub(crate) struct Still<C> {
    /// The recipe.
    choice: PhantomData<C>,
}

impl<F: Copy, C: Choice<F>> Choice<F> for Still<C> {
    const RECIPE: Recipe<F> = Recipe { sweep: Sweep::Never, ..C::RECIPE };
}

/// A [`Linear`] with the recipe of `C`, as a scheme of the contract.
#[derive(Debug)]
pub(crate) struct Control<M: Fluid<VARIABLES>, C, const VARIABLES: usize> {
    /// The scheme.
    scheme: Linear<M, VARIABLES>,
    /// The recipe.
    choice: PhantomData<C>,
}

/// The control of Euler's checks with the recipe of `C`.
pub(crate) type GasControl<C> = Control<Euler, C, 5>;

/// The control of the shallow water checks with the recipe of `C`.
pub(crate) type WaterControl<C> = Control<ShallowWater, C, 4>;

impl<M, C, const VARIABLES: usize> BoxScheme for Control<M, C, VARIABLES>
where
    M: Fluid<VARIABLES>,
    C: Choice<M::Flux>,
{
    type System = M;

    fn new(problem: &BoxProblem<M>) -> Self {
        let scheme = Linear::new(problem, C::RECIPE);
        assert_eq!(scheme.steps, 0, "a new scheme has taken no step");
        assert!(scheme.time <= 0.0, "and is at time 0");
        Self { scheme, choice: PhantomData }
    }

    fn step_toward(&mut self, time: f64) {
        self.scheme.step_toward(time);
    }

    fn cell_averages(&self, variable: M::Variable) -> &[f64] {
        self.scheme.row(variable)
    }

    fn cells_along(&self, axis: Axis) -> CellCount {
        let cells = self.scheme.grid.along(axis);
        assert!(cells >= 1, "a box has a cell along {axis}");
        CellCount::new(cells)
    }

    fn steps(&self) -> u32 {
        self.scheme.steps
    }

    fn time(&self) -> f64 {
        self.scheme.time
    }

    fn wave_speed_max(&self, axis: Axis) -> f64 {
        let found = self.scheme.speeds.iter().find(|(active, _)| *active == axis);
        let (_, speed) = found.expect("the bound is read along an active axis");
        assert!(*speed >= 0.0, "a magnitude is not negative");
        *speed
    }
}
