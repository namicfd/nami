//! Godunov's method for Burgers' equation, the positive control of the Burgers checks, and bad
//! variants that each break one thing (the M1 plan, `m1-reference-contract`, Controls).
//!
//! [`Godunov`] is donor cell with the flux of the exact solution of each face's Riemann problem
//! and forward Euler, written here from that solution (FVM ch. 11, and § 12.1–12.2 for
//! Godunov's method), independently of `kernels`. For f(u) = ½u², convex with its minimum at 0, the
//! exact flux is the least f over [`u_L`, `u_R`] where `u_L` ≤ `u_R` (a rarefaction, whose fan's
//! sonic point gives 0 where it straddles u = 0), and the larger of f(`u_L`) and f(`u_R`) where
//! `u_L` > `u_R` (a shock, whose speed ½ (`u_L` + `u_R`) has the sign of |`u_L`| − |`u_R`|). It is
//! written so that F(`u_L`, `u_R`) = F(−`u_R`, −`u_L`) bit for bit, as Burgers' mirror needs. Each
//! step is ν Δx / max |ū| of the state it starts from, the last shortened to end exactly at the
//! time asked for. Godunov's method is monotone at ν ≤ 1. The exact flux is non-decreasing in `u_L`
//! and non-increasing in `u_R`, and depends on `u_L` only where `u_L` > 0 and on `u_R` only where
//! `u_R` < 0, with derivative `u_L` or `u_R` where it does. So ūᵢ enters the flux of at most one of
//! its cell's two faces, with weight Δt |ūᵢ| / Δx ≤ ν in the new average. So the method is TVD and
//! decays every convex entropy (Crandall and Majda 1980). One [`Defect`], chosen by a marker type,
//! makes it a bad scheme that one check exists to catch.

use core::marker::PhantomData;

use base::index::CellCount;

use super::schemes::cells_along;
use crate::contract::{Axis, BurgersProblem, BurgersScheme, largest_magnitude};

