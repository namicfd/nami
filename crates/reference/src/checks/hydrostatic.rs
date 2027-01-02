//! Rusanov's scheme with hydrostatic reconstruction for the shallow water equations, the positive
//! control of their checks, and bad variants that each break one thing (the M3 plan,
//! `m3-reference-contract`).
//!
//! [`HydrostaticRusanov`] is donor cell with forward Euler, written here from the equations,
//! independently of `kernels`. At a face with the states L and R the bed is b* = max(`b_L`, `b_R`)
//! and the depth of each side h* = h − (b* − b) (Audusse, Bouchut, Bristeau, Klein and Perthame,
//! SIAM J. Sci. Comput. 25, 2004). The flux is Rusanov's between those depths with the cells' own
//! velocities, ½ (F(`U*_L`) + F(`U*_R`)) − ½ s (`U*_R` − `U*_L`) at the speed s = max(|u| + √(gh*))
//! of the two. A cell's normal momentum also gains the source ½gh*² at its high face less that at
//! its low one, each with the cell's own h* there and rounded as the flux rounds it. Each step is ν
//! Δx / max(|ū| + c) of the state it starts from, the last shortened to end exactly at the time
//! asked for. For ν ≤ 1 the depth stays positive (Audusse et al., Proposition 2.2).
//!
//! It works in the face frame: the rows are the depth, the normal and the transverse momentum, and
//! the bed. Each formula is written so that negating the normal velocity and swapping the sides of
//! a face negates every flux but the normal momentum's, bit for bit, as the mirror check needs. One
//! [`Defect`], chosen by a marker type, makes it a bad scheme that one check exists to catch.

use core::marker::PhantomData;

use base::index::CellCount;

use super::euler::square_root;
use super::schemes::cells_along;
use crate::contract::{
    Axis, Boundary, ShallowWaterProblem, ShallowWaterScheme, ShallowWaterVariable,
    largest_magnitude,
};

/// What is wrong with a [`HydrostaticRusanov`] scheme, if anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Defect {
    /// Nothing: the scheme at the problem's Courant number.
    Sound,
    /// Leaves the source out, so that the bed only narrows the faces.
    NoSource,
    /// Leaves the reconstruction out and takes the centred source −g h̄ Δb, with Δb half the
    /// difference of the neighbours' beds.
    CentredSource,
    /// Takes the momentum along x as the normal one along every axis.
    IgnoresFrame,
    /// Gives the bed's source to the momentum along x along every axis, and is otherwise sound.
    /// Over a flat bed the source is 0, so it is right there along y too.
    SourceIgnoresFrame,
    /// Gives the transverse momentum the bed's source times the transverse velocity along y, and is
    /// sound along x. Over a flat bed the source is 0, so it is right there along y too.
    SourceAcrossAlongY,
    /// Keeps the cell's hv at a face where the hydrostatic reconstruction lowers h, and so raises
    /// the transverse velocity there. Over a flat bed h* = h, so it is right there.
    KeepsTransverse,
    /// [`Self::KeepsTransverse`] along y, and sound along x.
    KeepsTransverseAlongY,
    /// Leaves hv as it is in a cell whose two neighbours' beds differ in height.
    StillAcross,
    /// Takes the flux (`U_L` − `U_R`)(½ s + (`u_L` + `u_R`)/8), and no source. Swapping the states
    /// negates it, so its run of the reflected data is its run reflected, bit for bit: it reflects
    /// without negating the normal velocity, which the mirror check must fail. Its update is a
    /// convex combination of neighbouring averages, as the factor lies in [¼ s, ¾ s], so the depth
    /// stays positive. It is conservative but not consistent (F(U, U) = 0).
    ReflectsWithoutNegating,
    /// Takes in cell i the bed of cell min(i, N − 1 − i), which is symmetric, and reports the bed
    /// it was given. So its run from data whose bed was left out of the reflection is its run
    /// reflected, bit for bit, which the mirror check must fail.
    SymmetricBed,
    /// Reports the wave-speed bound max |ū|, without the celerity, and steps correctly.
    SpeedWithoutCelerity,
    /// Steps at twice the problem's Courant number, ν = 0.9 for 0.45, still stable.
    LargeStep,
    /// Updates h and u in place of h and hu, u in the form ∂u/∂t + ∂(½u² + gh)/∂x = 0, which is
    /// that of the equations over a flat bed for smooth solutions.
    VelocityUpdate,
    /// Negates the depth of the first cell after each step.
    NegativeDepth,
    /// Writes a NaN into the depth of the first cell after each step.
    ProducesNan,
    /// Leaves its clock and its water as they are in its sixth step. It counts the step, and
    /// reports the bound of the state it is in. It refuses a seventh step with an assertion, since
    /// a drive ends at the first step that stands still.
    Stalls,
    /// Gives the bed Rusanov's diffusion, which moves it from cell to cell and keeps its total.
    DiffusesBed,
}

