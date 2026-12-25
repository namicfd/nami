//! The donor-cell controls of the shallow water checks against the exact solution, positive ones
//! and ones with a wrong flux or wrong ghost cells, written in `reference` independently of
//! `kernels` (the M3 plan, `m3-reference-riemann`).
//!
//! [`DonorCell`] is donor cell with forward Euler and hydrostatic reconstruction, as
//! `crate::checks::hydrostatic` describes it: at a face the bed is b* = max(`b_L`, `b_R`), the
//! depth of each side is h* = h − (b* − b), and a cell's normal momentum gains the source ½gh*² at
//! its high face less that at its low one. Over the flat bed of the Riemann problems h* = h and the
//! source is 0. It steps at ν Δx / max(|ū| + c) of the averages at the start of each step, the last
//! shortened to end exactly at the time asked for. The flux is a [`Flux`] marker, of those that the
//! plan's `m3-reference-riemann` names:
//!
//! - [`Llf`]: ½ (F(`U_L`) + F(`U_R`)) − ½ s (`U_R` − `U_L`), s = max(|λ⁻|, |λ⁺|);
//! - [`Hlle`]: (b⁺ F(`U_L`) − b⁻ F(`U_R`) + b⁺ b⁻ (`U_R` − `U_L`)) / (b⁺ − b⁻), with b⁻ = min(0,
//!   λ⁻) and b⁺ = max(0, λ⁺);
//! - [`Godunov`]: F of the exact solution at ξ = 0, 0 on a dry bed;
//! - [`HalfGravity`]: LLF's with half the pressure, which the shock position exists to catch;
//! - [`Still`]: none, so that the averages stay, which moved correctly exists to catch.
//!
//! λ⁻ and λ⁺ are the bounds on the fan of the plan's Numerics, from the chord of φ, widened to hold
//! both states' ranges ([`FanBounds`]). Every flux is written symmetric under the reflection of a
//! face, (left, right, u) → (right, left, −u), bit for bit, as the mirror check needs. An [`Ends`]
//! marker makes the ghost cells at one face those of another boundary, which the outflow check
//! exists to catch.

use core::marker::PhantomData;

use base::index::CellCount;

use super::exact::{GRAVITY, Side, State, exact_flux, rarefaction_depth};
use crate::checks::euler::square_root;
use crate::checks::schemes::cells_along;
use crate::contract::{
    Axis, Boundary, ShallowWaterProblem, ShallowWaterScheme, ShallowWaterVariable,
    largest_magnitude,
};
use crate::euler::controls::{AsDeclared, End, Ends, Ghosts};
use crate::euler::exact::{larger, smaller};

/// The two states at a face, over one bed.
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
    /// The lower one, min(`u_L` − `c_L` √(½ĥ(ĥ + `h_L`))/`h_L`, `u_R` − `c_R`), or with `c_L`
    /// alone where ĥ ≤ `h_L`.
    pub(crate) lower: f64,
    /// The upper one, max(`u_R` + `c_R` √(½ĥ(ĥ + `h_R`))/`h_R`, `u_L` + `c_L`), or with `c_R`
    /// alone where ĥ ≤ `h_R`.
    pub(crate) upper: f64,
}

impl Face {
    /// The face between `states` over their `beds`, as hydrostatic reconstruction has it: each side
    /// loses the depth that lies below the higher bed.
    fn over_one_bed(states: [State; 2], beds: [f64; 2]) -> Self {
        let ([left, right], [bed_left, bed_right]) = (states, beds);
        let bed = larger(bed_left, bed_right);
        let above = |state: State, own: f64| State { depth: state.depth - (bed - own), ..state };
        let face = Self { left: above(left, bed_left), right: above(right, bed_right) };
        assert!(face.left.depth <= left.depth, "the reconstruction adds no water on the left");
        assert!(face.right.depth <= right.depth, "nor on the right");
        face
    }

    /// The depth ĥ, at least the star depth: that between two rarefactions, `h_RR`, or where the
    /// smaller depth a has φ(a) < 0 and φ(`h_RR`) > 0, the root of the chord of the concave φ
    /// between the two.
    fn depth_bound(&self) -> f64 {
        let Self { left, right } = *self;
        let sides = [Side::new(left), Side::new(right.mirrored())];
        let ([normal_left, _], [normal_right, _]) = (left.velocity, right.velocity);
        let residual = |depth: f64| {
            let [from_left, from_right] = sides.map(|side| side.jump(depth).change);
            from_left + from_right + (normal_right - normal_left)
        };
        let least = smaller(left.depth, right.depth);
        let apart = rarefaction_depth(left, right);
        let below = residual(least);
        assert!(below.is_finite(), "φ of the smaller depth is finite");
        // φ(a) < 0 puts the star depth, and so h_RR, above a, but for rounding.
        if below >= 0.0 || apart <= least {
            return apart;
        }
        let above = residual(apart);
        if above <= 0.0 {
            return apart;
        }
        let bound = least - below * (apart - least) / (above - below);
        assert!(bound >= least, "the chord's root lies above the smaller depth");
        bound
    }