/// What is wrong with a [`Godunov`] scheme, if anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Defect {
    /// Nothing: Godunov's method at the problem's Courant number.
    Sound,
    /// Where an average is negative, writes its update as ū − λ F₊ + λ F₋, elsewhere as
    /// ū − λ (F₊ − F₋): equal in exact arithmetic, rounded differently, so its run of the
    /// negated mirror image is not the negated mirror image of its run.
    SignDependent,
    /// Takes the flux F(`u_L`, `u_R`) = (`u_L` − `u_R`)(8 + (`u_L` + `u_R`))/16 in place of
    /// Godunov's ([`antisymmetric_flux`]). Swapping the states negates it, so its run of the
    /// reflected data is its run reflected, bit for bit: it reflects without negating, which
    /// Burgers' mirror check must fail, since −u(1 − x, t) is the mirror solution. The flux is
    /// conservative but not consistent with Burgers' (F(u, u) = 0): no consistent flux commutes
    /// with plain reflection, which would need f(u) = −f(u). Its update adds
    /// g(ūᵢ₊₁) − 2g(ūᵢ) + g(ūᵢ₋₁) times Δt / Δx with g(u) = (u² + 8u)/16, a nonlinear diffusion
    /// where ū > −4, as in every run here.
    ReflectsWithoutNegating,
    /// Reports the wave-speed bound max |ū| / 2 and otherwise steps correctly.
    SpeedUnderestimated,
    /// Steps at twice the problem's Courant number, ν = 3/5 for 3/10, still monotone.
    LargeStep,
    /// Steps at 8/9 of the problem's Courant number, ν = 4/15 for 3/10.
    ShortStep,
    /// Computes every step from the initial max |ū⁰|, not from the state the step starts from.
    StaleSpeed,
    /// Counts two steps for each step it takes.
    CountsTwice,
    /// Uses LLF's flux with its speed negated, ½ (f(`u_L`) + f(`u_R`)) + ½ s (`u_R` − `u_L`) with
    /// the face's speed s = max(|`u_L`|, |`u_R`|): the dissipation turned into anti-diffusion,
    /// which raises the entropy at every jump.
    AntiDiffusive,
    /// Takes Godunov's steps, but the last step toward each time it is driven to with
    /// [`Defect::AntiDiffusive`]'s flux. The entropy check drives a run toward its end time
    /// only, so there the entropy rises once, late. That can leave it within round-off of the
    /// initial entropy or below it, as on the smooth data, where the steps before lowered it by
    /// more.
    LateAntiDiffusive,
    /// Updates in the quasi-linear form ūᵢ − λ ūᵢ (ūᵢ − ūᵢ₋₁) where ūᵢ ≥ 0, and
    /// ūᵢ − λ ūᵢ (ūᵢ₊₁ − ūᵢ) where ūᵢ < 0: upwind for `u_t` + u `u_x` = 0, not in flux-difference
    /// form, so its shocks move at the wrong speed and it gains or loses mass (FVM §12.9).
    NonConservative,
    /// Shares one flux at x = 0, but reads its left state one cell too far, ū_{N−2} for
    /// ū_{N−1}. It conserves mass, since the flux still telescopes. The exact flux depends on the
    /// left state only where it is positive, so the defect changes a step only where ū_{N−1} or
    /// ū_{N−2} is positive.
    OffByOneLeftWrap,
    /// Shares one flux at x = 0, but reads its right state one cell too far, ū₁ for ū₀. It
    /// conserves mass, since the flux still telescopes. The exact flux depends on the right state
    /// only where it is negative, so the defect changes a step only where ū₀ or ū₁ is negative.
    OffByOneRightWrap,
    /// Shares one flux at x = 0, but swaps its states, F(ū₀, ū_{N−1}) for F(ū_{N−1}, ū₀). It
    /// conserves mass, since the flux still telescopes. A jump there that opens into a fan takes
    /// a shock's flux, and a shock there takes a rarefaction's.
    SwappedWrap,
}

/// Chooses the defect of a [`Godunov`] scheme at compile time, since [`BurgersScheme::new`]
/// takes only the problem.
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

/// Marks [`Defect::SignDependent`].
#[derive(Debug)]
pub(crate) struct SignDependent;

impl Flaw for SignDependent {
    const DEFECT: Defect = Defect::SignDependent;
}

/// Marks [`Defect::ReflectsWithoutNegating`].
#[derive(Debug)]
pub(crate) struct ReflectsWithoutNegating;

impl Flaw for ReflectsWithoutNegating {
    const DEFECT: Defect = Defect::ReflectsWithoutNegating;
}

/// Marks [`Defect::SpeedUnderestimated`].
#[derive(Debug)]
pub(crate) struct SpeedUnderestimated;

impl Flaw for SpeedUnderestimated {
    const DEFECT: Defect = Defect::SpeedUnderestimated;
}

/// Marks [`Defect::LargeStep`].
#[derive(Debug)]
pub(crate) struct LargeStep;

impl Flaw for LargeStep {
    const DEFECT: Defect = Defect::LargeStep;
}

/// Marks [`Defect::ShortStep`].
#[derive(Debug)]
pub(crate) struct ShortStep;

impl Flaw for ShortStep {
    const DEFECT: Defect = Defect::ShortStep;
}

/// Marks [`Defect::StaleSpeed`].
#[derive(Debug)]
pub(crate) struct StaleSpeed;

impl Flaw for StaleSpeed {
    const DEFECT: Defect = Defect::StaleSpeed;
}

/// Marks [`Defect::CountsTwice`].
#[derive(Debug)]
pub(crate) struct CountsTwice;

impl Flaw for CountsTwice {
    const DEFECT: Defect = Defect::CountsTwice;
}

/// Marks [`Defect::AntiDiffusive`].
#[derive(Debug)]
pub(crate) struct AntiDiffusive;