/// Chooses the defect of a [`HydrostaticRusanov`] scheme at compile time, since
/// [`ShallowWaterScheme::new`] takes only the problem.
pub(crate) trait Flaw {
    /// The defect.
    const DEFECT: Defect;
}

/// Marks [`Defect::Sound`].
#[derive(Debug)]
pub(crate) struct Sound;

impl Flaw for Sound {
    const DEFECT: Defect = Defect::Sound;
}

/// Marks [`Defect::NoSource`].
#[derive(Debug)]
pub(crate) struct NoSource;

impl Flaw for NoSource {
    const DEFECT: Defect = Defect::NoSource;
}

/// Marks [`Defect::CentredSource`].
#[derive(Debug)]
pub(crate) struct CentredSource;

impl Flaw for CentredSource {
    const DEFECT: Defect = Defect::CentredSource;
}

/// Marks [`Defect::IgnoresFrame`].
#[derive(Debug)]
pub(crate) struct IgnoresFrame;

impl Flaw for IgnoresFrame {
    const DEFECT: Defect = Defect::IgnoresFrame;
}

/// Marks [`Defect::SourceIgnoresFrame`].
#[derive(Debug)]
pub(crate) struct SourceIgnoresFrame;

impl Flaw for SourceIgnoresFrame {
    const DEFECT: Defect = Defect::SourceIgnoresFrame;
}

/// Marks [`Defect::SourceAcrossAlongY`].
#[derive(Debug)]
pub(crate) struct SourceAcrossAlongY;

impl Flaw for SourceAcrossAlongY {
    const DEFECT: Defect = Defect::SourceAcrossAlongY;
}

/// Marks [`Defect::KeepsTransverse`].
#[derive(Debug)]
pub(crate) struct KeepsTransverse;

impl Flaw for KeepsTransverse {
    const DEFECT: Defect = Defect::KeepsTransverse;
}

/// Marks [`Defect::KeepsTransverseAlongY`].
#[derive(Debug)]
pub(crate) struct KeepsTransverseAlongY;

impl Flaw for KeepsTransverseAlongY {
    const DEFECT: Defect = Defect::KeepsTransverseAlongY;
}

/// Marks [`Defect::StillAcross`].
#[derive(Debug)]
pub(crate) struct StillAcross;

impl Flaw for StillAcross {
    const DEFECT: Defect = Defect::StillAcross;
}

/// Marks [`Defect::ReflectsWithoutNegating`].
#[derive(Debug)]
pub(crate) struct ReflectsWithoutNegating;

impl Flaw for ReflectsWithoutNegating {
    const DEFECT: Defect = Defect::ReflectsWithoutNegating;
}

/// Marks [`Defect::SymmetricBed`].
#[derive(Debug)]
pub(crate) struct SymmetricBed;

impl Flaw for SymmetricBed {
    const DEFECT: Defect = Defect::SymmetricBed;
}

/// Marks [`Defect::SpeedWithoutCelerity`].
#[derive(Debug)]
pub(crate) struct SpeedWithoutCelerity;

impl Flaw for SpeedWithoutCelerity {
    const DEFECT: Defect = Defect::SpeedWithoutCelerity;
}

/// Marks [`Defect::LargeStep`].
#[derive(Debug)]
pub(crate) struct LargeStep;

impl Flaw for LargeStep {
    const DEFECT: Defect = Defect::LargeStep;
}

/// Marks [`Defect::VelocityUpdate`].
#[derive(Debug)]
pub(crate) struct VelocityUpdate;

impl Flaw for VelocityUpdate {
    const DEFECT: Defect = Defect::VelocityUpdate;
}

