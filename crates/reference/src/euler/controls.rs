//! The donor-cell controls of the Euler checks against the exact solution, positive ones and ones
//! with wrong ghost cells or twice the dissipation, written in `reference` independently of
//! `kernels` (the M2 plan, `m2-reference-riemann` and `m2-reference-smooth`).
//!
//! A control is an [`Update`] in a [`Stepping`], which steps at ν Δx / max(|ū| + c) of the averages
//! at the start of each step, the last shortened to end exactly at the time asked for. The PLM
//! controls (`super::plm`) are updates of their own. [`DonorCell`] is donor cell with forward
//! Euler, with one of four fluxes, each a [`Flux`] marker, written here from the plan's Numerics:
//!
//! - [`Llf`]: ½ (F(`U_L`) + F(`U_R`)) − ½ s (`U_R` − `U_L`), s = max(|λ⁻|, |λ⁺|);
//! - [`Hlle`]: (b⁺ F(`U_L`) − b⁻ F(`U_R`) + b⁺ b⁻ (`U_R` − `U_L`)) / (b⁺ − b⁻), with b⁻ = min(0,
//!   λ⁻) and b⁺ = max(0, λ⁺);
//! - [`Hllc`] (Toro, Spruce and Speares 1994) with the contact speed S* of Batten et al. (1997)
//!   between `S_L` = λ⁻ and `S_R` = λ⁺;
//! - [`Godunov`]: F of the exact solution at ξ = 0.
//!
//! λ⁻ and λ⁺ are the bounds of Guermond and Popov (2016), widened to hold both states' ranges
//! ([`FanBounds`]). Every flux is written symmetric under the reflection of a face, (left, right,
//! u) → (right, left, −u), bit for bit, as the mirror check needs. An [`Ends`] marker makes the
//! ghost cells at one face those of another boundary, which the outflow check exists to catch.
//! [`DoubleDissipation`] gives a flux twice the dissipation of its modified equation on a contact,
//! which the order-1 error ceilings exist to catch. [`StillAcross`] is an update that leaves the
//! transverse momenta as they were, which the checks on the shear wave exist to catch.

use core::marker::PhantomData;

use base::index::CellCount;

use super::RiemannSolver;
use super::exact::{GAMMA, Riemann, Solution, State, larger, rarefaction_pressure_of, smaller};
use crate::checks::euler::square_root;
use crate::checks::schemes::cells_along;
use crate::contract::{
    Axis, Boundary, EulerProblem, EulerScheme, EulerVariable, largest_magnitude,
};

/// The two states at a face.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Face {
    /// The state on the face's left.
    pub(crate) left: State,
    /// The state on the face's right.
    pub(crate) right: State,
}

/// Bounds on every wave of the fan at a face, which also hold each state's range [u − c, u + c].
#[derive(Clone, Copy, Debug)]
pub(crate) struct FanBounds {
    /// The lower one, min(`u_L` − `c_L` √(1 + (6/7) (p̂ − `p_L`)₊/`p_L`), `u_R` − `c_R`).
    pub(crate) lower: f64,
    /// The upper one, max(`u_R` + `c_R` √(1 + (6/7) (p̂ − `p_R`)₊/`p_R`), `u_L` + `c_L`).
    pub(crate) upper: f64,
}

impl Face {
    /// The mean normal velocity of the two states, u where it is uniform.
    fn normal(&self) -> f64 {
        let normal = f64::midpoint(self.left.velocity[0], self.right.velocity[0]);
        assert!(normal.is_finite(), "the velocity {normal} is finite");
        normal
    }

    /// The bounds of the fan, with p̂ the pressure between two rarefactions.
    pub(crate) fn bounds(&self) -> FanBounds {
        let sounds = [self.left.sound(), self.right.sound()];
        let guess = rarefaction_pressure_of(self.left, self.right, sounds);
        let spread = |state: State, sound: f64| {
            let excess = larger(guess - state.pressure, 0.0) / state.pressure;
            sound * square_root(1.0 + 6.0 / 7.0 * excess)
        };
        let [sound_left, sound_right] = sounds;
        let ([normal_left, ..], [normal_right, ..]) = (self.left.velocity, self.right.velocity);
        let lower =
            smaller(normal_left - spread(self.left, sound_left), normal_right - sound_right);
        let upper =
            larger(normal_right + spread(self.right, sound_right), normal_left + sound_left);
        assert!(lower < upper, "a gas has a sound speed");
        assert!((upper - lower).is_finite(), "the bounds are finite");
        FanBounds { lower, upper }
    }
}