impl Flaw for AntiDiffusive {
    const DEFECT: Defect = Defect::AntiDiffusive;
}

/// Marks [`Defect::LateAntiDiffusive`].
#[derive(Debug)]
pub(crate) struct LateAntiDiffusive;

impl Flaw for LateAntiDiffusive {
    const DEFECT: Defect = Defect::LateAntiDiffusive;
}

/// The flux that a step of [`Godunov`] takes at its faces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FaceFlux {
    /// Godunov's: the flux of the exact solution of each face's Riemann problem.
    Exact,
    /// LLF's with its speed negated ([`Defect::AntiDiffusive`]).
    AntiDiffusive,
    /// The antisymmetric flux of [`Defect::ReflectsWithoutNegating`].
    Antisymmetric,
}

/// Marks [`Defect::NonConservative`].
#[derive(Debug)]
pub(crate) struct NonConservative;

impl Flaw for NonConservative {
    const DEFECT: Defect = Defect::NonConservative;
}

/// Marks [`Defect::OffByOneLeftWrap`].
#[derive(Debug)]
pub(crate) struct OffByOneLeftWrap;

impl Flaw for OffByOneLeftWrap {
    const DEFECT: Defect = Defect::OffByOneLeftWrap;
}

/// Marks [`Defect::OffByOneRightWrap`].
#[derive(Debug)]
pub(crate) struct OffByOneRightWrap;

impl Flaw for OffByOneRightWrap {
    const DEFECT: Defect = Defect::OffByOneRightWrap;
}

/// Marks [`Defect::SwappedWrap`].
#[derive(Debug)]
pub(crate) struct SwappedWrap;

impl Flaw for SwappedWrap {
    const DEFECT: Defect = Defect::SwappedWrap;
}

/// Godunov's method for Burgers' equation on a periodic row, with the defect `F`.
#[derive(Debug)]
pub(crate) struct Godunov<F> {
    /// The cell averages, cell i at position i.
    averages: Box<[f64]>,
    /// The flux at the left face of each cell, between cell i − 1 and cell i, the wrap included.
    fluxes: Box<[f64]>,
    /// The Courant number the scheme steps at.
    courant: f64,
    /// The largest |ū⁰| of the initial averages, which [`Defect::StaleSpeed`] steps from.
    speed_initial: f64,
    /// The axis the row lies along.
    axis: Axis,
    /// The time reached.
    time: f64,
    /// The steps counted.
    steps: u32,
    /// The wave-speed bound of the last step.
    wave_speed: f64,
    /// The defect.
    flaw: PhantomData<F>,
}