/// Marks [`Defect::NegativeDepth`].
#[derive(Debug)]
pub(crate) struct NegativeDepth;

impl Flaw for NegativeDepth {
    const DEFECT: Defect = Defect::NegativeDepth;
}

/// Marks [`Defect::ProducesNan`].
#[derive(Debug)]
pub(crate) struct ProducesNan;

impl Flaw for ProducesNan {
    const DEFECT: Defect = Defect::ProducesNan;
}

/// Marks [`Defect::Stalls`].
#[derive(Debug)]
pub(crate) struct Stalls;

impl Flaw for Stalls {
    const DEFECT: Defect = Defect::Stalls;
}

/// Marks [`Defect::DiffusesBed`].
#[derive(Debug)]
pub(crate) struct DiffusesBed;

impl Flaw for DiffusesBed {
    const DEFECT: Defect = Defect::DiffusesBed;
}

/// One state in the face frame: a cell's, or one side of a face.
#[derive(Clone, Copy, Debug)]
struct State {
    /// The averages h, hu, hv and b, with u the normal velocity.
    conserved: [f64; 4],
    /// The normal velocity u.
    normal: f64,
    /// The pressure ½gh².
    pressure: f64,
    /// The celerity c = √(gh).
    celerity: f64,
}

impl State {
    /// The state with the depth h, the velocity (u, v) and the bed b, in the order (h, u, v, b),
    /// asserting h > 0.
    fn moving([depth, normal, transverse, bed]: [f64; 4], gravity: f64) -> Self {
        assert!(depth > 0.0, "the scheme steps from positive depths, not {depth}");
        assert!(gravity > 0.0, "g is positive");
        assert!(normal.is_finite(), "the velocity {normal} is finite");
        Self {
            conserved: [depth, depth * normal, depth * transverse, bed],
            normal,
            pressure: 0.5 * gravity * depth * depth,
            celerity: square_root(gravity * depth),
        }
    }

    /// The signal speed |u| + c.
    fn speed(&self) -> f64 {
        let speed = self.normal.abs() + self.celerity;
        assert!(speed.is_finite(), "the speed {speed} is finite");
        assert!(speed > 0.0, "an admissible state has a celerity");
        speed
    }

    /// The physical flux (hu, hu² + ½gh², huv, 0).
    fn flux(&self) -> [f64; 4] {
        let [_, mass, transverse, _] = self.conserved;
        let flux = [mass, mass * self.normal + self.pressure, self.normal * transverse, 0.0];
        assert!(self.pressure > 0.0, "a state has a positive pressure");
        assert!(flux.iter().all(|part| part.is_finite()), "the flux is finite");
        flux
    }
}

/// The bed of [`Defect::SymmetricBed`]: that of cell min(i, N − 1 − i) of `bed` in cell i.
fn symmetric(bed: &[f64]) -> Box<[f64]> {
    let cells = bed.len();
    assert!(cells > 0, "a bed has at least one cell");
    let low_half = |cell: usize| 2 * cell < cells;
    let both = bed.iter().zip(bed.iter().rev()).enumerate();
    let halves: Box<[f64]> =
        both.map(|(cell, (own, mirrored))| if low_half(cell) { *own } else { *mirrored }).collect();
    assert_eq!(halves.len(), cells, "one height per cell");
    assert!(halves.iter().eq(halves.iter().rev()), "the bed is its own mirror image");
    halves
}

/// The two states beside a face.
#[derive(Clone, Copy, Debug)]
struct Face {
    /// The state on the left.
    left: State,
    /// The state on the right.
    right: State,
}

impl Face {
    /// The larger |u| + c of the two states.
    fn speed(&self) -> f64 {
        let speed = largest_magnitude(&[self.left.speed(), self.right.speed()]);
        assert!(speed >= self.left.speed(), "a maximum is not below what it is taken over");
        assert!(speed > 0.0, "an admissible state has a celerity");
        speed
    }

    /// Rusanov's flux, ½ (F(`U_L`) + F(`U_R`)) − ½ s (`U_R` − `U_L`).
    fn rusanov_flux(&self) -> [f64; 4] {
        let half_speed = 0.5 * self.speed();
        assert!(half_speed > 0.0, "the flux dissipates");
        let (before, after) = (self.left.flux(), self.right.flux());
        let flux = [0, 1, 2, 3].map(|part| {
            let jump = self.right.conserved[part] - self.left.conserved[part];
            f64::midpoint(before[part], after[part]) - half_speed * jump
        });
        assert!(flux.iter().all(|part| part.is_finite()), "the flux is finite");
        flux
    }

