//! The donor-cell controls of the shallow water checks against the exact solution, positive ones
//! and ones with a wrong flux, wrong ghost cells, a wrong source or twice the dissipation, written
//! in `reference` independently of `kernels` (the M3 plan, `m3-reference-riemann`,
//! `m3-reference-smooth` and `m3-reference-bed`).
//!
//! A control is an [`Update`] in a [`Stepping`], which steps at ν Δx / max(|ū| + c) of the averages
//! at the start of each step, the last shortened to end exactly at the time asked for. The PLM
//! controls (`super::plm`) are updates of their own, and share [`advance`], a forward-Euler step
//! with hydrostatic reconstruction from the water at the two faces of each cell: at a face the bed
//! is b* = max(`b_L`, `b_R`), the depth of each side is h* = h − (b* − b), and a cell's normal
//! momentum gains the source (½gh*² at its high face − that at its low one) − ½g (`h_hi` + `h_lo`)
//! ((`h_hi` + `b_hi`) − (`h_lo` + `b_lo`)). In [`DonorCell`], donor cell with forward Euler, a cell
//! has the same water at both faces, and the second term is 0. Over a flat bed h* = h, and the
//! source is 0 but for rounding.
//!
//! The flux is a [`Flux`] marker, of those that the plan's `m3-reference-riemann` names:
//!
//! - [`Llf`]: ½ (F(`U_L`) + F(`U_R`)) − ½ s (`U_R` − `U_L`), s = max(|λ⁻|, |λ⁺|);
//! - [`Hlle`]: (b⁺ F(`U_L`) − b⁻ F(`U_R`) + b⁺ b⁻ (`U_R` − `U_L`)) / (b⁺ − b⁻), with b⁻ = min(0,
//!   λ⁻) and b⁺ = max(0, λ⁺);
//! - [`Hllc`], which the M4 plan adds (Several axes): HLLE's flux of h and hu, and for hv the flux
//!   of h times the transverse velocity of the side that the water comes from;
//! - [`Godunov`]: F of the exact solution at ξ = 0, 0 on a dry bed;
//! - [`HalfGravity`]: LLF's with half the pressure, which the shock position exists to catch;
//! - [`Still`]: none, so that the averages stay, which moved correctly exists to catch.
//!
//! λ⁻ and λ⁺ are the bounds on the fan of the plan's Numerics, from the chord of φ, widened to hold
//! both states' ranges ([`FanBounds`]). Every flux is written symmetric under the reflection of a
//! face, (left, right, u) → (right, left, −u), bit for bit, as the mirror check needs. An [`Ends`]
//! marker makes the ghost cells at one face those of another boundary, which the outflow check
//! exists to catch. [`DoubleDissipation`] gives a flux twice the dissipation of its modified
//! equation on the shear wave, which the order-1 error ceilings exist to catch. [`StillAcross`] is
//! an update that leaves the transverse momentum as it was, which the checks on the shear wave
//! exist to catch.
//!
//! The source is a [`Force`] marker: the bed's own ([`BedForce`]), or a wrong one, which the checks
//! over a bed that is not flat exist to catch: none ([`NoForce`]), or that of a step's first stage
//! in every stage ([`FirstStageForce`]).

use core::marker::PhantomData;

use base::index::CellCount;

use super::RiemannSolver;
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

/// The water on one side of a face: its state and the height of the bed under it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Water {
    /// The state.
    pub(crate) state: State,
    /// The height b of the bed.
    pub(crate) bed: f64,
}

/// The water of a cell at its two faces.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CellFaces {
    /// The water at the low face.
    pub(crate) low: Water,
    /// The water at the high face.
    pub(crate) high: Water,
}

impl CellFaces {
    /// The force of the bed on the cell between its `low` and `high` faces, in units of a flux
    /// difference: S of the plan's Numerics (The source term).
    fn source(&self, low: &Face, high: &Face) -> f64 {
        let (first, last) = (self.low, self.high);
        let rise = (last.state.depth + last.bed) - (first.state.depth + first.bed);
        let centred = 0.5 * GRAVITY * (last.state.depth + first.state.depth) * rise;
        assert!(centred.is_finite(), "the force of a finite slope is finite");
        let source = (high.left.pressure() - low.right.pressure()) - centred;
        assert!(source.is_finite(), "the source of admissible states is finite");
        source
    }
}

