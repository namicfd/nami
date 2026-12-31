//! Unsplit donor cell with Rusanov's flux on a box, the positive control of the checks, and bad
//! variants that each break one thing (the M4 plan, `m4-reference-contract`).
//!
//! [`Unsplit`] is written here from the equations, independently of `kernels`. Each step takes the
//! fluxes along every active axis from the averages it starts from, subtracts their differences in
//! the order x, y, z, and then adds the sources in the same order. The flux of a face is Rusanov's,
//! ½ (F(`U_L`) + F(`U_R`)) − ½ s (`U_R` − `U_L`), at the larger |u| + c of its two states (Rusanov
//! 1961; FVM §12.5), in the face frame of its axis. Shallow water's states at a face have the
//! depths h* = h − (b* − b) over the higher bed b*, and a cell's normal momentum gains the
//! difference of its own two pressures ½gh*² (Audusse, Bouchut, Bristeau, Klein and Perthame, SIAM
//! J. Sci. Comput. 25, 2004). Each step is the least over the active axes of ν Δx / max(|ū| + c),
//! the last shortened to end exactly at the time asked for.
//!
//! With d active axes a step is the mean of d steps in 1D, each at d times ν. Each of those keeps ρ
//! and p, or h, positive for dν ≤ 1, as `crate::checks::rusanov` and `crate::checks::hydrostatic`
//! say, and so does their mean.

use core::array::from_fn;
use core::marker::PhantomData;

use base::index::CellCount;

use super::systems::Laws;
use super::{BoxProblem, BoxScheme, BoxSystem, Euler, Grid, ShallowWater, part, with_part};
use crate::checks::euler::square_root;
use crate::contract::{Axis, Boundary, largest_magnitude};

/// What is wrong with an [`Unsplit`] scheme, if anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Defect {
    /// Nothing.
    Sound,
    /// Leaves out the flux differences and the source along y, and steps correctly.
    SkipsAnAxis,
    /// Takes the step, and the wave-speed bound it reports along every axis, from the first active
    /// axis alone.
    StepOfTheFirstAxis,
    /// Takes the momentum along x as the normal one along every axis.
    IgnoresFrame,
    /// Adds the source along x alone.
    SourceAlongX,
    /// Multiplies the density or depth of the first cell by 1 + 2⁻²⁰ after each step.
    FillsTheFirstCell,
}

/// Chooses the defect of an [`Unsplit`] scheme at compile time, since [`BoxScheme::new`] takes only
/// the problem.
pub(super) trait Flaw {
    /// The defect.
    const DEFECT: Defect;
}

/// Marks [`Defect::Sound`].
#[derive(Debug)]
pub(super) struct Sound;

impl Flaw for Sound {
    const DEFECT: Defect = Defect::Sound;
}

/// Marks [`Defect::SkipsAnAxis`].
#[derive(Debug)]
pub(super) struct SkipsAnAxis;

impl Flaw for SkipsAnAxis {
    const DEFECT: Defect = Defect::SkipsAnAxis;
}

/// Marks [`Defect::StepOfTheFirstAxis`].
#[derive(Debug)]
pub(super) struct StepOfTheFirstAxis;

impl Flaw for StepOfTheFirstAxis {
    const DEFECT: Defect = Defect::StepOfTheFirstAxis;
}

/// Marks [`Defect::IgnoresFrame`].
#[derive(Debug)]
pub(super) struct IgnoresFrame;

impl Flaw for IgnoresFrame {
    const DEFECT: Defect = Defect::IgnoresFrame;
}

/// Marks [`Defect::SourceAlongX`].
#[derive(Debug)]
pub(super) struct SourceAlongX;

impl Flaw for SourceAlongX {
    const DEFECT: Defect = Defect::SourceAlongX;
}

/// Marks [`Defect::FillsTheFirstCell`].
#[derive(Debug)]
pub(super) struct FillsTheFirstCell;

impl Flaw for FillsTheFirstCell {
    const DEFECT: Defect = Defect::FillsTheFirstCell;
}

/// One state in the face frame of an axis: a cell's, or one side of a face.
#[derive(Clone, Copy, Debug)]
pub(super) struct State<const VARIABLES: usize> {
    /// The averages, the momentum normal to the faces second.
    conserved: [f64; VARIABLES],
    /// The normal velocity u.
    normal: f64,
    /// The pressure: p, or ½gh².
    pressure: f64,
    /// The sound speed or celerity c.
    sound: f64,
}

impl<const VARIABLES: usize> State<VARIABLES> {
    /// The signal speed |u| + c.
    fn speed(&self) -> f64 {
        let speed = self.normal.abs() + self.sound;
        assert!(speed.is_finite(), "the speed {speed} is finite");
        assert!(speed > 0.0, "an admissible state has a sound speed");
        speed
    }
}