    /// The flux of [`Defect::ReflectsWithoutNegating`], which leaves the bed where it is.
    fn antisymmetric_flux(&self) -> [f64; 4] {
        let half_speed = 0.5 * self.speed();
        let factor = half_speed + 0.125 * (self.left.normal + self.right.normal);
        assert!(factor > 0.0, "|u| < s, so the factor is at least ¼ s");
        assert!(factor < 2.0 * half_speed, "and at most ¾ s, so the update is convex");
        let jump = |part: usize| self.left.conserved[part] - self.right.conserved[part];
        [jump(0) * factor, jump(1) * factor, jump(2) * factor, 0.0]
    }

    /// The flux of [`Defect::VelocityUpdate`]: Rusanov's, but for u in place of hu, whose physical
    /// flux is ½u² + gh.
    fn velocity_flux(&self) -> [f64; 4] {
        let head =
            |state: &State| 0.5 * state.normal * state.normal + state.celerity * state.celerity;
        let half_speed = 0.5 * self.speed();
        let mut flux = self.rusanov_flux();
        let jump = self.right.normal - self.left.normal;
        flux[1] = f64::midpoint(head(&self.left), head(&self.right)) - half_speed * jump;
        assert!(half_speed > 0.0, "the flux dissipates");
        assert!(flux[1].is_finite(), "the flux of u is finite");
        flux
    }
}

/// Rusanov's scheme with hydrostatic reconstruction, with the defect `F`.
#[derive(Debug)]
pub(crate) struct HydrostaticRusanov<F> {
    /// The averages of the four variables in the face frame, with one ghost cell at each end.
    padded: [Box<[f64]>; 4],
    /// The bed that the problem gave, without ghost cells.
    bed: Box<[f64]>,
    /// The variable that each row holds.
    frame: [ShallowWaterVariable; 4],
    /// The boundary at both ends.
    boundary: Boundary,
    /// The gravitational acceleration g.
    gravity: f64,
    /// The Courant number the scheme steps at.
    courant: f64,
    /// The axis the row lies along.
    axis: Axis,
    /// The time reached.
    time: f64,
    /// The steps taken.
    steps: u32,
    /// The wave-speed bound of the last step.
    wave_speed: f64,
    /// The defect.
    flaw: PhantomData<F>,
}

impl<F: Flaw> ShallowWaterScheme for HydrostaticRusanov<F> {
    fn new(problem: &ShallowWaterProblem<'_>) -> Self {
        let turned = F::DEFECT != Defect::IgnoresFrame;
        let axis = if turned { problem.axis() } else { Axis::AlongX };
        let frame = ShallowWaterVariable::in_frame(axis);
        let cells = problem.cells().to_usize();
        let mut padded = frame.map(|variable| {
            let mut row = vec![0.0; cells + 2];
            row[1..=cells].copy_from_slice(problem.initial().averages(variable));
            row.into_boxed_slice()
        });
        let bed: Box<[f64]> = problem.initial().averages(ShallowWaterVariable::Bed).into();
        if F::DEFECT == Defect::SymmetricBed {
            padded[3][1..=cells].copy_from_slice(&symmetric(&bed));
        }
        let factor = if F::DEFECT == Defect::LargeStep { 2.0 } else { 1.0 };
        let courant = factor * problem.courant();
        assert!(courant <= 1.0, "Rusanov's scheme is stable for ν ≤ 1");
        assert!(cells >= 3, "a row reads three cells per update");
        Self {
            padded,
            bed,
            frame,
            boundary: problem.boundary(),
            gravity: problem.gravity(),
            courant,
            axis: problem.axis(),
            time: 0.0,
            steps: 0,
            wave_speed: 0.0,
            flaw: PhantomData,
        }
    }