/// `first` · `left` + `second` · `right` + `third` · (`jump`), the form of a flux that combines
/// those of the two states with the jump of the conserved variables.
fn combine(face: &Face, [first, second, third]: [f64; 3]) -> [f64; 5] {
    let (before, after) = (face.left.conserved(), face.right.conserved());
    let (flux_left, flux_right) = (face.left.flux_of(before), face.right.flux_of(after));
    let mut flux = [0.0; 5];
    for part in 0..5 {
        let physical = first * flux_left[part] + second * flux_right[part];
        flux[part] = physical + third * (after[part] - before[part]);
    }
    assert!(first >= 0.0, "the left state's flux has the weight {first}, not negative");
    assert!(second >= 0.0, "the right state's flux has the weight {second}, not negative");
    assert!(third <= 0.0, "a flux dissipates");
    assert!(flux.iter().all(|part| part.is_finite()), "the flux of admissible states is finite");
    flux
}

/// A numerical flux, chosen at compile time.
pub(crate) trait Flux {
    /// The ratio of specific heats γ of the gas whose flux it is.
    const GAMMA: f64 = GAMMA;

    /// The flux at `face`.
    fn flux(face: &Face) -> [f64; 5];

    /// The flux at `face` in a stage of `ratio` = Δt / Δx, which only [`DoubleDissipation`] reads.
    fn flux_in_step(face: &Face, ratio: f64) -> [f64; 5] {
        assert!(ratio > 0.0, "a step moves time forward");
        Self::flux(face)
    }
}

/// A flux that an Euler row can declare, by its Riemann solver.
pub(crate) trait Solver: Flux {
    /// The Riemann solver.
    const SOLVER: RiemannSolver;

    /// The dissipation D of the flux on a contact: where u and p are uniform the flux is
    /// ½ (F(`U_L`) + F(`U_R`)) − ½ D (`U_R` − `U_L`).
    fn contact_dissipation(face: &Face) -> f64;
}

/// Marks local Lax–Friedrichs.
#[derive(Debug)]
pub(crate) struct Llf;

impl Flux for Llf {
    fn flux(face: &Face) -> [f64; 5] {
        let FanBounds { lower, upper } = face.bounds();
        let speed = larger(lower.abs(), upper.abs());
        assert!(speed > 0.0, "a gas has a sound speed");
        combine(face, [0.5, 0.5, -0.5 * speed])
    }
}

impl Solver for Llf {
    const SOLVER: RiemannSolver = RiemannSolver::Llf;

    fn contact_dissipation(face: &Face) -> f64 {
        let FanBounds { lower, upper } = face.bounds();
        let speed = larger(lower.abs(), upper.abs());
        assert!(speed > face.normal().abs(), "LLF dissipates more than upwind does");
        speed
    }
}

/// Marks HLLE.
#[derive(Debug)]
pub(crate) struct Hlle;

impl Flux for Hlle {
    fn flux(face: &Face) -> [f64; 5] {
        let bounds = face.bounds();
        let (lower, upper) = (smaller(0.0, bounds.lower), larger(0.0, bounds.upper));
        let width = upper - lower;
        assert!(width > 0.0, "the bounds hold a sound speed on some side of 0");
        combine(face, [upper / width, -lower / width, upper * lower / width])
    }
}

impl Solver for Hlle {
    const SOLVER: RiemannSolver = RiemannSolver::Hlle;

    /// It is ((b⁺ + b⁻) u − 2 b⁺ b⁻)/(b⁺ − b⁻), from the flux with F(`U_R`) − F(`U_L`) =
    /// u (`U_R` − `U_L`).
    fn contact_dissipation(face: &Face) -> f64 {
        let bounds = face.bounds();
        let (lower, upper) = (smaller(0.0, bounds.lower), larger(0.0, bounds.upper));
        assert!(lower < upper, "the bounds hold a sound speed on some side of 0");
        let dissipation =
            ((upper + lower) * face.normal() - 2.0 * (upper * lower)) / (upper - lower);
        assert!(dissipation > 0.0, "HLLE dissipates on a contact that moves");
        dissipation
    }
}