/// A system as [`Unsplit`] solves it.
pub(super) trait Model<const VARIABLES: usize>: Laws {
    /// The state of the averages `conserved`, asserting that it is admissible.
    fn state(conserved: [f64; VARIABLES], constant: f64) -> State<VARIABLES>;

    /// The two states that the flux of the face between two cells takes.
    fn sides(cells: [State<VARIABLES>; 2], constant: f64) -> [State<VARIABLES>; 2];

    /// The physical flux of `state`.
    fn flux(state: &State<VARIABLES>) -> [f64; VARIABLES];
}

impl Model<5> for Euler {
    fn state(conserved: [f64; 5], constant: f64) -> State<5> {
        let [density, along, across, upward, energy] = conserved;
        assert!(density > 0.0, "the scheme steps from positive densities, not {density}");
        let velocity = [along, across, upward].map(|momentum| momentum / density);
        let [normal, second, third] = velocity;
        let kinetic = 0.5 * density * (normal * normal + second * second + third * third);
        let pressure = (constant - 1.0) * (energy - kinetic);
        assert!(pressure > 0.0, "the scheme steps from positive pressures, not {pressure}");
        let sound = square_root(constant * pressure / density);
        State { conserved, normal, pressure, sound }
    }

    fn sides(cells: [State<5>; 2], constant: f64) -> [State<5>; 2] {
        assert!(constant > 1.0, "the γ-law has γ above 1");
        assert!(cells.iter().all(|cell| cell.pressure > 0.0), "both cells have a pressure");
        cells
    }

    fn flux(state: &State<5>) -> [f64; 5] {
        let State { conserved, normal, pressure, .. } = *state;
        let [mass, along, across, upward, energy] = conserved.map(|average| normal * average);
        assert!(pressure > 0.0, "a state has a positive pressure");
        assert!(mass.is_finite(), "the flux is finite");
        [mass, along + pressure, across, upward, energy + normal * pressure]
    }
}

impl Model<4> for ShallowWater {
    fn state(conserved: [f64; 4], constant: f64) -> State<4> {
        let [depth, along, _, _] = conserved;
        assert!(depth > 0.0, "the scheme steps from positive depths, not {depth}");
        assert!(constant > 0.0, "g is positive");
        let pressure = 0.5 * constant * depth * depth;
        State { conserved, normal: along / depth, pressure, sound: square_root(constant * depth) }
    }

    /// The hydrostatic reconstruction: both cells' velocities at the depths h* over b*.
    fn sides(cells: [State<4>; 2], constant: f64) -> [State<4>; 2] {
        let [low_bed, high_bed] = cells.each_ref().map(|cell| cell.conserved[3]);
        let highest = if low_bed > high_bed { low_bed } else { high_bed };
        assert!(highest >= low_bed, "b* is not below the bed on the low side");
        assert!(highest >= high_bed, "b* is not below the bed on the high side");
        cells.map(|cell| {
            let [depth, along, across, bed] = cell.conserved;
            let left = depth - (highest - bed);
            let momenta = [along, across].map(|momentum| left * (momentum / depth));
            Self::state([left, momenta[0], momenta[1], highest], constant)
        })
    }

    fn flux(state: &State<4>) -> [f64; 4] {
        let State { conserved, normal, pressure, .. } = *state;
        let [_, along, across, _] = conserved;
        assert!(pressure > 0.0, "a state has a positive pressure");
        assert!(along.is_finite(), "the flux is finite");
        [along, along * normal + pressure, normal * across, 0.0]
    }
}

/// One face of a cell: Rusanov's flux through it, and the pressure on the cell's own side.
#[derive(Clone, Copy, Debug)]
struct Face<const VARIABLES: usize> {
    /// The flux.
    flux: [f64; VARIABLES],
    /// The pressure of the state on the low side, then on the high one.
    pressures: [f64; 2],
}

/// The face between the two cells `cells`, the low one first.
fn face<M: Model<VARIABLES>, const VARIABLES: usize>(
    cells: [State<VARIABLES>; 2],
    constant: f64,
) -> Face<VARIABLES> {
    let [low, high] = M::sides(cells, constant);
    let half_speed = 0.5 * largest_magnitude(&[low.speed(), high.speed()]);
    assert!(half_speed > 0.0, "the flux dissipates");
    let (before, after) = (M::flux(&low), M::flux(&high));
    let flux = from_fn(|part| {
        let jump = high.conserved[part] - low.conserved[part];
        f64::midpoint(before[part], after[part]) - half_speed * jump
    });
    assert!(flux.iter().all(|part: &f64| part.is_finite()), "the flux is finite");
    Face { flux, pressures: [low.pressure, high.pressure] }
}

