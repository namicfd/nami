//! The positive controls of the Euler checks against the exact solution, and the ones whose ghost
//! cells are wrong, written in `reference` independently of `kernels` (the M2 plan,
//! `m2-reference-riemann`).
//!
//! [`DonorCell`] is donor cell with forward Euler at the steps ν Δx / max(|ū| + c) of the averages
//! at the start of each step, the last shortened to end exactly at the time asked for, with one of
//! four fluxes, each a [`Flux`] marker, written here from the plan's Numerics:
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

use core::marker::PhantomData;

use base::index::CellCount;

use super::exact::{GAMMA, Riemann, Solution, State, larger, rarefaction_pressure, smaller};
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
    /// The bounds of the fan, with p̂ the pressure between two rarefactions.
    pub(crate) fn bounds(&self) -> FanBounds {
        let guess = rarefaction_pressure(self.left, self.right);
        let spread = |state: State| {
            let excess = larger(guess - state.pressure, 0.0) / state.pressure;
            state.sound() * square_root(1.0 + 6.0 / 7.0 * excess)
        };
        let ([normal_left, ..], [normal_right, ..]) = (self.left.velocity, self.right.velocity);
        let lower = smaller(normal_left - spread(self.left), normal_right - self.right.sound());
        let upper = larger(normal_right + spread(self.right), normal_left + self.left.sound());
        assert!(lower < upper, "a gas has a sound speed");
        assert!((upper - lower).is_finite(), "the bounds are finite");
        FanBounds { lower, upper }
    }
}

/// `first` · `left` + `second` · `right` + `third` · (`jump`), the form of a flux that combines
/// those of the two states with the jump of the conserved variables.
fn combine(face: &Face, [first, second, third]: [f64; 3]) -> [f64; 5] {
    let (flux_left, flux_right) = (face.left.flux(), face.right.flux());
    let (before, after) = (face.left.conserved(), face.right.conserved());
    let flux = [0, 1, 2, 3, 4].map(|part| {
        let physical = first * flux_left[part] + second * flux_right[part];
        physical + third * (after[part] - before[part])
    });
    assert!(first >= 0.0, "the left state's flux has the weight {first}, not negative");
    assert!(second >= 0.0, "the right state's flux has the weight {second}, not negative");
    assert!(third <= 0.0, "a flux dissipates");
    assert!(flux.iter().all(|part| part.is_finite()), "the flux of admissible states is finite");
    flux
}

/// A numerical flux, chosen at compile time.
pub(crate) trait Flux {
    /// The flux at `face`.
    fn flux(face: &Face) -> [f64; 5];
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

/// Donor cell with forward Euler, the flux `F` and the ghost cells `E`.
#[derive(Debug)]
pub(crate) struct DonorCell<F, E = AsDeclared> {
    /// The averages of the five variables in the face frame, with one ghost cell at each end.
    padded: [Box<[f64]>; 5],
    /// The variable that each row holds.
    frame: [EulerVariable; 5],
    /// The boundary at both ends.
    boundary: Boundary,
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
    /// The flux and the ghost cells.
    choice: PhantomData<(F, E)>,
}

impl<F: Flux, E: Ends> DonorCell<F, E> {
    /// Fills the ghost cells of every row.
    fn fill_ghosts(&mut self) {
        let last = self.padded[0].len() - 2;
        assert!(last >= 3, "a row has at least three cells");
        for row in &mut self.padded {
            self.boundary.fill_ghosts(row, CellCount::new(1));
        }
        let (ghost, beside, across) = match E::GHOSTS {
            Ghosts::AsDeclared => return,
            Ghosts::Reflecting(End::Low) | Ghosts::Periodic(End::Low) => (0, 1, last),
            Ghosts::Reflecting(End::High) | Ghosts::Periodic(End::High) => (last + 1, last, 1),
        };
        let wall = matches!(E::GHOSTS, Ghosts::Reflecting(_));
        assert_eq!(self.boundary, Boundary::Outflow, "a wrong end stands for an outflow one");
        for row in &mut self.padded {
            row[ghost] = if wall { row[beside] } else { row[across] };
        }
        if wall {
            self.padded[1][ghost] = -self.padded[1][beside];
        }
    }

    /// One forward-Euler step in flux-difference form from `states`, the ghost cells included,
    /// with `ratio` = Δt / Δx.
    fn update(&mut self, states: &[State], ratio: f64) {
        assert!(ratio > 0.0, "a step moves time forward");
        assert_eq!(states.len(), self.padded[0].len(), "every cell and ghost has a state");
        let fluxes: Box<[[f64; 5]]> = states
            .windows(2)
            .map(|pair| {
                assert_eq!(pair.len(), 2, "a face has two sides");
                F::flux(&Face { left: pair[0], right: pair[1] })
            })
            .collect();
        assert_eq!(fluxes.len(), states.len() - 1, "each face has one flux");
        for (variable, row) in self.padded.iter_mut().enumerate() {
            for cell in 1..states.len() - 1 {
                row[cell] -= ratio * (fluxes[cell][variable] - fluxes[cell - 1][variable]);
            }
        }
    }
}

impl<F: Flux, E: Ends> EulerScheme for DonorCell<F, E> {
    fn new(problem: &EulerProblem<'_>) -> Self {
        let frame = EulerVariable::in_frame(problem.axis());
        assert_eq!(problem.gamma().to_bits(), GAMMA.to_bits(), "the controls' gas has γ = 7/5");
        assert!(problem.courant() <= 0.5, "the controls keep to ν ≤ ½");
        let padded = frame.map(|variable| {
            let mut row = vec![0.0; problem.cells().to_usize() + 2];
            let interior = 1..=problem.cells().to_usize();
            row[interior].copy_from_slice(problem.initial().averages(variable));
            row.into_boxed_slice()
        });
        Self {
            padded,
            frame,
            boundary: problem.boundary(),
            courant: problem.courant(),
            axis: problem.axis(),
            time: 0.0,
            steps: 0,
            wave_speed: 0.0,
            choice: PhantomData,
        }
    }

    fn step_toward(&mut self, time: f64) {
        assert!(time > self.time, "a step is taken toward a later time");
        self.fill_ghosts();
        let states: Box<[State]> = (0..self.padded[0].len())
            .map(|cell| State::from_conserved(self.padded.each_ref().map(|row| row[cell])))
            .collect();
        let speeds: Box<[f64]> = states[1..states.len() - 1]
            .iter()
            .map(|state| state.velocity[0].abs() + state.sound())
            .collect();
        self.wave_speed = largest_magnitude(&speeds);
        assert!(self.wave_speed > 0.0, "a gas has a sound speed, so its step is finite");
        let cells = f64::from(CellCount::from_usize(speeds.len()).value());
        let full = self.courant / (cells * self.wave_speed);
        let remaining = time - self.time;
        let last = remaining <= full;
        let step = if last { remaining } else { full };
        assert!(step > 0.0, "a step moves time forward, not by {step}");
        self.update(&states, step * cells);
        self.time = if last { time } else { self.time + step };
        self.steps += 1;
    }

    fn cell_averages(&self, variable: EulerVariable) -> &[f64] {
        let found = self.frame.iter().zip(&self.padded).find(|(held, _)| **held == variable);
        let (_, row) = found.expect("the frame holds every variable");
        assert!(row.len() >= 5, "a row holds three cells and two ghosts");
        assert_eq!(row.len(), self.padded[0].len(), "every variable has the same cells");
        &row[1..row.len() - 1]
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