    fn step_toward(&mut self, time: f64) {
        assert!(time > self.time, "a step is taken toward a later time");
        for row in &mut self.padded {
            self.boundary.fill_ghosts(row, CellCount::new(1));
        }
        let states: Box<[State]> = (0..self.padded[0].len())
            .map(|cell| {
                let [depth, normal, transverse, bed] = self.padded.each_ref().map(|row| row[cell]);
                State::moving([depth, normal / depth, transverse / depth, bed], self.gravity)
            })
            .collect();
        let speeds: Box<[f64]> = states.iter().map(State::speed).collect();
        let speed = largest_magnitude(&speeds);
        assert!(speed > 0.0, "water has a celerity, so its step is finite");
        if F::DEFECT == Defect::Stalls && self.steps >= 5 {
            // Driven on, it would stand still for `super::steps::STEP_LIMIT` steps.
            assert_eq!(self.steps, 5, "a drive ends at the first step that stands still");
            self.steps += 1;
            self.wave_speed = speed;
            return;
        }
        let cells = f64::from(u32::try_from(states.len() - 2).expect("cells fit in u32"));
        let full = self.courant / (cells * speed);
        let remaining = time - self.time;
        let last = remaining <= full;
        let step = if last { remaining } else { full };
        self.update(&states, step * cells);
        self.time = if last { time } else { self.time + step };
        assert!(self.time <= time, "a step does not pass the time asked for");
        self.steps += 1;
        self.wave_speed = if F::DEFECT == Defect::SpeedWithoutCelerity {
            let normal: Box<[f64]> = states.iter().map(|state| state.normal).collect();
            largest_magnitude(&normal)
        } else {
            speed
        };
        if F::DEFECT == Defect::NegativeDepth {
            self.padded[0][1] = -self.padded[0][1];
        }
        if F::DEFECT == Defect::ProducesNan {
            self.padded[0][1] = f64::NAN;
        }
    }

    fn cell_averages(&self, variable: ShallowWaterVariable) -> &[f64] {
        if F::DEFECT == Defect::SymmetricBed && variable == ShallowWaterVariable::Bed {
            return &self.bed;
        }
        let found = self.frame.iter().zip(&self.padded).find(|(held, _)| **held == variable);
        let (_, row) = found.expect("the frame holds every variable");
        assert!(row.len() >= 5, "a row holds three cells and two ghosts");
        assert_eq!(row.len(), self.padded[0].len(), "every variable has the same cells");
        &row[1..row.len() - 1]
    }

    fn cells_along(&self, axis: Axis) -> CellCount {
        cells_along(self.cell_averages(ShallowWaterVariable::Depth), self.axis, axis)
    }

    fn steps(&self) -> u32 {
        self.steps
    }

    fn time(&self) -> f64 {
        self.time
    }

    fn wave_speed_max(&self) -> f64 {
        self.wave_speed
    }
}

impl<F: Flaw> HydrostaticRusanov<F> {
    /// The face between the cells `left` and `right`: the states after the hydrostatic
    /// reconstruction, or the cells' own for the defects without one.
    fn face(&self, left: &State, right: &State) -> Face {
        if matches!(F::DEFECT, Defect::CentredSource | Defect::ReflectsWithoutNegating) {
            return Face { left: *left, right: *right };
        }
        let ([.., left_bed], [.., right_bed]) = (left.conserved, right.conserved);
        let bed = if left_bed > right_bed { left_bed } else { right_bed };
        assert!(bed >= left_bed, "b* is not below the bed on the left");
        assert!(bed >= right_bed, "b* is not below the bed on the right");
        let keeps = F::DEFECT == Defect::KeepsTransverse
            || (F::DEFECT == Defect::KeepsTransverseAlongY && self.axis == Axis::AlongY);
        let [before, after] = [left, right].map(|cell| {
            let [depth, _, transverse, own] = cell.conserved;
            let velocity = transverse / depth;
            let lowered = depth - (bed - own);
            let mut side = State::moving([lowered, cell.normal, velocity, bed], self.gravity);
            if keeps {
                side.conserved[2] = transverse;
            }
            side
        });
        Face { left: before, right: after }
    }