    /// The bounds of the fan.
    pub(crate) fn bounds(&self) -> FanBounds {
        let bound = self.depth_bound();
        let spread = |state: State| {
            let (depth, celerity) = (state.depth, state.celerity());
            if bound > depth {
                celerity * square_root(0.5 * bound * (bound + depth)) / depth
            } else {
                celerity
            }
        };
        let ([normal_left, _], [normal_right, _]) = (self.left.velocity, self.right.velocity);
        let lower = smaller(normal_left - spread(self.left), normal_right - self.right.celerity());
        let upper = larger(normal_right + spread(self.right), normal_left + self.left.celerity());
        assert!(lower < upper, "water has a celerity");
        assert!((upper - lower).is_finite(), "the bounds are finite");
        FanBounds { lower, upper }
    }
}

/// `first` · `left` + `second` · `right` + `third` · (`jump`), the form of a flux that combines
/// those of the two states with the jump of the conserved variables.
fn combine(face: &Face, [first, second, third]: [f64; 3]) -> [f64; 4] {
    let (before, after) = (face.left.conserved(), face.right.conserved());
    let (flux_left, flux_right) = (face.left.flux(), face.right.flux());
    let flux = [0, 1, 2, 3].map(|part| {
        let physical = first * flux_left[part] + second * flux_right[part];
        physical + third * (after[part] - before[part])
    });
    assert!(first >= 0.0, "the left state's flux has the weight {first}, not negative");
    assert!(second >= 0.0, "the right state's flux has the weight {second}, not negative");
    assert!(third <= 0.0, "a flux dissipates");
    assert!(flux.iter().all(|part| part.is_finite()), "the flux of admissible states is finite");
    flux
}

/// A numerical flux of h, hu, hv and b, chosen at compile time. That of b is 0, since the two
/// states of a face lie over one bed.
pub(crate) trait Flux {
    /// The flux at `face`.
    fn flux(face: &Face) -> [f64; 4];
}

/// Marks local Lax–Friedrichs.
#[derive(Debug)]
pub(crate) struct Llf;

impl Flux for Llf {
    fn flux(face: &Face) -> [f64; 4] {
        let FanBounds { lower, upper } = face.bounds();
        let speed = larger(lower.abs(), upper.abs());
        assert!(speed > 0.0, "water has a celerity");
        combine(face, [0.5, 0.5, -0.5 * speed])
    }
}

/// Marks HLLE.
#[derive(Debug)]
pub(crate) struct Hlle;

impl Flux for Hlle {
    fn flux(face: &Face) -> [f64; 4] {
        let bounds = face.bounds();
        let (lower, upper) = (smaller(0.0, bounds.lower), larger(0.0, bounds.upper));
        let width = upper - lower;
        assert!(width > 0.0, "the bounds hold a celerity on some side of 0");
        assert!(width.is_finite(), "the bounds are finite");
        combine(face, [upper / width, -lower / width, upper * lower / width])
    }
}

/// Marks Godunov's flux from the exact solution.
#[derive(Debug)]
pub(crate) struct Godunov;

impl Flux for Godunov {
    fn flux(face: &Face) -> [f64; 4] {
        let flux = exact_flux(face.left, face.right);
        let [.., bed] = flux;
        assert_eq!(bed.to_bits(), 0.0_f64.to_bits(), "the bed does not move");
        flux
    }
}

/// Marks LLF's flux with half the pressure, ¼gh² for ½gh²: that of water under half the gravity,
/// with the dissipation of the problem's own.
#[derive(Debug)]
pub(crate) struct HalfGravity;

impl Flux for HalfGravity {
    fn flux(face: &Face) -> [f64; 4] {
        let [mass, normal, transverse, bed] = Llf::flux(face);
        let pressure = f64::midpoint(face.left.pressure(), face.right.pressure());
        assert!(pressure > 0.0, "water has a positive pressure");
        [mass, normal - 0.5 * pressure, transverse, bed]
    }
}