/// The change of every cell along one axis, in units of a flux.
#[derive(Debug)]
struct Change<const VARIABLES: usize> {
    /// The axis.
    axis: Axis,
    /// Per cell the difference of its two fluxes, the high face's less the low one's, in the face
    /// frame.
    fluxes: Box<[[f64; VARIABLES]]>,
    /// Per cell the source of the normal momentum, negated: the pressure on its own side of the
    /// low face less that of the high one. It is 0 for Euler.
    sources: Box<[f64]>,
}

/// Unsplit donor cell for the system `M`, with the defect `F`.
#[derive(Debug)]
pub(super) struct Unsplit<M: BoxSystem, F, const VARIABLES: usize> {
    /// The averages of each variable, in the order of [`BoxSystem::VARIABLES`].
    rows: [Box<[f64]>; VARIABLES],
    /// The cells along each axis.
    grid: Grid,
    /// The boundary at both ends of every axis.
    boundary: Boundary,
    /// The constant of the system.
    constant: f64,
    /// The Courant number.
    courant: f64,
    /// The time reached.
    time: f64,
    /// The steps taken.
    steps: u32,
    /// The wave-speed bound of the last step along each axis, 0 along an inactive one.
    speeds: [f64; 3],
    /// The system and the defect.
    kind: PhantomData<(M, F)>,
}

/// The unsplit scheme for Euler with the defect `F`.
pub(super) type EulerBox<F> = Unsplit<Euler, F, 5>;

/// The unsplit scheme for shallow water with the defect `F`.
pub(super) type WaterBox<F> = Unsplit<ShallowWater, F, 4>;

impl<M: Model<VARIABLES>, F: Flaw, const VARIABLES: usize> Unsplit<M, F, VARIABLES> {
    /// The states of all cells in the face frame of `axis`.
    fn states(&self, axis: Axis) -> Box<[State<VARIABLES>]> {
        let turned = F::DEFECT != Defect::IgnoresFrame;
        let frame = M::in_frame(if turned { axis } else { Axis::AlongX });
        let states: Box<[State<VARIABLES>]> = (0..self.rows[0].len())
            .map(|cell| {
                let conserved = from_fn(|place| self.row(frame[place])[cell]);
                M::state(conserved, self.constant)
            })
            .collect();
        assert_eq!(frame.len(), VARIABLES, "a face frame holds every variable");
        assert_eq!(CellCount::from_usize(states.len()), self.grid.cells(), "a state per cell");
        states
    }

    /// The averages of `variable`.
    fn row(&self, variable: M::Variable) -> &[f64] {
        let found = M::VARIABLES.iter().zip(&self.rows).find(|(held, _)| **held == variable);
        let (_, row) = found.expect("the scheme holds every variable");
        assert_eq!(row.len(), self.rows[0].len(), "every variable has the same cells");
        assert_eq!(M::VARIABLES.len(), VARIABLES, "and each has its row");
        row
    }

    /// The change of every cell along `axis` from `states`, in the face frame of that axis.
    fn change(&self, axis: Axis, states: &[State<VARIABLES>]) -> Change<VARIABLES> {
        let last = self.grid.along(axis) - 1;
        assert!(last >= 1, "{axis} is active");
        let beyond = |end: u32, other: u32| match self.boundary {
            Boundary::Periodic => other,
            Boundary::Outflow => end,
        };
        let state = |position: [u32; 3], along: u32| {
            states[self.grid.offset(with_part(position, axis, along)).to_usize()]
        };
        let (fluxes, sources): (Vec<[f64; VARIABLES]>, Vec<f64>) = self
            .grid
            .positions()
            .map(|position| {
                let along = part(position, axis);
                let below = if along == 0 { beyond(0, last) } else { along - 1 };
                let above = if along == last { beyond(last, 0) } else { along + 1 };
                let own = state(position, along);
                let low = face::<M, VARIABLES>([state(position, below), own], self.constant);
                let high = face::<M, VARIABLES>([own, state(position, above)], self.constant);
                let flux = from_fn(|place| high.flux[place] - low.flux[place]);
                (flux, low.pressures[1] - high.pressures[0])
            })
            .unzip();
        assert_eq!(fluxes.len(), states.len(), "every cell changes");
        Change { axis, fluxes: fluxes.into(), sources: sources.into() }
    }

    /// Subtracts `ratio` = Δt / Δx times `amounts`, one per cell, from the variable at `place` of
    /// the face frame of `axis`.
    fn subtract(&mut self, axis: Axis, place: u32, amounts: impl Iterator<Item = f64>) {
        let turned = F::DEFECT != Defect::IgnoresFrame;
        let frame = M::in_frame(if turned { axis } else { Axis::AlongX });
        let variable = frame[CellCount::new(place).to_usize()];
        let mut rows = M::VARIABLES.iter().zip(&mut self.rows);
        let (_, row) =
            rows.find(|(held, _)| **held == variable).expect("the scheme holds every variable");
        let cells = row.len();
        let mut changed = 0;
        for (average, amount) in row.iter_mut().zip(amounts) {
            *average -= amount;
            changed += 1;
        }
        assert_eq!(changed, cells, "every cell changes");
        assert!(row.iter().all(|average| average.is_finite()), "every average stays finite");
    }