/// Marks HLLC.
#[derive(Debug)]
pub(crate) struct Hllc;

/// The speeds of HLLC's outer wave on one side, `S_K`, and of its contact, S*.
#[derive(Clone, Copy, Debug)]
struct StarSpeeds {
    /// The outer wave's speed `S_K`.
    outer: f64,
    /// The contact's speed S*.
    contact: f64,
}

/// HLLC's flux in the star state of `state`, `F_K` + `S_K` (`U*_K` − `U_K`).
fn star_flux(state: State, speeds: StarSpeeds) -> [f64; 5] {
    let StarSpeeds { outer, contact } = speeds;
    let State { density, velocity: [normal, second, third], pressure } = state;
    let (conserved, physical) = (state.conserved(), state.flux());
    let mass = density * (outer - normal);
    let star_density = mass / (outer - contact);
    assert!(star_density > 0.0, "HLLC's star density {star_density} is positive");
    let work = (contact - normal) * (contact + pressure / mass);
    let star = [1.0, contact, second, third, conserved[4] / density + work];
    let flux = [0, 1, 2, 3, 4]
        .map(|part| physical[part] + outer * (star_density * star[part] - conserved[part]));
    assert!(flux.iter().all(|part| part.is_finite()), "the flux of admissible states is finite");
    flux
}

impl Flux for Hllc {
    /// At S* = 0 the two star fluxes are equal but for rounding, and the flux is their mean, which
    /// is symmetric under the reflection of the face.
    fn flux(face: &Face) -> [f64; 5] {
        let Face { left, right } = *face;
        let FanBounds { lower, upper } = face.bounds();
        if lower >= 0.0 {
            return left.flux();
        }
        if upper <= 0.0 {
            return right.flux();
        }
        let ([normal_left, ..], [normal_right, ..]) = (left.velocity, right.velocity);
        let mass_left = left.density * (lower - normal_left);
        let mass_right = right.density * (upper - normal_right);
        assert!(mass_left < 0.0, "the left wave runs into the left gas");
        assert!(mass_right > 0.0, "the right wave runs into the right gas");
        let push = mass_left * normal_left - mass_right * normal_right;
        let contact = (right.pressure - left.pressure + push) / (mass_left - mass_right);
        assert!(lower <= contact, "S* = {contact} is at least S_L = {lower}");
        assert!(contact <= upper, "S* = {contact} is at most S_R = {upper}");
        let from_left = || star_flux(left, StarSpeeds { outer: lower, contact });
        let from_right = || star_flux(right, StarSpeeds { outer: upper, contact });
        if contact > 0.0 {
            from_left()
        } else if contact < 0.0 {
            from_right()
        } else {
            let (one, other) = (from_left(), from_right());
            [0, 1, 2, 3, 4].map(|part| f64::midpoint(one[part], other[part]))
        }
    }
}

impl Solver for Hllc {
    const SOLVER: RiemannSolver = RiemannSolver::Hllc;

    /// The upwind flux's |u|.
    fn contact_dissipation(face: &Face) -> f64 {
        let speed = face.normal().abs();
        let FanBounds { lower, upper } = face.bounds();
        assert!(speed <= larger(lower.abs(), upper.abs()), "the contact lies inside the fan");
        speed
    }
}

/// Marks the flux `F` with twice the dissipation of its modified equation on a contact.
///
/// Donor cell with forward Euler there obeys `U_t` + u `U_x` = Δx ∂x(β `U_x`), β = ½ (D − λ u²)
/// with λ = Δt / Δx (`crate::thresholds::EULER_ENTROPY_ERROR_COEFFICIENT_LLF`). Taking β
/// (`U_R` − `U_L`) more from the flux doubles it.
#[derive(Debug)]
pub(crate) struct DoubleDissipation<F> {
    /// The flux whose dissipation is doubled.
    flux: PhantomData<F>,
}

impl<F: Solver> Flux for DoubleDissipation<F> {
    fn flux(face: &Face) -> [f64; 5] {
        F::flux(face)
    }