/// Marks no flux at all, which over a flat bed keeps every average.
#[derive(Debug)]
pub(crate) struct Still;

impl Flux for Still {
    fn flux(face: &Face) -> [f64; 4] {
        assert!(face.left.depth > 0.0, "the face has water on its left");
        assert!(face.right.depth > 0.0, "and on its right");
        [0.0; 4]
    }
}

/// Donor cell with forward Euler, hydrostatic reconstruction, the flux `F` and the ghost cells `E`.
#[derive(Debug)]
pub(crate) struct DonorCell<F, E = AsDeclared> {
    /// The averages of the four variables in the face frame, with one ghost cell at each end.
    padded: [Box<[f64]>; 4],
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

impl<F: Flux, E: Ends> ShallowWaterScheme for DonorCell<F, E> {
    fn new(problem: &ShallowWaterProblem<'_>) -> Self {
        assert_eq!(problem.gravity().to_bits(), GRAVITY.to_bits(), "the controls' g is 9.8");
        assert!(problem.courant() <= 0.5, "the controls keep to ν ≤ ½");
        let cells = problem.cells().to_usize();
        let padded = ShallowWaterVariable::in_frame(problem.axis()).map(|variable| {
            let mut row = vec![0.0; cells + 2];
            row[1..=cells].copy_from_slice(problem.initial().averages(variable));
            row.into_boxed_slice()
        });
        Self {
            padded,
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
        for row in &mut self.padded {
            self.boundary.fill_ghosts(row, CellCount::new(1));
        }
        self.replace_ghosts();
        let states = self.states();
        let speeds: Box<[f64]> = states[1..states.len() - 1]
            .iter()
            .map(|state| state.velocity[0].abs() + state.celerity())
            .collect();
        self.wave_speed = largest_magnitude(&speeds);
        assert!(self.wave_speed > 0.0, "water has a celerity, so its step is finite");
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

    fn cell_averages(&self, variable: ShallowWaterVariable) -> &[f64] {
        let frame = ShallowWaterVariable::in_frame(self.axis);
        let found = frame.iter().zip(&self.padded).find(|(held, _)| **held == variable);
        let (_, row) = found.expect("the frame holds every variable");
        assert!(row.len() >= 5, "a row holds three cells and two ghosts");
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

impl<F: Flux, E: Ends> DonorCell<F, E> {
    /// Makes the ghost cell at one end the one that `E` asks for.
    fn replace_ghosts(&mut self) {
        let last = self.padded[0].len() - 2;
        assert!(last >= 3, "a row has at least three cells");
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

    /// The states of every cell, the ghost cells included, asserting each depth positive.
    fn states(&self) -> Box<[State]> {
        let [depths, normals, transverses, _] = &self.padded;
        let states: Box<[State]> = depths
            .iter()
            .zip(normals.iter().zip(transverses))
            .map(|(&depth, (normal, transverse))| {
                assert!(depth > 0.0, "the scheme steps from positive depths, not {depth}");
                State { depth, velocity: [normal / depth, transverse / depth] }
            })
            .collect();
        assert_eq!(states.len(), depths.len(), "every cell and ghost has a state");
        states
    }

    /// One forward-Euler step in flux-difference form from `states`, the ghost cells included, with
    /// `ratio` = Δt / Δx.
    fn update(&mut self, states: &[State], ratio: f64) {
        assert!(ratio > 0.0, "a step moves time forward");
        let cells = states.iter().zip(&self.padded[3]);
        let faces: Box<[Face]> = cells
            .clone()
            .zip(cells.skip(1))
            .map(|((&left, &bed_left), (&right, &bed_right))| {
                Face::over_one_bed([left, right], [bed_left, bed_right])
            })
            .collect();
        assert_eq!(faces.len(), states.len() - 1, "one face between each two cells");
        let fluxes: Box<[[f64; 4]]> = faces.iter().map(F::flux).collect();
        for (cell, (face, flux)) in (1..).zip(faces.windows(2).zip(fluxes.windows(2))) {
            let source = face[1].left.pressure() - face[0].right.pressure();
            let forces = [0.0, source, 0.0, 0.0];
            for (part, row) in self.padded.iter_mut().enumerate() {
                row[cell] -= ratio * (flux[1][part] - flux[0][part] - forces[part]);
            }
        }
        let finite = self.padded.iter().flatten().all(|average| average.is_finite());
        assert!(finite, "a step from admissible states leaves finite averages");
    }
}