impl Face {
    /// The mean normal velocity of the two states, u where it is uniform.
    fn normal(&self) -> f64 {
        let normal = f64::midpoint(self.left.velocity[0], self.right.velocity[0]);
        assert!(normal.is_finite(), "the velocity {normal} is finite");
        normal
    }

    /// The face between the water `before` and `after` it, as hydrostatic reconstruction has it:
    /// each side loses the depth that lies below the higher bed.
    fn over_one_bed(before: Water, after: Water) -> Self {
        let Water { state: left, bed: bed_left } = before;
        let Water { state: right, bed: bed_right } = after;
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

    /// The flux at `face` in a stage of `ratio` = Δt / Δx, which only [`DoubleDissipation`] reads.
    fn flux_in_step(face: &Face, ratio: f64) -> [f64; 4] {
        assert!(ratio > 0.0, "a step moves time forward");
        Self::flux(face)
    }
}

/// A flux that a shallow water row can declare, by its Riemann solver.
pub(crate) trait Solver: Flux {
    /// The Riemann solver.
    const SOLVER: RiemannSolver;

    /// The dissipation D of the flux on a jump of v alone: where h and u are uniform the flux is
    /// ½ (F(`U_L`) + F(`U_R`)) − ½ D (`U_R` − `U_L`).
    fn shear_dissipation(face: &Face) -> f64;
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

impl Solver for Llf {
    const SOLVER: RiemannSolver = RiemannSolver::Llf;

    fn shear_dissipation(face: &Face) -> f64 {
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
    fn flux(face: &Face) -> [f64; 4] {
        let bounds = face.bounds();
        let (lower, upper) = (smaller(0.0, bounds.lower), larger(0.0, bounds.upper));
        let width = upper - lower;
        assert!(width > 0.0, "the bounds hold a celerity on some side of 0");
        assert!(width.is_finite(), "the bounds are finite");
        combine(face, [upper / width, -lower / width, upper * lower / width])
    }
}

impl Solver for Hlle {
    const SOLVER: RiemannSolver = RiemannSolver::Hlle;

    /// It is ((b⁺ + b⁻) u − 2 b⁺ b⁻)/(b⁺ − b⁻), from the flux with F(`U_R`) − F(`U_L`) =
    /// u (`U_R` − `U_L`).
    fn shear_dissipation(face: &Face) -> f64 {
        let bounds = face.bounds();
        let (lower, upper) = (smaller(0.0, bounds.lower), larger(0.0, bounds.upper));
        assert!(lower < upper, "the bounds hold a celerity on some side of 0");
        let dissipation =
            ((upper + lower) * face.normal() - 2.0 * (upper * lower)) / (upper - lower);
        assert!(dissipation > 0.0, "HLLE dissipates on water that moves");
        dissipation
    }
}

/// Marks HLLC: HLLE with the contact between its two outer waves restored.
///
/// Between `S_L` = λ⁻ < 0 and `S_R` = λ⁺ > 0, Toro's HLLC (Shock-Capturing Methods for Free-Surface
/// Shallow Flows, 2001) has two star states of one depth h* and one normal velocity S*, parted by
/// the contact at the speed S*, across which v jumps. With the masses that the outer waves take up,
/// a = `h_R` (`S_R` − `u_R`) and b = `h_L` (`u_L` − `S_L`), one depth on both sides of the contact
/// asks for S* = (a `S_L` + b `S_R`)/(a + b), so that h* = (a + b)/(`S_R` − `S_L`), which is HLLE's
/// middle depth. So h* S* = (a `S_L` + b `S_R`)/(`S_R` − `S_L`), which is HLLE's flux `F_h` of h,
/// and S* has its sign. The flux of hv on the side K of the contact is `h_K` `u_K` `v_K` + `S_K`
/// (h* − `h_K`) `v_K` = `F_h` `v_K`. Outside the fan the flux is that of one side, whose hv is
/// `F_h` `v_K` too.
///
/// So the flux of hv is `F_h` times the v that the water comes with. That of hu is HLLE's here (the
/// M4 plan, Several axes), where Toro's takes h* S* for the middle momentum.
#[derive(Debug)]
pub(crate) struct Hllc;

impl Flux for Hllc {
    fn flux(face: &Face) -> [f64; 4] {
        let [mass, normal, _, bed] = Hlle::flux(face);
        let ([_, left], [_, right]) = (face.left.velocity, face.right.velocity);
        // Three cases, so that a face and its mirror image without flow have the same zero.
        let transverse = if mass > 0.0 {
            mass * left
        } else if mass < 0.0 {
            mass * right
        } else {
            0.0
        };
        assert!(mass.is_finite(), "the flux {mass} of the depth is finite");
        assert!(transverse.is_finite(), "and so is that of the transverse momentum: {transverse}");
        [mass, normal, transverse, bed]
    }
}

impl Solver for Hllc {
    const SOLVER: RiemannSolver = RiemannSolver::Hllc;