    fn flux_in_step(face: &Face, ratio: f64) -> [f64; 5] {
        assert!(ratio > 0.0, "a step moves time forward");
        let normal = face.normal();
        let added = 0.5 * (F::contact_dissipation(face) - ratio * (normal * normal));
        assert!(added > 0.0, "a stable scheme dissipates");
        let (before, after) = (face.left.conserved(), face.right.conserved());
        let flux = F::flux(face);
        let doubled = [0, 1, 2, 3, 4].map(|part| flux[part] - added * (after[part] - before[part]));
        assert!(doubled.iter().all(|part| part.is_finite()), "a finite flux stays finite");
        doubled
    }
}

/// Marks Godunov's flux from the exact solution.
#[derive(Debug)]
pub(crate) struct Godunov;

impl Flux for Godunov {
    fn flux(face: &Face) -> [f64; 5] {
        let Face { left, right } = *face;
        let solution = Solution::new(Riemann { left, right, origin: 0.0 });
        let flux = solution.sample(0.0).flux();
        assert!(flux.iter().all(|part| part.is_finite()), "the exact flux is finite");
        flux
    }
}

/// One of the two faces at the ends of the domain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// The face at x = 0.
    Low,
    /// The face at x = 1.
    High,
}

/// What the ghost cells hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ghosts {
    /// What the problem's boundary asks for, at both faces.
    AsDeclared,
    /// At one face, the interior cell next to it with its normal velocity negated, as a wall
    /// reflects.
    Reflecting(End),
    /// At one face, the cell at the other end of the row, as a periodic boundary wraps.
    Periodic(End),
}

/// Chooses the ghost cells at compile time, since [`EulerScheme::new`] takes only the problem.
pub(crate) trait Ends {
    /// The ghost cells.
    const GHOSTS: Ghosts;
}

/// Marks [`Ghosts::AsDeclared`].
#[derive(Debug)]
pub(crate) struct AsDeclared;

impl Ends for AsDeclared {
    const GHOSTS: Ghosts = Ghosts::AsDeclared;
}

/// Marks a wall at x = 0.
#[derive(Debug)]
pub(crate) struct ReflectingLow;

impl Ends for ReflectingLow {
    const GHOSTS: Ghosts = Ghosts::Reflecting(End::Low);
}

/// Marks a wall at x = 1.
#[derive(Debug)]
pub(crate) struct ReflectingHigh;

impl Ends for ReflectingHigh {
    const GHOSTS: Ghosts = Ghosts::Reflecting(End::High);
}

/// Marks a wrap at x = 0.
#[derive(Debug)]
pub(crate) struct PeriodicLow;

impl Ends for PeriodicLow {
    const GHOSTS: Ghosts = Ghosts::Periodic(End::Low);
}

/// Marks a wrap at x = 1.
#[derive(Debug)]
pub(crate) struct PeriodicHigh;

impl Ends for PeriodicHigh {
    const GHOSTS: Ghosts = Ghosts::Periodic(End::High);
}

/// The averages of the five variables in the face frame of a problem, with ghost cells at both
/// ends.
#[derive(Clone, Debug)]
pub(crate) struct Rows {
    /// The averages, one row per variable.
    pub(crate) padded: [Box<[f64]>; 5],
    /// The ghost cells at each end.
    ghosts: CellCount,
    /// The boundary at both ends.
    boundary: Boundary,
}

impl Rows {
    /// The initial averages of `problem` with `ghosts` ghost cells at each end, not yet filled.
    fn new(problem: &EulerProblem<'_>, ghosts: CellCount) -> Self {
        assert!(ghosts.value() >= 1, "a face reads a cell on each side");
        assert!(problem.cells().value() >= 3, "a row has at least three cells");
        let padded = EulerVariable::in_frame(problem.axis()).map(|variable| {
            let mut row = vec![0.0; problem.cells().to_usize() + 2 * ghosts.to_usize()];
            let interior = ghosts.to_usize()..ghosts.to_usize() + problem.cells().to_usize();
            row[interior].copy_from_slice(problem.initial().averages(variable));
            row.into_boxed_slice()
        });
        Self { padded, ghosts, boundary: problem.boundary() }
    }