impl<F: Flaw> BurgersScheme for Godunov<F> {
    fn new(problem: &BurgersProblem<'_>) -> Self {
        let averages: Box<[f64]> = problem.initial().averages().into();
        let courant = match F::DEFECT {
            Defect::LargeStep => 2.0 * problem.courant(),
            Defect::ShortStep => 8.0 / 9.0 * problem.courant(),
            Defect::Sound
            | Defect::SignDependent
            | Defect::ReflectsWithoutNegating
            | Defect::SpeedUnderestimated
            | Defect::StaleSpeed
            | Defect::CountsTwice
            | Defect::AntiDiffusive
            | Defect::LateAntiDiffusive
            | Defect::NonConservative
            | Defect::OffByOneLeftWrap
            | Defect::OffByOneRightWrap
            | Defect::SwappedWrap => problem.courant(),
        };
        assert!(courant <= 1.0, "Godunov's method is monotone for ν ≤ 1");
        assert!(averages.len() >= 3, "a periodic row reads three cells per update");
        let fluxes = vec![0.0; averages.len()].into_boxed_slice();
        Self {
            speed_initial: largest_magnitude(&averages),
            averages,
            fluxes,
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
        let speed = if F::DEFECT == Defect::StaleSpeed {
            self.speed_initial
        } else {
            largest_magnitude(&self.averages)
        };
        assert!(speed > 0.0, "a state at rest has no finite step");
        let cells = f64::from(u32::try_from(self.averages.len()).expect("cells fit in u32"));
        let full = self.courant / (cells * speed);
        let remaining = time - self.time;
        let last = remaining <= full;
        let step = if last { remaining } else { full };
        let anti_diffusive =
            F::DEFECT == Defect::AntiDiffusive || (F::DEFECT == Defect::LateAntiDiffusive && last);
        let flux = if F::DEFECT == Defect::ReflectsWithoutNegating {
            FaceFlux::Antisymmetric
        } else if anti_diffusive {
            FaceFlux::AntiDiffusive
        } else {
            FaceFlux::Exact
        };
        self.update(step * cells, flux);
        self.time = if last { time } else { self.time + step };
        self.steps += if F::DEFECT == Defect::CountsTwice { 2 } else { 1 };
        self.wave_speed =
            if F::DEFECT == Defect::SpeedUnderestimated { speed / 2.0 } else { speed };
    }

    fn cell_averages(&self) -> &[f64] {
        &self.averages
    }

    fn cells_along(&self, axis: Axis) -> CellCount {
        cells_along(&self.averages, self.axis, axis)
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

impl<F: Flaw> Godunov<F> {
    /// One forward-Euler step with `ratio` = Δt / Δx and `flux` at the faces.
    fn update(&mut self, ratio: f64, flux: FaceFlux) {
        assert!(ratio > 0.0, "a step moves time forward");
        assert!(largest_magnitude(&self.averages) > 0.0, "the wave speed max |ū| is positive");
        let cells = self.averages.len();
        if F::DEFECT == Defect::NonConservative {
            self.update_quasi_linear(ratio);
            return;
        }
        for face in 0..cells {
            let wrap = face == 0;
            let reach_left = if F::DEFECT == Defect::OffByOneLeftWrap && wrap { 2 } else { 1 };
            let reach_right = usize::from(F::DEFECT == Defect::OffByOneRightWrap && wrap);
            let before = self.averages[(face + cells - reach_left).rem_euclid(cells)];
            let after = self.averages[(face + reach_right).rem_euclid(cells)];
            let swapped = F::DEFECT == Defect::SwappedWrap && wrap;
            let (left, right) = if swapped { (after, before) } else { (before, after) };
            self.fluxes[face] = match flux {
                FaceFlux::Exact => exact_flux(Face { left, right }),
                FaceFlux::AntiDiffusive => {
                    let speed = largest_magnitude(&[left, right]);
                    f64::midpoint(half_square(left), half_square(right))
                        + (right - left) * (0.5 * speed)
                }
                FaceFlux::Antisymmetric => antisymmetric_flux(Face { left, right }),
            };
        }
        for cell in 0..cells {
            let flux_left = self.fluxes[cell];
            let flux_right = self.fluxes[(cell + 1).rem_euclid(cells)];
            let average = self.averages[cell];
            self.averages[cell] = if F::DEFECT == Defect::SignDependent && average < 0.0 {
                average - ratio * flux_right + ratio * flux_left
            } else {
                average - ratio * (flux_right - flux_left)
            };
        }
    }

    /// The quasi-linear upwind update of [`Defect::NonConservative`], from the averages before
    /// the step.
    fn update_quasi_linear(&mut self, ratio: f64) {
        let cells = self.averages.len();
        assert!(cells >= 3, "the update reads three cells");
        let before: Box<[f64]> = self.averages.clone();
        for cell in 0..cells {
            let average = before[cell];
            let upwind = if average >= 0.0 {
                average - before[(cell + cells - 1).rem_euclid(cells)]
            } else {
                before[(cell + 1).rem_euclid(cells)] - average
            };
            self.averages[cell] = average - ratio * average * upwind;
        }
        assert_eq!(before.len(), self.averages.len(), "the update keeps the cells");
    }
}

/// The flux of Burgers' equation, ½ u².
fn half_square(value: f64) -> f64 {
    assert!(value.is_finite(), "a flux is taken of a finite state, not {value}");
    let flux = 0.5 * (value * value);
    assert!(flux >= 0.0, "½ u² is not negative");
    flux
}

/// The flux of [`Defect::ReflectsWithoutNegating`], (`u_L` − `u_R`)(8 + (`u_L` + `u_R`))/16.
///
/// Swapping the states negates it bit for bit, but for the sign of a zero flux: `u_R` − `u_L`
/// is −(`u_L` − `u_R`) exactly, the sum does not depend on the order of its terms, and each
/// rounding is symmetric under negation. A zero flux's sign can change only the sign of a zero
/// difference of fluxes, and that only an average that is −0.
fn antisymmetric_flux(face: Face) -> f64 {
    let Face { left, right } = face;
    assert!(left.is_finite(), "a flux is taken of a finite state, not {left}");
    assert!(right.is_finite(), "a flux is taken of a finite state, not {right}");
    let flux = 0.0625 * (left - right) * (8.0 + (left + right));
    assert!(flux.is_finite(), "the antisymmetric flux of finite states is finite, not {flux}");
    flux
}

/// The two states of a face's Riemann problem.
#[derive(Clone, Copy, Debug)]
struct Face {
    /// The state on the left, `u_L`.
    left: f64,
    /// The state on the right, `u_R`.
    right: f64,
}

/// The flux of the exact solution of the Riemann problem with states `left` and `right`, the
/// value of f(u) = ½u² on x = 0: the least f over [`u_L`, `u_R`] for a rarefaction, the larger of
/// f(`u_L`) and f(`u_R`) for a shock. F(`u_L`, `u_R`) = F(−`u_R`, −`u_L`) bit for bit.
fn exact_flux(face: Face) -> f64 {
    let Face { left, right } = face;
    assert!(left.is_finite(), "a face has a finite left state, not {left}");
    assert!(right.is_finite(), "a face has a finite right state, not {right}");
    let flux = if left <= right {
        if left >= 0.0 {
            half_square(left)
        } else if right <= 0.0 {
            half_square(right)
        } else {
            0.0
        }
    } else {
        let (flux_left, flux_right) = (half_square(left), half_square(right));
        if flux_left >= flux_right { flux_left } else { flux_right }
    };
    assert!(flux >= 0.0, "the exact flux of Burgers' equation is not negative");
    flux
}

#[cfg(test)]
mod tests {
    use super::{Face, exact_flux};

    // Goal: the exact flux is the Godunov flux of Burgers' equation at each kind of face, and
    // mirrors bitwise, F(u_L, u_R) = F(−u_R, −u_L), which the mirror check needs of the control.
    // Method: the states of the M1 plan's Riemann problems and their mirror images, with the
    // fluxes the exact solution gives: f(u_L) for a shock moving right, f(u_R) for one moving
    // left, 0 at a transonic rarefaction, and f of the state nearer 0 at a one-sided one.
    #[test]
    fn the_exact_flux_solves_each_riemann_problem_and_mirrors() {
        let faces: [(f64, f64, f64); 4] =
            [(2.0, 1.0, 2.0), (2.0, -1.0, 2.0), (-1.0, 1.0, 0.0), (1.0, 2.0, 0.5)];
        for (left, right, flux) in faces {
            let computed = exact_flux(Face { left, right });
            assert_eq!(computed.to_bits(), flux.to_bits(), "F({left}, {right}) = {flux}");
            let mirrored = exact_flux(Face { left: -right, right: -left });
            assert_eq!(mirrored.to_bits(), computed.to_bits(), "F mirrors at ({left}, {right})");
        }
        let left_moving = exact_flux(Face { left: 1.0, right: -2.0 });
        assert_eq!(left_moving.to_bits(), 2.0_f64.to_bits(), "a shock moving left takes f(u_R)");
    }
}