    /// The flux through `face` between the cells whose beds differ by `rise`, the right one's less
    /// the left one's.
    fn flux(face: &Face, rise: f64) -> [f64; 4] {
        let mut flux = match F::DEFECT {
            Defect::ReflectsWithoutNegating => face.antisymmetric_flux(),
            Defect::VelocityUpdate => face.velocity_flux(),
            Defect::Sound
            | Defect::NoSource
            | Defect::CentredSource
            | Defect::IgnoresFrame
            | Defect::SourceIgnoresFrame
            | Defect::SourceAcrossAlongY
            | Defect::KeepsTransverse
            | Defect::KeepsTransverseAlongY
            | Defect::StillAcross
            | Defect::SymmetricBed
            | Defect::SpeedWithoutCelerity
            | Defect::LargeStep
            | Defect::NegativeDepth
            | Defect::ProducesNan
            | Defect::Stalls
            | Defect::DiffusesBed => face.rusanov_flux(),
        };
        assert!(rise.is_finite(), "the beds are finite");
        flux[3] = if F::DEFECT == Defect::DiffusesBed { -0.5 * face.speed() * rise } else { 0.0 };
        assert!(flux.iter().all(|part| part.is_finite()), "the flux is finite");
        flux
    }

    /// The source of the normal momentum in the cell between the faces `low` and `high`, in units
    /// of a flux difference, with `rise` the bed above the high neighbour less that above the low
    /// one.
    fn source(&self, low: &Face, high: &Face, rise: f64) -> f64 {
        let source = match F::DEFECT {
            Defect::NoSource | Defect::ReflectsWithoutNegating | Defect::VelocityUpdate => 0.0,
            Defect::CentredSource => {
                let [depth, ..] = low.right.conserved;
                -self.gravity * depth * (0.5 * rise)
            }
            Defect::Sound
            | Defect::IgnoresFrame
            | Defect::SourceIgnoresFrame
            | Defect::SourceAcrossAlongY
            | Defect::KeepsTransverse
            | Defect::KeepsTransverseAlongY
            | Defect::StillAcross
            | Defect::SymmetricBed
            | Defect::SpeedWithoutCelerity
            | Defect::LargeStep
            | Defect::NegativeDepth
            | Defect::ProducesNan
            | Defect::Stalls
            | Defect::DiffusesBed => high.left.pressure - low.right.pressure,
        };
        assert!(self.gravity > 0.0, "g is positive");
        assert!(source.is_finite(), "the source is finite");
        source
    }

    /// One forward-Euler step in flux-difference form from `states`, the ghost cells included, with
    /// `ratio` = Δt / Δx.
    fn update(&mut self, states: &[State], ratio: f64) {
        assert!(ratio > 0.0, "a step moves time forward");
        assert_eq!(states.len(), self.padded[0].len(), "every cell has a state");
        let height = |cell: usize| states[cell].conserved[3];
        let faces: Box<[Face]> =
            states.iter().zip(&states[1..]).map(|(left, right)| self.face(left, right)).collect();
        assert_eq!(faces.len(), states.len() - 1, "one face between each two cells");
        let fluxes: Box<[[f64; 4]]> = faces
            .iter()
            .enumerate()
            .map(|(left, face)| Self::flux(face, height(left + 1) - height(left)))
            .collect();
        for cell in 1..states.len() - 1 {
            let (low, high) = (&fluxes[cell - 1], &fluxes[cell]);
            let mut change = [0, 1, 2, 3].map(|part| high[part] - low[part]);
            let rise = height(cell + 1) - height(cell - 1);
            // The row of the momentum that the source moves: the normal one's, or the transverse
            // one's, which is that along x, for a run along y that ignores the frame.
            let ignores = F::DEFECT == Defect::SourceIgnoresFrame && self.axis == Axis::AlongY;
            let source = self.source(&faces[cell - 1], &faces[cell], rise);
            change[if ignores { 2 } else { 1 }] -= source;
            if F::DEFECT == Defect::SourceAcrossAlongY && self.axis == Axis::AlongY {
                let [depth, _, transverse, _] = states[cell].conserved;
                change[2] -= source * (transverse / depth);
            }
            if F::DEFECT == Defect::StillAcross && rise != 0.0 {
                change[2] = 0.0;
            }
            if F::DEFECT == Defect::VelocityUpdate {
                let depth = states[cell].conserved[0] - ratio * change[0];
                self.padded[1][cell] = depth * (states[cell].normal - ratio * change[1]);
                change[1] = 0.0;
            }
            for (row, part) in self.padded.iter_mut().zip(change) {
                row[cell] -= ratio * part;
            }
        }
    }
}