    /// Fills the ghost cells of every row as the problem's boundary asks.
    pub(crate) fn fill_ghosts(&mut self) {
        assert!(self.ghosts.value() >= 1, "a row has ghost cells to fill");
        assert!(self.padded.iter().all(|row| row.len() >= 5), "three cells and two ghosts");
        for row in &mut self.padded {
            self.boundary.fill_ghosts(row, self.ghosts);
        }
    }

    /// The states of every cell, the ghost cells included, of a gas of the ratio of specific heats
    /// `gamma`.
    pub(crate) fn states(&self, gamma: f64) -> Box<[State]> {
        assert!(gamma > 1.0, "a gas has γ > 1, not {gamma}");
        let states: Box<[State]> = (0..self.padded[0].len())
            .map(|cell| State::of_gas(self.padded.each_ref().map(|row| row[cell]), gamma))
            .collect();
        assert_eq!(states.len(), self.padded[0].len(), "every cell and ghost has a state");
        states
    }

    /// The cells of `row`, one of the five, without its ghost cells.
    fn interior<'row>(&self, row: &'row [f64]) -> &'row [f64] {
        assert_eq!(row.len(), self.padded[0].len(), "every variable has the same cells");
        &row[self.ghosts.to_usize()..row.len() - self.ghosts.to_usize()]
    }

    /// The forward-Euler update in flux-difference form with `ratio` = Δt / Δx and `fluxes`, one
    /// per face from the low end's to the high one's.
    pub(crate) fn update(&mut self, fluxes: &[[f64; 5]], ratio: f64) {
        assert!(ratio > 0.0, "a step moves time forward");
        let first = self.ghosts.to_usize();
        assert_eq!(fluxes.len() + 2 * first, self.padded[0].len() + 1, "each face has one flux");
        for (variable, row) in self.padded.iter_mut().enumerate() {
            for (cell, faces) in fluxes.windows(2).enumerate() {
                row[first + cell] -= ratio * (faces[1][variable] - faces[0][variable]);
            }
        }
    }
}

/// How a scheme advances its averages by one step, chosen at compile time.
pub(crate) trait Update {
    /// The ghost cells it reads at each end.
    const GHOSTS: u32;
    /// The ratio of specific heats γ of the gas it takes the averages for.
    const GAMMA: f64;
    /// One step of `ratio` = Δt / Δx.
    fn step(rows: &mut Rows, ratio: f64);
}

/// The update `U` as a scheme of Euler's contract.
#[derive(Debug)]
pub(crate) struct Stepping<U> {
    /// The averages in the face frame.
    rows: Rows,
    /// The Courant number ν.
    courant: f64,
    /// The axis the row lies along.
    axis: Axis,
    /// The time reached.
    time: f64,
    /// The steps taken.
    steps: u32,
    /// The wave-speed bound of the last step.
    wave_speed: f64,
    /// The update.
    update: PhantomData<U>,
}

impl<U: Update> EulerScheme for Stepping<U> {
    fn new(problem: &EulerProblem<'_>) -> Self {
        assert_eq!(problem.gamma().to_bits(), GAMMA.to_bits(), "the controls' gas has γ = 7/5");
        assert!(problem.courant() <= 0.5, "the controls keep to ν ≤ ½");
        Self {
            rows: Rows::new(problem, CellCount::new(U::GHOSTS)),
            courant: problem.courant(),
            axis: problem.axis(),
            time: 0.0,
            steps: 0,
            wave_speed: 0.0,
            update: PhantomData,
        }
    }

    fn step_toward(&mut self, time: f64) {
        assert!(time > self.time, "a step is taken toward a later time");
        self.rows.fill_ghosts();
        let states = self.rows.states(U::GAMMA);
        let first = CellCount::new(U::GHOSTS).to_usize();
        let speeds: Box<[f64]> = states[first..states.len() - first]
            .iter()
            .map(|state| {
                state.velocity[0].abs() + square_root(U::GAMMA * state.pressure / state.density)
            })
            .collect();
        self.wave_speed = largest_magnitude(&speeds);
        assert!(self.wave_speed > 0.0, "a gas has a sound speed, so its step is finite");
        let cells = f64::from(CellCount::from_usize(speeds.len()).value());
        let full = self.courant / (cells * self.wave_speed);
        let remaining = time - self.time;
        let last = remaining <= full;
        let step = if last { remaining } else { full };
        assert!(step > 0.0, "a step moves time forward, not by {step}");
        U::step(&mut self.rows, step * cells);
        self.time = if last { time } else { self.time + step };
        self.steps += 1;
    }