    /// One forward-Euler step of length `step` from the states along each active axis.
    fn update(&mut self, step: f64, states: &[(Axis, Box<[State<VARIABLES>]>)]) {
        assert!(step > 0.0, "a step moves time forward");
        let changes: Box<[Change<VARIABLES>]> = states
            .iter()
            .filter(|(axis, _)| F::DEFECT != Defect::SkipsAnAxis || *axis != Axis::AlongY)
            .map(|(axis, along)| self.change(*axis, along))
            .collect();
        assert!(!changes.is_empty(), "the state changes along an axis");
        let grid = self.grid;
        let ratio = |axis: Axis| step * f64::from(grid.along(axis));
        for Change { axis, fluxes, .. } in &changes {
            for (place, slot) in (0_u32..).zip(0..VARIABLES) {
                let along = ratio(*axis);
                self.subtract(*axis, place, fluxes.iter().map(|flux| along * flux[slot]));
            }
        }
        for Change { axis, sources, .. } in &changes {
            if F::DEFECT != Defect::SourceAlongX || *axis == Axis::AlongX {
                let along = ratio(*axis);
                self.subtract(*axis, 1, sources.iter().map(|source| along * source));
            }
        }
    }
}

impl<M: Model<VARIABLES>, F: Flaw, const VARIABLES: usize> BoxScheme for Unsplit<M, F, VARIABLES> {
    type System = M;

    fn new(problem: &BoxProblem<M>) -> Self {
        assert_eq!(M::VARIABLES.len(), VARIABLES, "the scheme holds every variable");
        let courant = problem.courant();
        assert!(courant <= 1.0, "Rusanov's scheme steps at ν ≤ 1");
        let grid = Grid::new(Axis::ALL.map(|axis| problem.cells_along(axis).value()));
        Self {
            rows: from_fn(|place| problem.averages(M::VARIABLES[place]).into()),
            grid,
            boundary: problem.boundary(),
            constant: problem.setting.constant,
            courant,
            time: 0.0,
            steps: 0,
            speeds: [0.0; 3],
            kind: PhantomData,
        }
    }

    fn step_toward(&mut self, time: f64) {
        assert!(time > self.time, "a step is taken toward a later time");
        let states: Box<[(Axis, Box<[State<VARIABLES>]>)]> =
            self.grid.active().iter().map(|axis| (*axis, self.states(*axis))).collect();
        let speeds: Box<[(Axis, f64)]> = states
            .iter()
            .map(|(axis, along)| {
                let speeds: Box<[f64]> = along.iter().map(State::speed).collect();
                (*axis, largest_magnitude(&speeds))
            })
            .collect();
        let first_alone = F::DEFECT == Defect::StepOfTheFirstAxis;
        let judged = if first_alone { &speeds[..1] } else { &speeds };
        let full = judged
            .iter()
            .map(|(axis, speed)| self.courant / (f64::from(self.grid.along(*axis)) * speed))
            .fold(f64::INFINITY, |least, step| if step < least { step } else { least });
        assert!(full.is_finite(), "a sound speed keeps the step finite");
        let remaining = time - self.time;
        let last = remaining <= full;
        self.update(if last { remaining } else { full }, &states);
        self.time = if last { time } else { self.time + full };
        self.steps += 1;
        self.speeds = Axis::ALL.map(|axis| {
            let along = speeds.iter().find(|(active, _)| *active == axis);
            along.map_or(0.0, |(_, speed)| if first_alone { speeds[0].1 } else { *speed })
        });
        if F::DEFECT == Defect::FillsTheFirstCell {
            self.rows[0][0] *= 1.0 + 1.0 / 1_048_576.0;
        }
    }

    fn cell_averages(&self, variable: M::Variable) -> &[f64] {
        self.row(variable)
    }

    fn cells_along(&self, axis: Axis) -> CellCount {
        CellCount::new(self.grid.along(axis))
    }

    fn steps(&self) -> u32 {
        self.steps
    }

    fn time(&self) -> f64 {
        self.time
    }

    fn wave_speed_max(&self, axis: Axis) -> f64 {
        let speed = match axis {
            Axis::AlongX => self.speeds[0],
            Axis::AlongY => self.speeds[1],
            Axis::AlongZ => self.speeds[2],
        };
        assert!(speed.is_finite(), "the bound {speed} is finite");
        assert!(speed >= 0.0, "a magnitude is not negative");
        speed
    }
}