    /// The upwind flux's |u|: where h and u are uniform, `F_h` = hu.
    fn shear_dissipation(face: &Face) -> f64 {
        let speed = face.normal().abs();
        let FanBounds { lower, upper } = face.bounds();
        assert!(lower < upper, "the fan has a width");
        assert!(speed <= larger(lower.abs(), upper.abs()), "the contact lies inside the fan");
        speed
    }
}

/// Marks the flux `F` with twice the dissipation of its modified equation on the shear wave.
///
/// Donor cell with forward Euler there obeys `v_t` + u `v_x` = Δx ∂x(β `v_x`), β = ½ (D − λ u²)
/// with λ = Δt / Δx (`crate::thresholds::SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_LLF`). Taking β
/// (`U_R` − `U_L`) more from the flux doubles it.
#[derive(Debug)]
pub(crate) struct DoubleDissipation<F> {
    /// The flux whose dissipation is doubled.
    flux: PhantomData<F>,
}

impl<F: Solver> Flux for DoubleDissipation<F> {
    fn flux(face: &Face) -> [f64; 4] {
        F::flux(face)
    }

    fn flux_in_step(face: &Face, ratio: f64) -> [f64; 4] {
        assert!(ratio > 0.0, "a step moves time forward");
        let normal = face.normal();
        let added = 0.5 * (F::shear_dissipation(face) - ratio * (normal * normal));
        assert!(added > 0.0, "a stable scheme dissipates");
        let (before, after) = (face.left.conserved(), face.right.conserved());
        let flux = F::flux(face);
        let doubled = [0, 1, 2, 3].map(|part| flux[part] - added * (after[part] - before[part]));
        assert!(doubled.iter().all(|part| part.is_finite()), "a finite flux stays finite");
        doubled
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

/// The averages of the four variables in the face frame of a problem, with ghost cells at both
/// ends.
#[derive(Clone, Debug)]
pub(crate) struct Rows {
    /// The averages, one row per variable.
    pub(crate) padded: [Box<[f64]>; 4],
    /// The ghost cells at each end.
    ghosts: CellCount,
    /// The boundary at both ends.
    boundary: Boundary,
}

impl Rows {
    /// The initial averages of `problem` with `ghosts` ghost cells at each end, not yet filled.
    fn new(problem: &ShallowWaterProblem<'_>, ghosts: CellCount) -> Self {
        assert!(ghosts.value() >= 1, "a face reads a cell on each side");
        assert!(problem.cells().value() >= 3, "a row has at least three cells");
        let padded = ShallowWaterVariable::in_frame(problem.axis()).map(|variable| {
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

    /// The water of every cell, the ghost cells included, asserting each depth positive.
    pub(crate) fn water(&self) -> Box<[Water]> {
        let [depths, normals, transverses, beds] = &self.padded;
        let water: Box<[Water]> = depths
            .iter()
            .zip(normals.iter().zip(transverses).zip(beds))
            .map(|(&depth, ((normal, transverse), &bed))| {
                assert!(depth > 0.0, "the scheme steps from positive depths, not {depth}");
                Water {
                    state: State { depth, velocity: [normal / depth, transverse / depth] },
                    bed,
                }
            })
            .collect();
        assert_eq!(water.len(), depths.len(), "every cell and ghost has its water");
        water
    }

    /// The cells of `row`, one of the four, without its ghost cells.
    fn interior<'row>(&self, row: &'row [f64]) -> &'row [f64] {
        assert_eq!(row.len(), self.padded[0].len(), "every variable has the same cells");
        &row[self.ghosts.to_usize()..row.len() - self.ghosts.to_usize()]
    }
}

/// The force of the bed that a stage applies, chosen at compile time.
pub(crate) trait Force {
    /// The forces on the cells in a stage, from `own`, those of the water that the stage starts
    /// from, and `first`, those of the step's first stage, both in units of a flux difference, or
    /// `None` if the water feels no force.
    fn in_stage<'force>(own: &'force [f64], first: &'force [f64]) -> Option<&'force [f64]>;
}

/// Marks the bed's force on the water that each stage starts from.
#[derive(Debug)]
pub(crate) struct BedForce;

impl Force for BedForce {
    fn in_stage<'force>(own: &'force [f64], first: &'force [f64]) -> Option<&'force [f64]> {
        assert_eq!(own.len(), first.len(), "every stage has the same cells");
        assert!(!own.is_empty(), "a row has cells");
        Some(own)
    }
}

/// Marks no force: the water does not feel the bed.
#[derive(Debug)]
pub(crate) struct NoForce;

impl Force for NoForce {
    fn in_stage<'force>(own: &'force [f64], first: &'force [f64]) -> Option<&'force [f64]> {
        assert_eq!(own.len(), first.len(), "every stage has the same cells");
        assert!(!own.is_empty(), "a row has cells");
        None
    }
}

/// Marks the bed's force on the water that a step starts from, in every stage of it.
#[derive(Debug)]
pub(crate) struct FirstStageForce;

impl Force for FirstStageForce {
    fn in_stage<'force>(own: &'force [f64], first: &'force [f64]) -> Option<&'force [f64]> {
        assert_eq!(own.len(), first.len(), "every stage has the same cells");
        assert!(!own.is_empty(), "a row has cells");
        Some(first)
    }
}

/// One forward-Euler step of `rows` in flux-difference form with the flux `F`, hydrostatic
/// reconstruction and `ratio` = Δt / Δx, from `cells`, the water at the faces of each cell and of
/// one ghost cell at each end. `first` holds the forces of the step's first stage, which this one
/// fills in if it is empty, for the force `S`.
pub(crate) fn advance<F: Flux, S: Force>(
    rows: &mut Rows,
    cells: &[CellFaces],
    ratio: f64,
    first: &mut Option<Box<[f64]>>,
) {
    assert!(ratio > 0.0, "a step moves time forward");
    let ghosts = rows.ghosts.to_usize();
    assert_eq!(cells.len() + 2 * ghosts, rows.padded[0].len() + 2, "one ghost cell at each end");
    let faces: Box<[Face]> = cells
        .iter()
        .zip(cells.iter().skip(1))
        .map(|(before, after)| Face::over_one_bed(before.high, after.low))
        .collect();
    let fluxes: Box<[[f64; 4]]> = faces.iter().map(|face| F::flux_in_step(face, ratio)).collect();
    let sides = faces.iter().zip(faces.iter().skip(1));
    let own: Box<[f64]> = cells
        .iter()
        .skip(1)
        .zip(sides)
        .map(|(water, (low, high))| water.source(low, high))
        .collect();
    let forces = S::in_stage(&own, first.get_or_insert_with(|| own.clone()));
    for (cell, pair) in fluxes.windows(2).enumerate() {
        let &[inflow, outflow] = pair else { unreachable!("a window of two holds two fluxes") };
        let source = [0.0, forces.map_or(0.0, |all| all[cell]), 0.0, 0.0];
        for (part, row) in rows.padded.iter_mut().enumerate() {
            row[ghosts + cell] -= ratio * (outflow[part] - inflow[part] - source[part]);
        }
    }
    let finite = rows.padded.iter().flatten().all(|average| average.is_finite());
    assert!(finite, "a step from admissible states leaves finite averages");
}

/// How a scheme advances its averages by one step, chosen at compile time.
pub(crate) trait Update {
    /// The ghost cells it reads at each end.
    const GHOSTS: u32;
    /// One step of `ratio` = Δt / Δx.
    fn step(rows: &mut Rows, ratio: f64);
}

/// The update `U` as a scheme of shallow water's contract.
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

impl<U: Update> ShallowWaterScheme for Stepping<U> {
    fn new(problem: &ShallowWaterProblem<'_>) -> Self {
        assert_eq!(problem.gravity().to_bits(), GRAVITY.to_bits(), "the controls' g is 9.8");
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
        let water = self.rows.water();
        let first = CellCount::new(U::GHOSTS).to_usize();
        let speeds: Box<[f64]> = water[first..water.len() - first]
            .iter()
            .map(|Water { state, .. }| state.velocity[0].abs() + state.celerity())
            .collect();
        self.wave_speed = largest_magnitude(&speeds);
        assert!(self.wave_speed > 0.0, "water has a celerity, so its step is finite");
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

    fn cell_averages(&self, variable: ShallowWaterVariable) -> &[f64] {
        let frame = ShallowWaterVariable::in_frame(self.axis);
        let found = frame.iter().zip(&self.rows.padded).find(|(held, _)| **held == variable);
        let (_, row) = found.expect("the frame holds every variable");
        let interior = self.rows.interior(row);
        assert!(interior.len() >= 3, "a row has at least three cells");
        interior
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

/// The donor-cell update with the flux `F`, the ghost cells `E` and the force `S`.
#[derive(Debug)]
pub(crate) struct Donor<F, E, S = BedForce> {
    /// The flux, the ghost cells and the force.
    choice: PhantomData<(F, E, S)>,
}

/// Donor cell with forward Euler, hydrostatic reconstruction, the flux `F`, the ghost cells `E` and
/// the force `S`.
pub(crate) type DonorCell<F, E = AsDeclared, S = BedForce> = Stepping<Donor<F, E, S>>;

impl<F: Flux, E: Ends, S: Force> Update for Donor<F, E, S> {
    const GHOSTS: u32 = 1;

    fn step(rows: &mut Rows, ratio: f64) {
        rows.fill_ghosts();
        replace_ghosts(rows, E::GHOSTS);
        let water = rows.water();
        let cells: Box<[CellFaces]> =
            water.iter().map(|&own| CellFaces { low: own, high: own }).collect();
        assert_eq!(cells.len(), rows.padded[0].len(), "every cell and ghost has two faces");
        advance::<F, S>(rows, &cells, ratio, &mut None);
    }
}

/// Makes the ghost cell at one end of `rows` the one that `ghosts` asks for.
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

/// The update `U`, but for the transverse momentum hv, which each step leaves as it was.
///
/// Its water moves, and keeps its transverse momentum in place, so the shear wave's profile of hv
/// stays where it started.
#[derive(Debug)]
pub(crate) struct StillAcross<U> {
    /// The update that moves h, hu and b.
    update: PhantomData<U>,
}

impl<U: Update> Update for StillAcross<U> {
    const GHOSTS: u32 = U::GHOSTS;

    fn step(rows: &mut Rows, ratio: f64) {
        assert!(ratio > 0.0, "a step moves time forward");
        let [_, _, transverse, _] = rows.padded.clone();
        U::step(rows, ratio);
        assert_eq!(transverse.len(), rows.padded[2].len(), "a step keeps the cells of hv");
        rows.padded[2] = transverse;
    }
}