    fn cell_averages(&self, variable: EulerVariable) -> &[f64] {
        let frame = EulerVariable::in_frame(self.axis);
        let found = frame.iter().zip(&self.rows.padded).find(|(held, _)| **held == variable);
        let (_, row) = found.expect("the frame holds every variable");
        let interior = self.rows.interior(row);
        assert!(interior.len() >= 3, "a row has at least three cells");
        interior
    }

    fn cells_along(&self, axis: Axis) -> CellCount {
        cells_along(self.cell_averages(EulerVariable::Density), self.axis, axis)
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

/// The donor-cell update with the flux `F` and the ghost cells `E`.
#[derive(Debug)]
pub(crate) struct Donor<F, E> {
    /// The flux and the ghost cells.
    choice: PhantomData<(F, E)>,
}

/// Donor cell with forward Euler, the flux `F` and the ghost cells `E`.
pub(crate) type DonorCell<F, E = AsDeclared> = Stepping<Donor<F, E>>;

/// The update `U`, but for the transverse momenta ρv and ρw, which each step leaves as they were.
///
/// Its gas moves, and keeps its transverse momenta in place, so the shear wave's profiles of ρv and
/// ρw stay where they started.
#[derive(Debug)]
pub(crate) struct StillAcross<U> {
    /// The update that moves ρ, ρu and E.
    update: PhantomData<U>,
}

impl<U: Update> Update for StillAcross<U> {
    const GAMMA: f64 = U::GAMMA;
    const GHOSTS: u32 = U::GHOSTS;

    fn step(rows: &mut Rows, ratio: f64) {
        assert!(ratio > 0.0, "a step moves time forward");
        let [_, _, second, third, _] = rows.padded.clone();
        U::step(rows, ratio);
        assert_eq!(second.len(), rows.padded[2].len(), "a step keeps the cells of ρv");
        assert_eq!(third.len(), rows.padded[3].len(), "a step keeps the cells of ρw");
        rows.padded[2] = second;
        rows.padded[3] = third;
    }
}

/// Makes the ghost cells at one end of `rows` those that `ghosts` asks for.
fn replace_ghosts(rows: &mut Rows, ghosts: Ghosts) {
    let last = rows.padded[0].len() - 2;
    assert!(last >= 3, "a row has at least three cells");
    let (ghost, beside, across) = match ghosts {
        Ghosts::AsDeclared => return,
        Ghosts::Reflecting(End::Low) | Ghosts::Periodic(End::Low) => (0, 1, last),
        Ghosts::Reflecting(End::High) | Ghosts::Periodic(End::High) => (last + 1, last, 1),
    };
    let wall = matches!(ghosts, Ghosts::Reflecting(_));
    assert_eq!(rows.boundary, Boundary::Outflow, "a wrong end stands for an outflow one");
    for row in &mut rows.padded {
        row[ghost] = if wall { row[beside] } else { row[across] };
    }
    if wall {
        rows.padded[1][ghost] = -rows.padded[1][beside];
    }
}

impl<F: Flux, E: Ends> Update for Donor<F, E> {
    const GAMMA: f64 = F::GAMMA;
    const GHOSTS: u32 = 1;

    fn step(rows: &mut Rows, ratio: f64) {
        rows.fill_ghosts();
        replace_ghosts(rows, E::GHOSTS);
        let states = rows.states(F::GAMMA);
        let fluxes: Box<[[f64; 5]]> = states
            .windows(2)
            .map(|pair| {
                assert_eq!(pair.len(), 2, "a face has two sides");
                F::flux_in_step(&Face { left: pair[0], right: pair[1] }, ratio)
            })
            .collect();
        assert_eq!(fluxes.len(), states.len() - 1, "each face has one flux");
        rows.update(&fluxes, ratio);
    }
}
