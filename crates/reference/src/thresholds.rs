//! Every test tolerance, as a documented constant (ADR-0007, ADR-0042).
//!
//! Tolerances live here and nowhere else. Each constant's doc comment derives its value from
//! theory or cites its source, and never takes it from the output of the code under test.
//! ADR-20261215-2128 allows two exceptions: the order-2 error ceilings `ERROR_CEILING_PLM_*`,
//! `ERROR_CEILING_BURGERS_PLM_*`, [`ERROR_CEILINGS_EULER_PLM`] and
//! [`ERROR_CEILINGS_SHALLOW_WATER_PLM`], which have no derivation and are measured from
//! `reference`'s own independent PLM controls, and minmod's order shortfall
//! [`ORDER_SHORTFALL_MINMOD`], which is set from minmod's measured ratios. The tests below pin
//! each value, recompute the derivations that have one and re-measure the measured ones. The
//! values serve the reference runs of milestones M0 (ADR-0035) and M0b, and M0's plan's "How
//! the references plug in": linear advection on [0, 1) with N cells, Δx = 1/N, speed |a| = 1 of
//! either sign, the smooth profile u₀(x) = 16 x² (1 − x)² and square pulses. The `*_BURGERS*`
//! margins and [`STEP_RULE_ROUNDING`] serve M1's runs of Burgers' equation
//! ∂u/∂t + ∂(½u²)/∂x = 0 on the same grid, whose time step ν Δx / max |ū| follows the state (the
//! M1 plan, Checks). The conservation and overshoot margins bound the range of each of the three
//! Burgers fluxes, LLF, HLLE and the exact solver, and the overshoot margins count the roundings
//! of each and keep the largest, so none of them depends on the flux a row uses. The
//! `BURGERS_*` constants serve the checks against the exact solution (`crate::burgers`), whose
//! smooth profile is c + b · 16 x² (1 − x)² with c = 1 and b = ½, and its negation. The `*EULER*`
//! margins serve M2's runs of the Euler equations on [0, 1], periodic or with outflow boundaries,
//! at advection's Courant number, with the time step ν Δx / max(|ū| + c) (the M2 plan, Checks).
//! The conservation margins bound the size of each of the fluxes LLF, HLLE and HLLC and keep the
//! largest, so neither depends on the flux a row uses. Of the `EULER_*` constants, all but the
//! rounding of the speed serve the checks against the exact solutions (`crate::euler`), those on
//! the smooth waves `EULER_SMOOTH_*`, `EULER_SIMPLE_WAVE_*` and `EULER_ENTROPY_*`. The
//! `*SHALLOW_WATER*` margins serve M3's runs of the shallow water equations over a bed on [0, 1],
//! at the same Courant number and with the same time step, c = √(gh) (the M3 plan, Checks). They
//! bound the size of the fluxes LLF, HLLE and HLLC, and count the roundings of the bed's source
//! term. Of the `SHALLOW_WATER_*` constants, `SHALLOW_WATER_ANCHOR_UNIT` and those named for the
//! exact averages, moved correctly, the shock position and outflow serve the checks against the
//! exact Riemann solutions (`crate::shallow_water`), and `SHALLOW_WATER_SMOOTH_*`,
//! `SHALLOW_WATER_SIMPLE_WAVE_*` and `SHALLOW_WATER_SHEAR_*` those on the smooth waves over a flat
//! bed (`crate::shallow_water::smooth`). `SHALLOW_WATER_STEADY_*`, `SHALLOW_WATER_SLOPE_*` and
//! `SHALLOW_WATER_WINDOW_SHARE` serve the self-tests of the two solutions over a bed that is not
//! flat. The `MULTI_AXIS_*` constants serve M4's runs of the Euler and the shallow water equations
//! with several active axes (`crate::multi_axis`; the M4 plan, Checks). Such a run is held to 1D's
//! constants too. Those of the signal speeds bound the speed along one axis, whichever it is; that
//! of the step rule holds for the least step over the axes, since a minimum does not round; and
//! that of the bed counts the combinations of registers, which are the same. Of PLM's conservation
//! and of the lake at rest the docs of the `MULTI_AXIS_*` constants and of the lake's say it. The
//! `VORTEX_*` and `OBLIQUE_*` constants serve the moving vortex and the oblique waves
//! (`crate::multi_axis::exact`).
//!
//! Notation: ε is `f64::EPSILON` (2⁻⁵²) and u = ε/2 is the unit round-off, the largest relative
//! error of one rounding. ν is the Courant number, t the end time. FVM is R. J. `LeVeque`'s
//! *Finite Volume Methods for Hyperbolic Problems* (Cambridge University Press, 2002).
//!
//! `reference` uses arithmetic only, with neither `libm` nor `kernels::math`, so the irrational
//! values the checks need are constants here too, each correctly rounded and tested with
//! integer or plain floating-point arithmetic.

use crate::contract::{Limiter, SspRungeKutta};
use crate::euler::RiemannSolver;
use crate::shallow_water::RiemannSolver as WaterSolver;

/// The Courant number ν of the reference runs: Δt = ν Δx / |a|.
///
/// ν = 0.45 = 9/20 is below 1, where upwind with forward Euler is stable and monotone
/// (FVM §4.4), and is not 1, where upwind is an exact shift whose observed order and error
/// collapse to zero. With |a| = 1 the step count t |a| / (ν Δx) = 20 t N / 9 is 5N/9 at
/// t = 1/4 and 2N/3 at t = 3/10, never an integer for N a power of two. So a scheme that never
/// shortens its last step overshoots the end time and fails, where ν = ½ would give the whole
/// step count N/2 at t = 1/4 and let it pass there.
pub const COURANT_NUMBER: f64 = 0.45;

/// The Courant number ν of the runs of Burgers' equation: each step is Δt = ν Δx / max |ū| of the
/// state it starts from.
///
/// The generic checks on Burgers' contract (`crate::checks`) and the checks against its exact
/// solution (`crate::burgers`) run every Burgers row at this ν, so it must keep every row's
/// claims: it lies below the Courant limit of each Burgers row of `crate::combinations::TABLE`,
/// whose least is ⅓, for donor cell with LLF, which is monotone only for ν ≤ ⅓, and for PLM with
/// LLF, which its row proves TVD for ν ≤ ⅓. [`COURANT_NUMBER`]'s 9/20 would break the first
/// claim. ν = 3/10 is not ⅓ itself either: where max |ū| stays at 1 or 2, as on the plateaus of
/// the Riemann problems, the step count t max |ū| N / ν at t = ¼ is 5N/6 or 5N/3, never an
/// integer for N a power of two, so a scheme that never shortens its last step passes the end
/// time, which the step rule fails; at ν = ⅓ it would be 3N/4 or 3N/2, whole numbers.
pub const BURGERS_COURANT_NUMBER: f64 = 0.3;

/// The allowed shortfall δ of the observed order: on the finest pair, `p ≥ p_formal − δ`.
///
/// ADR-0007's default, δ = 0.1 (Rules for writing references). It enters the checks only
/// through [`ERROR_RATIO_FIRST_ORDER`].
pub const ORDER_SHORTFALL: f64 = 0.1;

/// The least error ratio `e_coarse / e_fine` of formal order 1 on resolutions N and 2N.
///
/// p ≥ 1 − δ is `e_coarse / e_fine ≥ 2^(1 − δ)` = 2^0.9, written without a logarithm. The value
/// is 2^0.9 correctly rounded, m · 2⁻⁵² with m = 8 404 014 066 019 090: the one m for which
/// (2m − 1)¹⁰ < 2⁵³⁹ < (2m + 1)¹⁰. The test checks that exactly, with 576-bit integers of
/// `u64` limbs, and also through the residual c¹⁰ − 2⁹ against
/// [`ERROR_RATIO_RESIDUAL_TOLERANCE`], which both neighbouring `f64` values fail.
pub const ERROR_RATIO_FIRST_ORDER: f64 = 1.866_065_983_073_614_8;

/// The tolerance on the residual c¹⁰ − 2⁹ that tests [`ERROR_RATIO_FIRST_ORDER`].
///
/// A chosen tolerance, not a separating bound: half of 2560 ε, a lower bound on the change
/// that one ulp of c makes in c¹⁰ near the root. On [1, 2) the ulp is ε, and where c¹⁰ ≈ 2⁹ it
/// moves c¹⁰ by about 10 c⁹ ε = 10 · 2⁹ ε / c, more than 2560 ε because c < 2 (about 2744 ε
/// for this c). Half of 2560 ε is 1280 ε = 5 · 2⁻⁴⁴
/// ≈ 2.84e-13. A correctly rounded c can have an exact residual up to about 10 c⁹ ε / 2
/// ≈ 1372 ε, and the computed c¹⁰ = ((c²)²)² · c² can err by up to about 9u relative (the
/// rounding of c² enters it five times, of c⁴ twice), about 2300 ε at c¹⁰ ≈ 2⁹. So the
/// residual test does not prove correct rounding: the exact test of
/// [`ERROR_RATIO_FIRST_ORDER`] does. The residual test, the plan's named check, asserts that c
/// passes and that both neighbours fail.
pub const ERROR_RATIO_RESIDUAL_TOLERANCE: f64 = 1280.0 * f64::EPSILON;

/// The factor on the first-order error ceiling: the L1 error at time t is at most this times
/// t D ‖u₀″‖₁.
///
/// The order-1 ceilings of Burgers' equation, of the Euler equations and of the shallow water
/// equations are this times their own derived leading errors. It is also the margin of every
/// measured order-2 ceiling (`ERROR_CEILING_PLM_*`, `ERROR_CEILING_BURGERS_PLM_*`,
/// [`ERROR_CEILINGS_EULER_PLM`] and [`ERROR_CEILINGS_SHALLOW_WATER_PLM`]) over its control's
/// largest error, and the tolerance on either side within which the self-tests hold the
/// controls to the derived errors of donor cell and of Fromm's scheme.
/// [`MOVED_CORRECTLY_CEILING_COEFFICIENT`] holds its square. Shallow water's transverse momentum
/// over a bump may leave its derived value by this less 1 of the error of the depth
/// (`crate::shallow_water::crossflow`).
///
/// The modified equation of upwind is `u_t + a u_x = D u_xx + O(Δx²)`, with the numerical
/// diffusion D = |a| Δx (1 − ν) / 2 (FVM §8.6). So the leading error at time t is t D u₀″
/// shifted by a t, with L1 norm t D ‖u₀″‖₁ ([`SMOOTH_CURVATURE_L1_NORM`]). The factor 1.5 leaves
/// room for the higher-order terms, which are smaller by O(Δx), and fails a scheme with twice
/// the diffusion, whose leading error is twice the leading term.
pub const ERROR_CEILING_FACTOR: f64 = 1.5;

/// The L1 norm ‖u₀″‖₁ over [0, 1) of the second derivative of the smooth profile.
///
/// u₀ = 16 x² (1 − x)², so u₀′ = 32 x (1 − x)(1 − 2x) and u₀″ = 32 (6x² − 6x + 1). u₀″ changes
/// sign at x = ½ ± s with s² = 1/12 (s = √3/6), and u₀′ vanishes at 0 and 1 and is odd about ½,
/// so ‖u₀″‖₁ = 4 u₀′(½ − s) = 4 · 32 · (¼ − s²) · 2s = 64√3/9, whose square is 12288/81. The
/// value is 64√3/9 correctly rounded, m · 2⁻⁴⁹ with 8 ≤ c < 16, exactly when
/// (2m − 1)² · 81 < 3 · 2¹¹² < (2m + 1)² · 81. The test checks that in `u128`.
pub const SMOOTH_CURVATURE_L1_NORM: f64 = 12.316_805_742_712_017;

/// The moved-correctly ratio: the L1 distance to the exact solution is at most this fraction
/// of the L1 distance from the initial data to the exact solution.
///
/// The pulse of width w = 0.15 moves by s = |a| t = 0.3, twice its width. A no-op scheme has
/// ratio 1. A scheme that moves the pulse the wrong way or at half speed leaves it where it
/// does not overlap the exact one, so its ratio is near 1, lowered only by the smearing of
/// its jumps (above 0.8 for upwind at half speed). Upwind smears each of the pulse's two
/// jumps (see [`MOVED_CORRECTLY_CEILING_COEFFICIENT`]): its distance E satisfies
/// E² ≈ 8 (1 − ν)/π · s Δx h² for a pulse of height h, against the initial distance 2 w h.
/// With π replaced by 3 (which raises E) that is a ratio of 0.39 at N = 32, falling as N grows.
/// ½ separates the two.
pub const MOVED_CORRECTLY_RATIO: f64 = 0.5;

/// The absolute L1 ceiling of the moved-correctly check, as the coefficient K in
/// (E / h)² ≤ K · s · Δx.
///
/// E is the L1 distance to the exact solution, h the pulse height and s = |a| t the shift.
/// Upwind acts on a jump like the diffusion D = |a| Δx (1 − ν) / 2 of its modified equation
/// (FVM §8.6): a jump of height h becomes an error function of variance 2 D t, at L1
/// distance 2 h √(D t / π) from the jump. The pulse has two jumps, so E ≈ 4 h √(D t / π) and
/// (E / h)² ≈ 8 (1 − ν)/π · s Δx. The squared form needs no square root, which `reference`
/// cannot take. With [`ERROR_CEILING_FACTOR`] on E, and π replaced by 3, which raises the
/// ceiling by under 5 % and keeps K rational, so that its test is exact,
/// K = (3/2)² · 8 (1 − ν)/3 = 33/10 at ν = 9/20. The ceiling falls like
/// √Δx, so from N = 64 on it is tighter than [`MOVED_CORRECTLY_RATIO`], which bounds E by
/// 0.15 h at every N. It does not catch everything: a scheme with exactly twice the diffusion
/// doubles (E / h)², to about 2.8 · s Δx by the estimate above, and stays under it; the smooth
/// profile's error ceiling ([`ERROR_CEILING_FACTOR`]) catches that scheme. The periodic check
/// moves a pulse across x = 0 and compares it with its exact shift by [`MOVED_CORRECTLY_RATIO`]
/// and this ceiling, which zero-gradient ghosts fail. One shared flux at x = 0 that reads a cell
/// one off conserves mass, and as measured its ratios of 0.48, 0.31 and 0.21 and its (E / h)² of
/// 2.2, 1.9 and 1.8 · s Δx at N = 32, 64 and 128 pass both, the ratio at N = 32 by a thin margin
/// below ½; no test pins that it passes. So periodic boundaries also select translation
/// invariance, bitwise, which fails that wrap whatever the periodic check does
/// (`reference::advection`).
pub const MOVED_CORRECTLY_CEILING_COEFFICIENT: f64 = 3.3;

/// The conservation constant `C_mass`: `|M_end − M_0| ≤ C_mass · ε · scale · steps`.
///
/// M = Σ ū Δx is a compensated sum and scale = Σ |ū⁰| Δx. One forward-Euler step in
/// flux-difference form is ūᵢ ← ūᵢ − δᵢ, with δᵢ = (Δt / V)(A F(i + ½) − A F(i − ½)). Each
/// face has one flux, so the fluxes and their roundings cancel in Σ δᵢ. What remains per cell:
/// the rounding of the new average, at most u |ūᵢ|, and the k roundings of δᵢ (the difference,
/// and the products with A/V, Δt and the stage weight: k = 4), at most k u |δᵢ|. The LLF flux
/// of linear advection is a times the upwind average, so Σ |δᵢ| ≤ 2ν Σ |ūᵢ|, and upwind with
/// ν ≤ 1 never increases Σ |ū| Δx. A step thus changes M by at most (1 + 2kν) u · scale. Each
/// of the two compensated sums errs by at most (2u + O(N u²)) · scale (Higham, *Accuracy and
/// Stability of Numerical Algorithms*, 2nd ed., §4.3), at most 4u · scale · steps for both. In
/// all, (5 + 2kν)/2 · ε · scale · steps, which is 6.5 at ν = 1 and k = 4. `C_mass` = 8 allows
/// one rounding more than counted (k = 5 gives 7.5), not two (8.5). A leak of 10⁻⁶ of the mass
/// per step is more than 10⁸ times larger.
pub const CONSERVATION_CONSTANT: f64 = 8.0;

/// The maximum principle's round-off margin: every average stays within
/// [min ū⁰ − η, max ū⁰ + η], with η = this · ε · max |ū⁰| · steps.
///
/// Derived like [`CONSERVATION_CONSTANT`], at the reference runs' [`COURANT_NUMBER`]. In exact
/// arithmetic an upwind step is the convex combination (1 − ν) ūᵢ + ν ūᵢ₋₁ (for a > 0), within
/// the previous range. The computed average differs from it by three kinds of rounding, each
/// measured against M = max |ū|:
///
/// - the rounding of the new average, at most u M;
/// - the k = 4 roundings of δᵢ, at most k u |δᵢ|, with |δᵢ| = ν |ūᵢ − ūᵢ₋₁| ≤ 2ν M;
/// - the roundings of the two face fluxes. Unlike in the mass, they do not cancel per cell. The LLF
///   flux `F = ½ (a u_L + a u_R) − ½ s (u_R − u_L)`, with s = |a|, errs by at most j u |a| M with j
///   = 5. In units of u |a| M: the half sum weighs its two products ½ each and its sum 1 (2 in
///   all), the half difference weighs its difference 1 and its product with s 1 (2 in all), and the
///   final subtraction weighs 1. Δt / Δx times the two fluxes adds at most 2jν u M.
///
/// A convex combination does not amplify an earlier excursion, so the excursions of the steps
/// add: η ≤ (1 + 2(k + j)ν)/2 · ε · M · steps to first order in ε, which is 4.55 at ν = 0.45.
/// No sum is involved, since the comparisons are exact. 6 allows up to k + j = 12 roundings
/// (5.9), three more than counted, not 13 (6.35). It does not cover ν = 1, where the same count
/// gives 9.5: a scheme checked at ν = 1 must round less, as the shift scheme's whole-cell steps
/// do.
pub const OVERSHOOT_CONSTANT: f64 = 6.0;

/// The step-count round-off factor: a scheme takes at least ⌈Q (1 − this)⌉ steps, where Q is
/// the computed quotient t |a| / (ν Δx).
///
/// Q carries three roundings (t |a|, ν Δx and the quotient) and its product with 1 − 4ε one
/// more, a relative error of at most 4u. A correct scheme computes its step ν Δx / |a| with
/// about as many roundings, so its step may be up to 4u longer, and its count up to 4u lower,
/// than the exact ones. 4ε = 8u covers both, so a correct scheme passes when the exact quotient
/// is a whole number. The factor lowers the bound by a step only when Q lies within 4ε Q above
/// a whole number. The reference runs' quotients, 20 t N / 9 at |a| = 1, ν = 9/20
/// ([`COURANT_NUMBER`]), t = 1/4 or 3/10 and N a power of two, lie at least 1/9 from a whole
/// number on either side: their fractional parts are 1/9 to 8/9 at t = 1/4, and 1/3 or 2/3 at
/// t = 3/10. The test pins both sides for N = 32 to 4096.
///
/// The same factor bounds the count from above, at ⌈Q (1 + this)⌉: a correct step may be up
/// to 4u shorter than the exact one, so its count up to 4u higher, and 1 + 4ε covers that with
/// Q's own 4u. When the exact quotient is a whole number, the bound leaves room for the one
/// short step that rounding may add.
///
/// Neither bound counts the drift of a clock advanced by adding the step n times, about n u / 2
/// relative, so both hold for a quotient that is a whole number or further than that drift
/// from one, as the reference runs' are.
pub const STEP_COUNT_ROUNDING: f64 = 4.0 * f64::EPSILON;

/// The rounding bound of the exact cell averages: each is within this · N · ε of the exact
/// average, on N cells, N a power of two and at least 4.
///
/// `reference::advection` computes the averages in cell units, where a cell's edges are k − φ
/// and k + 1 − φ for a whole k below N and φ in [0, 1). N is a power of two, so a scaling by N
/// or 1/N is exact. Each edge is one subtraction of a value at most N, so it errs by at most u N.
///
/// - A pulse's ends scaled by N are exact, and the copies a period before and after add or subtract
///   N, one rounding, at most u (N + 1) where they meet the cell. The average is 1 minus the parts
///   of the cell outside the pulse. Each part is a difference of a cell edge and a pulse end, which
///   carry u N and u (N + 1), and rounds once more, by u: 2u N + 2u. The two parts, the two
///   subtractions from 1 and the sum of the three copies, of which at most two are not zero, give
///   at most 4u N + 7u, which is at most 3N ε = 6u N for N ≥ 4.
/// - The smooth profile's average is a Taylor sum about the cell's midpoint m with half-width h ≈
///   1/(2N). An edge divided by N errs by at most u, so m, rounded once more, errs by at most 2u,
///   which moves u₀(m) by at most 2u · max |u₀′|, with max |u₀′| = 16√3/9 < 3.1 at ½ ± √3/6: 6.2u.
///   Evaluating u₀(m) = 16 (m (1 − m))², at most 1, adds at most 5u. The h² term is at most 4/(3N²)
///   times the curvature 6m² − 6m + 1, which is at most 1 in magnitude and errs by at most 27u (12u
///   from m, through its slope of at most 6, and 15u from its four roundings), so the term errs by
///   at most 2.3u from the curvature, 1.5u from h (which errs by at most 1.125u, u from each edge
///   and u/N from their difference, halved) and 0.4u from its own roundings, at N = 4 and less
///   above. The h⁴ term is below 10⁻³ and its error far below u. The two additions, of values at
///   most 1.1, add 2.2u. In all 18u. The cell across the wrap weights two such means by φ and 1 − φ
///   and adds its four roundings: 22u, which is at most 3N ε = 6u N for N ≥ 4.
///
/// 4 covers the 3 counted and the comparison's own roundings, 8u N in all: the conversion of a
/// rational average or of the mass 8/15 to `f64`, u, and the compensated sum of N averages of at
/// most 1 in the mass test (`sum_compensated`), which errs by at most (2u + O(N u²)) N, below
/// 3u on their mean for N up to 2¹². The checks
/// compare L1 distances of order 10⁻³ and more, so this bound matters only to the tests of the
/// averages themselves.
pub const EXACT_AVERAGE_ROUNDING: f64 = 4.0;

/// The allowed shortfall δ of the observed order of PLM with the minmod limiter: on the finest
/// pair, `p ≥ 2 − δ`.
///
/// Set, not derived, as ADR-20261215-2128 (rule 6) allows: the override per test of ADR-0007's
/// default that minmod's rows need, on N = 64, 128 and 256; MC and van Leer keep
/// [`ORDER_SHORTFALL`]. Minmod's slope is one of the one-sided differences over the whole
/// profile, and its observed order approaches 2 slowly: the plan measured finest-pair ratios
/// of 3.646 (SSP-RK2) and 3.660 (SSP-RK3) at 128/256, below 2^1.9 = 3.732 and above
/// 2^1.8 = 3.482, and `reference`'s own controls give the same (`crate::checks::plm`). It
/// enters the checks only through [`ERROR_RATIO_SECOND_ORDER_MINMOD`].
pub const ORDER_SHORTFALL_MINMOD: f64 = 0.2;

/// The least error ratio `e_coarse / e_fine` of formal order 2 with δ = [`ORDER_SHORTFALL`], on
/// resolutions N and 2N.
///
/// p ≥ 2 − δ is `e_coarse / e_fine ≥ 2^1.9`. 2^1.9 = 2 · 2^0.9, and doubling is exact, so the
/// value is 2 · [`ERROR_RATIO_FIRST_ORDER`], m · 2⁻⁵¹ with the same m = 8 404 014 066 019 090:
/// the one m for which (2m − 1)¹⁰ < 2⁵³⁹ < (2m + 1)¹⁰, as (c · 2⁵²)¹⁰ = 2⁵³⁹ for c = 2^1.9 too.
/// The test checks that exactly, and through the residual c¹⁰ − 2¹⁹ against
/// [`ERROR_RATIO_SECOND_ORDER_RESIDUAL_TOLERANCE`], which both neighbouring `f64` values fail.
pub const ERROR_RATIO_SECOND_ORDER: f64 = 3.732_131_966_147_229_6;

/// The tolerance on the residual c¹⁰ − 2¹⁹ that tests [`ERROR_RATIO_SECOND_ORDER`].
///
/// Chosen as [`ERROR_RATIO_RESIDUAL_TOLERANCE`] is: half of a lower bound on the change that one
/// ulp of c makes in c¹⁰ near the root. On [2, 4) the ulp is 2ε, and where c¹⁰ ≈ 2¹⁹ it moves
/// c¹⁰ by about 10 c⁹ · 2ε = 20 · 2¹⁹ ε / c, more than 5 · 2¹⁹ ε because c < 4. Half of that is
/// 5 · 2¹⁸ ε = 1 310 720 ε, which is 2¹⁰ times [`ERROR_RATIO_RESIDUAL_TOLERANCE`]: c is twice the
/// first-order ratio, so c¹⁰ and its computed residual are exactly 2¹⁰ times theirs. Like that
/// one, it does not prove correct rounding, which the exact test does; it asserts that c passes
/// and that both neighbours fail.
pub const ERROR_RATIO_SECOND_ORDER_RESIDUAL_TOLERANCE: f64 = 1_310_720.0 * f64::EPSILON;

/// The least error ratio `e_coarse / e_fine` of formal order 2 with δ =
/// [`ORDER_SHORTFALL_MINMOD`], on resolutions N and 2N: PLM with minmod.
///
/// p ≥ 2 − 0.2 is `e_coarse / e_fine ≥ 2^1.8 = 2^(9/5)`. The value is 2^1.8 correctly rounded,
/// m · 2⁻⁵¹ with m = 7 841 222 384 935 200: the one m for which (2m − 1)⁵ < 2²⁶⁹ < (2m + 1)⁵,
/// as (c · 2⁵²)⁵ = 2⁹ · 2²⁶⁰. The test checks that exactly, in 576-bit integers, and through the
/// residual c⁵ − 2⁹ against [`ERROR_RATIO_MINMOD_RESIDUAL_TOLERANCE`].
pub const ERROR_RATIO_SECOND_ORDER_MINMOD: f64 = 3.482_202_253_184_496_5;

/// The tolerance on the residual c⁵ − 2⁹ that tests [`ERROR_RATIO_SECOND_ORDER_MINMOD`].
///
/// Half of a lower bound on the change that one ulp of c makes in c⁵ near the root: on [2, 4)
/// the ulp is 2ε, and where c⁵ ≈ 2⁹ it moves c⁵ by about 5 c⁴ · 2ε = 10 · 2⁹ ε / c, more than
/// 5 · 2⁸ ε = 1280 ε because c < 4. Half of that is 640 ε. The computed c⁵ = (c²)² · c errs by up
/// to about 4u relative, 1024 ε at c⁵ ≈ 2⁹, so this does not prove correct rounding either: the
/// exact test does, and this one asserts that c passes and that both neighbours fail.
pub const ERROR_RATIO_MINMOD_RESIDUAL_TOLERANCE: f64 = 640.0 * f64::EPSILON;

/// The L1 norm ‖u₀‴‖₁ over [0, 1) of the third derivative of the smooth profile.
///
/// From u₀″ = 32 (6x² − 6x + 1) of [`SMOOTH_CURVATURE_L1_NORM`], u₀‴ = 192 (2x − 1), which is
/// odd about ½ and linear, so ‖u₀‴‖₁ = 2 ∫₀^½ 192 (1 − 2x) dx = 2 · 192 · ¼ = 96.
pub const SMOOTH_THIRD_DERIVATIVE_L1_NORM: f64 = 96.0;

/// The leading term of Fromm's L1 error with SSP-RK2 on the smooth profile at t = 1/4, as the
/// coefficient of Δx²: the error is about this · Δx².
///
/// Fromm is PLM with the unlimited central slope (Δ⁻ + Δ⁺)/2. Its semi-discrete modified
/// equation is `u_t + a u_x = +(a Δx² / 12) u_xxx + O(Δx³)`, a phase lead: it averages the
/// semi-discrete Lax–Wendroff term `−(a Δx² / 6) u_xxx` and the Beam–Warming term
/// `+(a Δx² / 3) u_xxx`, and its symbol gives the phase speed 1 + θ²/12. SSP-RK2 is exact to
/// z²/2 in z = Δt λ, so its leading time error is the z³/6 term, which for advection adds the
/// dispersion `a ν² Δx² u_xxx / 6` with the same sign. So the leading error at time t is
/// t |a| Δx² (1/12 + ν²/6) u₀‴, shifted by a t, with L1 norm t |a| (1/12 + ν²/6) ‖u₀‴‖₁ Δx².
/// At |a| = 1, t = 1/4, ν = 9/20 ([`COURANT_NUMBER`]) and ‖u₀‴‖₁ = 96
/// ([`SMOOTH_THIRD_DERIVATIVE_L1_NORM`]) that is
/// 24 (1/12 + 81/2400) = 281/100. The plan measured 2.76 at N = 256. No row runs Fromm, which
/// is not TVD: the self-tests hold `reference`'s own control to this term
/// ([`ERROR_CEILING_FACTOR`] on either side), which anchors the controls that the measured
/// ceilings come from.
pub const FROMM_ERROR_COEFFICIENT_SSP_RK2: f64 = 2.81;

/// The leading term of Fromm's L1 error with SSP-RK3 on the smooth profile at t = 1/4, as the
/// coefficient of Δx².
///
/// As [`FROMM_ERROR_COEFFICIENT_SSP_RK2`], but SSP-RK3 is exact to z³/6, so its time error is
/// O(Δx³) and the leading term is the spatial one, t |a| ‖u₀‴‖₁ Δx² / 12 = 24/12 = 2. The plan
/// measured 1.97 at N = 256.
pub const FROMM_ERROR_COEFFICIENT_SSP_RK3: f64 = 2.0;

/// The error ceiling of PLM with minmod and SSP-RK2 on the smooth profile at t = 1/4, with
/// |a| = 1, as the coefficient of Δx²: every L1 error on N = 64, 128 and 256 is at most
/// this · Δx².
///
/// Measured, as ADR-20261215-2128 allows for an order-2 ceiling where no derivation exists. The
/// limited schemes have no closed-form error: minmod's slope is one of the one-sided
/// differences over the whole profile, and MC and van Leer clip near the extrema. One ceiling
/// cannot serve the three limiters, since one that admits minmod admits a scheme with twice
/// Fromm's dispersion ([`FROMM_ERROR_COEFFICIENT_SSP_RK2`]). The value is
/// [`ERROR_CEILING_FACTOR`] times the largest error · N² of `reference`'s own PLM control
/// (`crate::checks::plm`, written independently of `kernels` and held to Fromm's derived
/// error by the same code) over those resolutions and both signs of a, rounded up to two
/// decimals. So it fails the control with twice its error, as the first-order ceiling fails
/// twice the diffusion. Provenance: measured on 2026-12-15, and re-measured on every run by
/// `measured_ceilings_match_their_controls`, which fails if the control's error moves the
/// rounded value. The control's largest error · N² was 15.600846, at N = 256; 1.5 times that
/// is 23.401269.
pub const ERROR_CEILING_PLM_MINMOD_SSP_RK2: f64 = 23.41;

/// The error ceiling of PLM with minmod and SSP-RK3, measured as
/// [`ERROR_CEILING_PLM_MINMOD_SSP_RK2`] is. The control's largest error · N² was 14.861759;
/// 1.5 times that is 22.292638.
pub const ERROR_CEILING_PLM_MINMOD_SSP_RK3: f64 = 22.30;

/// The error ceiling of PLM with van Leer and SSP-RK2, measured as
/// [`ERROR_CEILING_PLM_MINMOD_SSP_RK2`] is. The control's largest error · N² was 6.976813;
/// 1.5 times that is 10.465219.
pub const ERROR_CEILING_PLM_VAN_LEER_SSP_RK2: f64 = 10.47;

/// The error ceiling of PLM with van Leer and SSP-RK3, measured as
/// [`ERROR_CEILING_PLM_MINMOD_SSP_RK2`] is. The control's largest error · N² was 5.855443;
/// 1.5 times that is 8.783164.
pub const ERROR_CEILING_PLM_VAN_LEER_SSP_RK3: f64 = 8.79;

/// The error ceiling of PLM with MC and SSP-RK2, measured as
/// [`ERROR_CEILING_PLM_MINMOD_SSP_RK2`] is. The control's largest error · N² was 5.400029;
/// 1.5 times that is 8.100043.
pub const ERROR_CEILING_PLM_MC_SSP_RK2: f64 = 8.11;

/// The error ceiling of PLM with MC and SSP-RK3, measured as
/// [`ERROR_CEILING_PLM_MINMOD_SSP_RK2`] is. The control's largest error · N² was 4.027542;
/// 1.5 times that is 6.041313.
pub const ERROR_CEILING_PLM_MC_SSP_RK3: f64 = 6.05;

/// The conservation constant of one stage of PLM with an SSP Runge–Kutta integrator: a step
/// of s stages changes the mass by at most s · this · ε · scale, as [`CONSERVATION_CONSTANT`]
/// bounds one upwind step.
///
/// Derived like [`CONSERVATION_CONSTANT`], at ν ≤ ½, the largest Courant number at which PLM is
/// TVD. A stage computes the combination γ₁ S₁ + γ₂ S₂ + γ₃ S₃ of the low-storage registers
/// (Shu–Osher's convex combination of u⁰ and the last stage), with non-negative weights that sum
/// to 1, and then subtracts the increment δᵢ = β (Δt / V)(A F(i + ½) − A F(i − ½)), β ≤ 1. Per
/// stage, in units of u · scale:
///
/// - the combination: each weight rounds once (SSP-RK3's ⅓ and ⅔ are not dyadic), at most 1 in all
///   since the weights sum to 1; the products, at most 1; and the two additions, at most 2;
/// - the rounding of the new average, 1;
/// - the k = 4 roundings of δᵢ, at most k u |δᵢ|. The fluxes and their roundings cancel in Σ δᵢ as
///   in one upwind step. In Harten's form δᵢ = Cᵢ Δ⁻ᵢ (for a > 0) with Cᵢ ≤ 2ν
///   ([`OVERSHOOT_CONSTANT_PLM_STAGE`]), so Σ |δᵢ| ≤ 2ν Σ |Δ⁻ᵢ| ≤ 4ν Σ |ūᵢ|: 4kν;
/// - the two compensated sums of the check, 4, counted in every stage rather than once.
///
/// In all, (9 + 4kν)/2 · ε · scale per stage, which is 8.5 at ν = ½ and k = 4. 10 allows one
/// rounding more than counted in δᵢ (k = 5 gives 9.5), or the two more of a combination that
/// also accumulates into S₂ (9.5), not two more in δᵢ (k = 6 gives 10.5). The S₂
/// accumulation S₂ + δ S₁ is the 3S* form's second register (`kernels::integrator`); SSP-RK2
/// and SSP-RK3 in Shu–Osher form need only S₁ and S₃.
pub const CONSERVATION_CONSTANT_PLM_STAGE: f64 = 10.0;

/// The maximum principle's round-off margin per stage of PLM with an SSP Runge–Kutta
/// integrator, as [`OVERSHOOT_CONSTANT`] is of one upwind step.
///
/// A step of s stages lets every average leave [min ū⁰, max ū⁰] by at most
/// s · this · ε · max |ū⁰| more. The total-variation check uses the same per-cell bound
/// (`crate::checks::invariants`).
///
/// Derived like [`OVERSHOOT_CONSTANT`], at ν ≤ ½. In exact arithmetic, with the slopes as
/// computed, one stage's Euler step is ūᵢ − Cᵢ Δ⁻ᵢ for a > 0 (mirrored for a < 0), with
/// Cᵢ = ν (1 + σᵢ / (2Δ⁻ᵢ) − σᵢ₋₁ / (2Δ⁺ᵢ₋₁)) and Δ⁺ᵢ₋₁ = Δ⁻ᵢ. In Sweby's region σ / Δ lies in
/// [0, 2], so Cᵢ lies in [0, 2ν] ⊂ [0, 1] and the step is a convex combination of ūᵢ and ūᵢ₋₁
/// (Harten 1983; Sweby 1984). The stage is a convex combination of such steps and earlier
/// stages, so it does not amplify an earlier excursion, and the excursions of the stages add.
/// What one stage adds, in units of u M with M = max |ū|:
///
/// - the combination of the registers, 4, and the rounding of the new average, 1, as counted in
///   [`CONSERVATION_CONSTANT_PLM_STAGE`];
/// - the k = 4 roundings of δᵢ, with |δᵢ| = Cᵢ |Δ⁻ᵢ| ≤ 2ν · 2M: 4kν;
/// - the two fluxes: each errs by j u |a| M with j = 5 for the LLF flux, as counted in
///   [`OVERSHOOT_CONSTANT`], and HLLE, which for advection rounds three times, and by u |a| M from
///   the rounding of its face state ūᵢ ± σᵢ/2, which lies between the neighbouring averages up to
///   round-off. Δt / Δx times the two adds 2(j + 1)ν;
/// - the slope: σ / Δ can exceed 2 by r relative roundings, so Cᵢ can fall to −rνu and the step
///   leaves the convex hull by at most rνu |Δ⁻ᵢ| ≤ 2rνu M. Minmod, MC and the kernels' van Leer,
///   computed as 2a/(1 + a/b) with a the difference of smaller magnitude and b the other, meet the
///   bound 2 min(|Δ⁻|, |Δ⁺|) on |σ| exactly, as computed from the rounded differences
///   (`kernels::limiter`), so only the rounding of the differences counts: r = 1. The positive
///   control's van Leer (`crate::checks::plm`) takes the textbook form 2Δ⁻Δ⁺/(Δ⁻ + Δ⁺), with three
///   roundings of its own where the product is normal, and the bound covers it: r = 4. The product
///   is subnormal in the leading tail of the pulse runs, where its rounding errs by at most 2⁻¹⁰⁷⁵
///   in absolute terms. A product below 2⁻¹⁰⁷⁵ rounds to 0 and gives the slope 0, so where the
///   error counts, |Δ⁻ + Δ⁺| ≥ 2√(Δ⁻Δ⁺) ≥ 2⁻⁵³⁷ and the slope lies at most about 2⁻⁵³⁷ above the
///   bound on |σ|, far below ε M, so this constant still covers it.
///
/// In all, with r = 4, (5 + (4k + 2(j + 1) + 2r)ν)/2 = (5 + 36ν)/2 · ε · M per stage, which is
/// 11.5 at ν = ½ (10.6 at [`COURANT_NUMBER`]). 12 allows one rounding more in each flux (38ν:
/// 12), not two (40ν: 12.5).
pub const OVERSHOOT_CONSTANT_PLM_STAGE: f64 = 12.0;

/// The conservation constant `C_mass` of one donor-cell step with forward Euler for Burgers'
/// equation: `|M_end − M_0| ≤ this · ε · scale · steps`.
///
/// The scale is N M Δx, with M the largest max |ū| of the states the run passes through, the
/// initial one included (`crate::checks`).
///
/// Derived like [`CONSERVATION_CONSTANT`], with another scale: Burgers' fluxes are quadratic in
/// the states, so its increments are bounded by M, not by Σ |ū⁰|. Each face has one flux, so the
/// fluxes and their roundings cancel in Σ δᵢ, whichever of LLF, HLLE and the exact solver
/// computes them. What remains per cell, in units of u M with M the max |ū| of the step's state:
///
/// - the rounding of the new average, 1;
/// - the k = 4 roundings of δᵢ = (Δt / Δx)(F(i + ½) − F(i − ½)), at most k u |δᵢ|. At face states
///   in [−M, M] each of the three fluxes lies in [−½M², 3/2 M²]: the exact flux in [0, ½M²]; LLF's
///   ½ (f(`u_L`) + f(`u_R`)) − ½ s (`u_R` − `u_L`), with max(|`u_L`|, |`u_R`|) ≤ s ≤ M, at its
///   extremes −½M² (`u_L` = −M, `u_R` = M) and 3/2 M² (`u_L` = M, `u_R` = −M); and HLLE's from −½
///   `u_R` |`u_L`| at a transonic rarefaction to ½ (`u_L`² + `u_L` |`u_R`| + `u_R`²) at a shock. So
///   |F(i + ½) − F(i − ½)| ≤ 2M², and with Δt / Δx = ν / M, |δᵢ| ≤ 2ν M: 2kν.
///
/// Summed over the N cells and the steps, the scale N M bounds both. Each of the two compensated
/// sums of the check errs by at most (2u + O(N u²)) N M, 4u · scale for both, as in
/// [`CONSERVATION_CONSTANT`]. In all (5 + 2kν)/2 · ε · scale · steps, 6.5 at ν = 1 and k = 4,
/// the same count as advection's. 8 allows one rounding more than counted (k = 5 gives 7.5), not
/// two (8.5).
pub const CONSERVATION_CONSTANT_BURGERS: f64 = 8.0;

/// The conservation constant of one stage of PLM with an SSP Runge–Kutta integrator for
/// Burgers' equation.
///
/// With the scale of [`CONSERVATION_CONSTANT_BURGERS`], a step of s stages changes the mass by
/// at most s · this · ε · scale.
///
/// Derived like [`CONSERVATION_CONSTANT_PLM_STAGE`], at ν ≤ ½, in units of u M per cell: the
/// combination of the registers, 4; the new average, 1; the two compensated sums, 4, counted in
/// every stage; and the k = 4 roundings of δᵢ = β (Δt / Δx)(F(i + ½) − F(i − ½)), β ≤ 1, with
/// |δᵢ| ≤ 2ν M as in [`CONSERVATION_CONSTANT_BURGERS`], since a stage of a TVD scheme stays in
/// the range of the step's state up to round-off, and so do its face states: 2kν. In all
/// (9 + 2kν)/2 · ε · scale per stage, 6.5 at ν = ½ and k = 4. 7.5 allows two roundings more
/// than counted, in δᵢ (k = 6 gives 7.5) or the two of a combination that also accumulates into
/// S₂ (7.5), not three (8).
pub const CONSERVATION_CONSTANT_BURGERS_PLM_STAGE: f64 = 7.5;

/// The maximum principle's round-off margin of one donor-cell step with forward Euler for
/// Burgers' equation, as [`OVERSHOOT_CONSTANT`] is for advection.
///
/// Every average stays within the initial range widened by η = this · ε · max |ū⁰| · steps.
/// The total-variation and entropy checks use the same per-cell bound (`crate::checks`).
///
/// Derived like [`OVERSHOOT_CONSTANT`], at advection's [`COURANT_NUMBER`], 9/20. The count grows
/// with ν, so it also bounds the Burgers runs at [`BURGERS_COURANT_NUMBER`], below it. In exact
/// arithmetic each of the three fluxes puts a donor-cell step in Harten's incremental form
/// ūᵢ + Cᵢ₊½ (ūᵢ₊₁ − ūᵢ) − Dᵢ₋½ (ūᵢ − ūᵢ₋₁), with λ = Δt / Δx = ν / M,
/// Cᵢ₊½ = λ (fᵢ − Fᵢ₊½) / (ūᵢ₊₁ − ūᵢ) and Dᵢ₋½ = λ (fᵢ − Fᵢ₋½) / (ūᵢ − ūᵢ₋₁), both in [0, ν]:
///
/// - LLF's are ½ λ (s − a) and ½ λ (s + a), with a = ½ (`u_L` + `u_R`) and |a| ≤ s ≤ M;
/// - HLLE's are −λ b⁻ (b⁺ − a) / W and λ b⁺ (a − b⁻) / W, with b⁻ ≤ a ≤ b⁺ and |b⁻|, b⁺ ≤ M;
/// - the exact flux is f(u*) for a u* between the face states: the least f between them at a
///   rarefaction, `u_L` ≤ `u_R`, and the largest at a shock, `u_L` > `u_R`, which gives both
///   coefficients their sign; and |f(u*) − f(`u_L`)| and |f(u*) − f(`u_R`)| are at most M |`u_R` −
///   `u_L`|.
///
/// So at ν ≤ ½, Cᵢ₊½ + Dᵢ₋½ ≤ 1 and the new average is a convex combination of ūᵢ₋₁, ūᵢ and
/// ūᵢ₊₁, within their range. Whether the step is also monotone at a row's ν, as the entropy
/// check needs, is the row's own claim (`crate::combinations`). The computed average
/// differs from the exact step's, in units of u M with M = max |ū|, by:
///
/// - the rounding of the new average, 1;
/// - the k = 4 roundings of δᵢ, with |δᵢ| ≤ 2ν M ([`CONSERVATION_CONSTANT_BURGERS`]): 2kν;
/// - the roundings of the two face fluxes, which do not cancel per cell. Each errs by at most j u
///   M², and Δt / Δx = ν / M times the two adds 2jν. With face states p = |`u_L`| and q = |`u_R`|,
///   at most M:
///   - the exact flux, ½ `u_L`², ½ `u_R`² or 0, rounds its square once: j = ½;
///   - LLF, `(f_L + f_R) · ½ − (u_R − u_L) · (½ s)`: the two squares and their sum, halved, ½ (½ +
///     ½ + 1) = 1; the jump, at most 2M, and its product with ½ s ≤ ½M, 1 + 1; and the final
///     subtraction, |F| ≤ 3/2 M²: j = 4.5, reached at a shock p = q = M;
///   - HLLE in the weighted form `(f_L w_L + f_R w_R) + (u_R − u_L) w_J` of `kernels::riemann`,
///     with `w_L` = b⁺/W, `w_R` = −b⁻/W, `w_J` = −(`w_L` `w_R`) W and W = b⁺ − b⁻: j = 11.
///     - At a shock, `u_L` = p and `u_R` = −q, F = ½ (p²+pq+q²). Each product f w carries 4
///       roundings (the square, W, the division, the product) and their sum one, which gives 5u
///       (p³+q³)/(2W), that is 5/2 u (p²−pq+q²). The jump term, pq, carries 7: the two divisions,
///       `w_L` `w_R` and its product with W, 4; W's own rounding once, since `w_L` `w_R` W = −b⁺ b⁻
///       / W; the jump and the last product, 2. The final addition adds u |F|. In all 3u (p²+q²)
///       plus 5u pq, at most 11 u M², at p = q = M.
///     - At a transonic rarefaction, `u_L` = −p and `u_R` = q, F = −½ pq, and the same count gives
///       10u pq.
///     - Where both states have one sign, b⁻ or b⁺ is 0, one weight is exactly 1 and the others 0,
///       and F is one side's flux, ½ u M².
///     - The textbook form (b⁺ `f_L` − b⁻ `f_R` + b⁺ b⁻ (`u_R` − `u_L`)) / W rounds less: at a
///       shock 3u (p²+q²) plus 3u pq, at most 9 u M², and at a rarefaction 6u pq.
///
/// A step that is such a convex combination does not amplify an earlier excursion, so the
/// excursions of the steps add:
/// η ≤ (1 + 2(k + j)ν)/2 · ε · M · steps, counting the flux that rounds most, HLLE's: with
/// k + j = 15, 7.25 at ν = 0.45. 9 allows k + j = 18 (8.6), three roundings more than counted,
/// not 19 (9.05).
pub const OVERSHOOT_CONSTANT_BURGERS: f64 = 9.0;

/// The maximum principle's round-off margin per stage of PLM with an SSP Runge–Kutta integrator
/// for Burgers' equation, as [`OVERSHOOT_CONSTANT_PLM_STAGE`] is for advection.
///
/// Derived like [`OVERSHOOT_CONSTANT_PLM_STAGE`], for a row whose stage, in exact arithmetic,
/// keeps every average within the range of the averages it starts from at the row's Courant
/// number, as its TVD claim says. Each row derives that limit for its flux
/// (`crate::combinations`), and it may come out below M0b's ½ for PLM. The count is taken at
/// ν = ½ and grows with ν, so it holds at any limit up to ½. What one stage adds, in units of
/// u M:
///
/// - the combination of the registers, 4, and the rounding of the new average, 1;
/// - the k = 4 roundings of δᵢ, with |δᵢ| ≤ 2ν M ([`CONSERVATION_CONSTANT_BURGERS_PLM_STAGE`]):
///   2kν;
/// - the two fluxes, each with its own j u M² ([`OVERSHOOT_CONSTANT_BURGERS`]: ½ exact, 4.5 LLF, 11
///   HLLE), and the error of its two face states through the flux's Lipschitz constant ℓ M in each
///   argument. A face state lies within (r + 1) u M of one in Sweby's region: its own rounding, u
///   M, and the slope's excess. As in [`OVERSHOOT_CONSTANT_PLM_STAGE`] the slope can exceed its
///   bound 2 min(|Δ⁻|, |Δ⁺|) by r relative roundings, r = 4 for the textbook van Leer of
///   `reference`'s control and 1 for the others, which moves the face state by at most r u
///   min(|Δ⁻|, |Δ⁺|) ≤ r u M: a slope is not zero only between two differences of one sign, whose
///   sum |ūᵢ₊₁ − ūᵢ₋₁| is at most 2M. The Lipschitz constants are ℓ = 1 for the exact flux, whose
///   derivatives are f′ = u or 0; ℓ = 2 for LLF with the local speed s = max(|`u_L`|, |`u_R`|),
///   whose derivative in `u_L` is ½ (`u_L` + s) − ½ (`u_R` − `u_L`) ∂s/∂`u_L`, at most ½ (M + M) +
///   M; and ℓ = 3/2 for HLLE, whose derivative at a shock is p + ½ q in `u_L` and −(½ p + q) in
///   `u_R`. Δt / Δx = ν / M times the two fluxes adds 2(j + 2ℓ(r + 1))ν.
///
/// In all (5 + wν)/2 · ε · M per stage with w = 2k + 2(j + 2ℓ(r + 1)): w = 60 for HLLE, the
/// largest (j + 2ℓ(r + 1) = 11 + 15 = 26), against 57 for LLF (4.5 + 20) and 29 for the exact
/// flux (½ + 10). That is 17.5 at ν = ½ (11.5 at [`BURGERS_COURANT_NUMBER`]). 18 allows one more
/// rounding in each flux (w = 62: 18), not two (w = 64: 18.5).
pub const OVERSHOOT_CONSTANT_BURGERS_PLM_STAGE: f64 = 18.0;

/// The step rule's round-off factor, relative to τ + t.
///
/// Each step of a Burgers run but the last is within this · (τ + t) of τ = ν / (N max |ū|),
/// the step ν Δx / max |ū| of the state it starts from, with t the time the step ends at; the
/// last is at most τ + this · (τ + t) long.
///
/// N max |ū| is exact, N being a power of two (`crate::checks::Case`), so the check's τ rounds
/// once, u τ. A correct scheme computes its step with up to 4u τ, as [`STEP_COUNT_ROUNDING`]
/// allows; its clock rounds once when it adds the step, u t; and the check's difference of the
/// two times once more, u τ to first order. In all 6u τ + u t = 3ε τ + ½ ε t, within
/// 4ε (τ + t) = 8u τ + 8u t, which leaves two roundings of the step to spare. A step 1/9 shorter or
/// twice longer than τ, as the self-tests' flawed schemes take, is more than 10¹¹ times further off
/// than that, even at their shortest τ, N = 128 and max |ū| = 2, against t = ¼.
pub const STEP_RULE_ROUNDING: f64 = 4.0 * f64::EPSILON;

/// The conservation constant of one donor-cell step with forward Euler for the Euler equations,
/// for each of the five totals.
///
/// `|M_end − M_0 − inflow| ≤ this · ε · N M_k Δx · steps`, with the inflow t (`F_far,L` −
/// `F_far,R`) on an outflow run, whose far states stay as they started
/// (`crate::checks::invariants`), and 0 on a periodic one.
///
/// The scales `M_k` bound the magnitude of each variable. With R the largest density, S the
/// largest |u| + c, V₁ and V₂ the largest transverse speeds and P the largest pressure of the
/// averages that the run passes through, they are R for ρ, R S for the normal momentum, R V₁ and R
/// V₂ for the transverse ones, and P/(γ − 1) + R (S² + V₁² + V₂²) for E. A total whose scale is 0
/// may not change at all.
///
/// Derived like [`CONSERVATION_CONSTANT_BURGERS`], at ν ≤ ½, above the runs'
/// [`COURANT_NUMBER`], since the count grows with ν. Each face has one flux, so the fluxes and
/// their roundings cancel in Σ δᵢ, whichever of LLF, HLLE and HLLC computes them, and only their
/// size enters. In units of u `M_k` per cell:
///
/// - the rounding of the new average, 1, and the two compensated sums of the check, 4;
/// - the k = 4 roundings of δᵢ = (Δt / Δx)(F(i + ½) − F(i − ½)). Let s ≤ S be the largest |u| + c
///   of the state that the step starts from. Then Δt / Δx ≤ ν / s and |F| ≤ φ s `M_k`, with the
///   scales of that state, which are at most the run's. So |δᵢ| ≤ 2φν `M_k`: 2kφν;
/// - what an outflow run adds, at most 4 (below).
///
/// **The bound φ.** Here R, S, P and `M_k` are those of the state that the step starts from, so
/// that S is its s. Let every fan bound be at most β S in magnitude, with β = 2. The bounds of the
/// plan (Guermond and Popov 2016) can exceed every cell's |u| + c, most where a shock runs into
/// thin gas: at the initial jumps of the plan's Riemann problems by at most 1.49, on Sod's
/// (tested below). Rusanov's speed has β = 1.
///
/// - The physical flux of a state is at most S `M_k`: ρu² + p ≤ ρ (u² + c²/γ), and |u| p ≤ c E, as
///   ½γm² − m + 1/(γ − 1) > 0 for every Mach number m, so |u| (E + p) ≤ (|u| + c) E. For a state
///   whose ρ, u, v, w and p come from different cells, as a reconstructed one's do, it is at most 2
///   S `M_k`, since p ≤ R S²/γ.
/// - LLF and HLLE average the two physical fluxes with weights that sum to 1 and add at most ½ β S
///   |`U_R` − `U_L`| ≤ β S `M_k`: φ = 2 + β.
/// - HLLC, where 0 lies between `S_L` and S* (the other side is its mirror image). With a = −`S_L`,
///   q = `ρ_L` (`u_L` + a) ≤ (1 + β) R S and h = a S*/(a + S*) ≤ ½ β S, its star state has the
///   density q/(a + S*) and the pressure p* = `p_L` + q (`u_L` − S*), which is not negative when
///   the bounds hold the fan (Batten et al. 1997), and the fluxes are
///   - q S*/(a + S*) for ρ, and that times `v_L` or `w_L` for the transverse momenta: φ = 1 + β;
///   - `p_L` + q (`u_L` − h) for the normal momentum: φ = 1/γ + (1 + β)(1 + ½β);
///   - (S*/(a + S*)) (`E_L` (`u_L` + a) + `u_L` `p_L`) + h p* for E: φ = (1 + β) + 1/γ + ½β (1/γ +
///     1 + β).
///
/// The last is the largest, below 8 at β = 2 for every γ > 1. So φ = 8.
///
/// **An outflow run.** The check compares it only for the n steps in which nothing can have
/// reached a face, n ≤ N/2 for donor cell and N ≥ 32. Per step, in units of u N `M_k`:
///
/// - the fluxes of the two faces, which do not cancel. Each is the flux of a uniform state, in
///   which the scheme's roundings (HLLC's are the most, about 25 in its star state and 8 in the
///   conversion to ρ, u, v, w and p) and those of the check's own flux, about 8, stay below 64 u s
///   `M_k`, with s the speed that sets the step, since the far state is one of its cells: 2ν · 64/N
///   ≤ 2;
/// - the clock, which rounds once per step, u t, and so moves the inflow N t |`F_far,L` −
///   `F_far,R`| ≤ 2 N t S `M_k` by 2 t S u N `M_k`. While the speed at each step is at least S/2, t
///   S ≤ 2νn/N ≤ ν: at most 1;
/// - the check's products and differences, 6 t S per run, at most 6/N per step: 0.2.
///
/// Those counts take V₁² + V₂² ≤ S², since the pressure is a difference of energies that hold the
/// transverse motion. In all (9 + 2kφν)/2 · ε, which is 20.5 at ν = ½ and k = 4. 25 allows one
/// rounding more than counted (k = 5 gives 24.5), not two (28.5).
///
/// β, V₁² + V₂² ≤ S² and the speed's range are assumptions on the run. Where a run breaks them
/// the round-off may exceed the margin and a correct scheme fail; no flaw passes by it.
pub const CONSERVATION_CONSTANT_EULER: f64 = 25.0;

/// The conservation constant of one stage of PLM with an SSP Runge–Kutta integrator for the
/// Euler equations.
///
/// With the scales of [`CONSERVATION_CONSTANT_EULER`], a step of s stages changes each total by
/// at most s · this · ε · N `M_k` Δx beyond its inflow.
///
/// Derived like [`CONSERVATION_CONSTANT_EULER`], at ν ≤ ½, with these differences:
///
/// - the combination of the registers, 4, as in [`CONSERVATION_CONSTANT_PLM_STAGE`];
/// - β = 3, since a reconstructed face state can pair a neighbour's high pressure with a low
///   density: φ = (1 + β) + 1/γ + ½β (1/γ + 1 + β) < 12.5;
/// - the averages inside a step are not seen by the check, and the Euler equations have no maximum
///   principle to bound them. Their scales are taken to be at most 5/4 of those of the averages
///   between steps, a factor on the combination and the new average;
/// - a stage's flux is at most φ S′ `M_k`′, with S′ and `M_k`′ of the averages that the stage
///   starts from, while Δt / Δx ≤ ν / s has the speed s of the step's start. (S′/s)(`M_k`′/`M_k`),
///   with `M_k` the run's, multiplies δᵢ and is taken to be at most 3/2. It can exceed 1, as in the
///   first step from a jump at rest, where the gas starts to move within the step;
/// - an outflow run adds at most 7: the 3.2 of a donor-cell step, and the drift of the far states,
///   which the combination rounds by at most 4u per stage. After j stages the relative drift is 4j
///   u, which changes a physical flux by at most 7 times as much of S `M_k`. Summed over the two
///   faces and the ns stages it is 28ν (ns)² u `M_k`, or 28ν ns/N ≤ 3.5 per stage in units of u N
///   `M_k`, since a stage carries data two cells, so that 2ns ≤ N/2.
///
/// In all (5 · 5/4 + 4 + 7 + 2kφν · 3/2)/2 · ε per stage, which is 46.2 at ν = ½ and k = 4,
/// rounded up. 50 covers that, and not one rounding more in δᵢ (k = 5 gives 55.5).
///
/// β = 3 and the factors 5/4 and 3/2 are unverified assumptions on the run: no proof and no test
/// here bounds them. As there, a run that breaks one may fail a correct scheme; no flaw passes by
/// it.
pub const CONSERVATION_CONSTANT_EULER_PLM_STAGE: f64 = 50.0;

/// The round-off factor of the largest signal speed max(|ū| + c) of a state of the Euler
/// equations.
///
/// Two correct computations of it from the same averages differ by at most this · W, with W =
/// max(|ū| + c E/e) over the cells and e = p/(γ − 1) the internal energy
/// (`crate::checks::euler`). The wave-speed bound may lie that far below `reference`'s speed,
/// and a step may differ from ν Δx over it by that share of W beside [`STEP_RULE_ROUNDING`].
///
/// The pressure p = (γ − 1)(E − ½|m|²/ρ) is a difference, so its relative error grows with the
/// kinetic energy K over e; the factor E/e = 1 + K/e carries that. In units of u:
///
/// - `reference` takes K by 4 roundings (the squares, their two sums, the division), so p errs by 2
///   and 4K/e relative to itself (γ − 1 is exact for γ in (1, 2]), and c² = γp/ρ by 2 more. The
///   root halves that, and `reference`'s own, by Newton's iteration, adds 1.5: c errs by (2K/e +
///   3.5) c. The velocity rounds once, and the sum |u| + c once: 2 |u| + 4.5 c E/e;
/// - a scheme may take the velocities as products with 1/ρ, and K from their squares, by 8
///   roundings, and its root rounds once: 3 |u| + 5 c E/e.
///
/// Together at most 9.5 W. 6ε = 12u leaves 2.5 to spare. A bound without c, or a step twice too
/// long, is off by a share of S of order 1, more than 10¹³ times further for a W of up to 10 S.
pub const EULER_SPEED_ROUNDING: f64 = 6.0 * f64::EPSILON;

/// The conservation constant of one donor-cell step with forward Euler for the shallow water
/// equations, for each of the totals of h, hu and hv.
///
/// `|M_end − M_0 − inflow| ≤ this · ε · N M_k Δx · steps`, with the inflow of
/// [`CONSERVATION_CONSTANT_EULER`]. The scales `M_k` bound the magnitude of each variable. With H
/// the largest depth, S the largest |u| + c, V the largest |v| and B the largest |b| of the
/// averages that the run passes through, they are H for h, S (H + B) for the normal momentum and H
/// V for the transverse one. B enters since the source reads the level h + b, whose rounding grows
/// with the bed's own height. The bed's own total has the scale B, and is held closer than this by
/// [`SHALLOW_WATER_BED_ROUNDING`].
///
/// Derived like [`CONSERVATION_CONSTANT_EULER`], at ν ≤ ½, in units of u `M_k` per cell:
///
/// - the rounding of the new average, 1, and the two compensated sums of the check, 4;
/// - the k = 4 roundings of δᵢ, 2kφν, with |F| ≤ φ s `M_k`;
/// - what an outflow run adds, at most 3: the fluxes of the two faces, each the flux of a uniform
///   state, in which the scheme's roundings (HLLE's are about 11, and HLLC's of hv, its flux of h
///   times v = hv/h, 2 more) and those of the check's own flux, about 6, stay below 32: 2ν · 32/N ≤
///   1; the clock, 1; and the check's products, 6/N ≤ 0.2;
/// - nothing for the source. The normal momentum is held over a flat bed only, where donor cell has
///   one state per cell and h* = h, so that the source is the difference of two equal numbers, and
///   0.
///
/// **The bound φ.** Let every fan bound be at most β S in magnitude, with β = 2: the M3 plan found
/// its chord's bound below twice the larger |u| + c on 200 000 random pairs of states, an
/// observation and not a proof. Rusanov's speed has β = 1.
///
/// - The physical flux of a state is at most S `M_k`: |hu| ≤ S H, |hu v| ≤ S H V, and hu² + ½gh² =
///   h (u² + ½c²) ≤ S² H.
/// - LLF and HLLE average the two physical fluxes with weights that sum to 1 and add at most ½ β S
///   |`U_R` − `U_L`|, which is at most β S `M_k`. So φ = 1 + β = 3.
/// - HLLC's fluxes of h and hu are HLLE's, and that of hv is its flux of h, at most φ S H, times
///   the v of one side, at most V. So φ holds for it too.
///
/// In all (5 + 3 + 2kφν)/2 · ε, which is 10 at ν = ½ and k = 4. 12 allows one rounding more than
/// counted (k = 5 gives 11.5), not two (13).
///
/// β and the range of the speed are assumptions on the run, as for Euler: a run that breaks one may
/// fail a correct scheme; no flaw passes by it.
pub const CONSERVATION_CONSTANT_SHALLOW_WATER: f64 = 12.0;

/// The conservation constant of one stage of PLM with an SSP Runge–Kutta integrator for the shallow
/// water equations.
///
/// With the scales of [`CONSERVATION_CONSTANT_SHALLOW_WATER`], a step of s stages changes each
/// total by at most s · this · ε · N `M_k` Δx beyond its inflow.
///
/// Derived like it, at ν ≤ ½, with the differences of [`CONSERVATION_CONSTANT_EULER_PLM_STAGE`]:
///
/// - the combination of the registers, 4;
/// - β = 3, and a face state takes h, u and v from different cells, so that its flux is at most h
///   (u² + ½c²) ≤ 3/2 S² H: φ = 3/2 + β = 4.5, and HLLC's flux of hv, its flux of h times a face
///   state's v, is within it as in a donor-cell step;
/// - the averages inside a step are at most 5/4 of those between steps, a factor on the new average
///   and on the sums, 5 · 5/4, and a stage's flux is at most 3/2 of what the step's speed allows, a
///   factor on δᵢ and on the source;
/// - an outflow run adds at most 4: the 2.2 of a donor-cell step, and the drift of the far states,
///   4j u after j stages, which changes a physical flux by at most 3 times as much of S `M_k`: 12ν
///   ns/N ≤ 1.5, with 2ns ≤ N/2;
/// - **the source's rounding.** Over a flat bed the source
///
///   S = (½g `h*_hi`² − ½g `h*_lo`²) − ½g(`h_hi` + `h_lo`)((`h_hi` + `b_hi`) − (`h_lo` + `b_lo`))
///
///   is 0 in exact arithmetic, and what is left of it is round-off. A cell keeps it, as the source
///   is not shared by two cells. With ½gh² ≤ ½ S² H, in units of u S² (H + B): the two pressures by
///   at most 3 roundings each, 3, and their difference, ½; the centred product by 3, 1.5, its two
///   levels, 1 each times gh ≤ S², 2, and their difference, ½. Those are 7.5, times ν and 3/2:
///   5.6;
/// - one rounding more for adding the source: to the flux difference, which is one in δᵢ, 2φν · 3/2
///   = 6.75, or to the average, 5/4. The larger counts.
///
/// In all (5 · 5/4 + 4 + 4 + 5.6 + 6.75 + 2kφν · 3/2)/2 · ε per stage, which is 26.8 at ν = ½ and
/// k = 4, rounded up. 28 covers that, and not one rounding more in δᵢ (k = 5 gives 30.2).
///
/// β = 3 and the factors 5/4 and 3/2 are unverified assumptions on the run: no proof and no test
/// here bounds them. As there, a run that breaks one may fail a correct scheme; no flaw passes by
/// it.
pub const CONSERVATION_CONSTANT_SHALLOW_WATER_PLM_STAGE: f64 = 28.0;

/// The round-off factor of the largest signal speed max(|ū| + √(gh̄)) of a state of the shallow
/// water equations.
///
/// Two correct computations of it from the same averages differ by at most this · S, with S the
/// speed itself. The wave-speed bound may lie that far below `reference`'s speed, and a step may
/// differ from ν Δx over it by that share beside [`STEP_RULE_ROUNDING`].
///
/// Unlike Euler's pressure ([`EULER_SPEED_ROUNDING`]), gh is a product, so nothing cancels. In
/// units of u:
///
/// - `reference` rounds the velocity once, gh once, which the root halves, and its own root, by
///   Newton's iteration, adds 1.5; the sum |u| + c rounds once: 2 |u| + 3c;
/// - a scheme may take the velocity as a product with 1/h, by 2 roundings, and its root rounds
///   once: 3 |u| + 2.5c.
///
/// Together at most 5.5 S. 4ε = 8u leaves 2.5 to spare. A bound without c, or a step twice too
/// long, is off by a share of S of order 1, more than 10¹⁴ times further.
pub const SHALLOW_WATER_SPEED_ROUNDING: f64 = 4.0 * f64::EPSILON;

/// How far the height of the bed in a cell may move per stage, relative to the largest |b|.
///
/// The bed has no flux and no source: every flux of it is a multiple of the difference b* − b* of
/// one number and itself, so 0. Donor cell with forward Euler keeps it bit for bit. An SSP
/// Runge–Kutta integrator combines registers that hold the same bed: SSP-RK2's average rounds once,
/// and SSP-RK3's last combination, ⅓ b + ⅔ b, by 3 (each weight and its product, which count by
/// their share, 2, and the sum, 1), beside ⅔ of the 1.75 of its second, ¾ b + ¼ b. That is 4.2u per
/// step of 3 stages. 2ε = 4u per stage holds it whatever a register's weights are, since a
/// combination of two registers rounds at most 4 times: two products, by weights that are rounded
/// themselves, count 2 together, and the sum and a third term 1 each.
///
/// A scheme that moves the bed at all moves it by a share of its differences of order ν per step.
pub const SHALLOW_WATER_BED_ROUNDING: f64 = 2.0 * f64::EPSILON;

/// How far a lake at rest may move per stage, relative to its level η₀: 12 units of 2⁻⁵³.
///
/// After n steps of s stages |h + b − η₀| ≤ n s · this · η₀ and |hu| ≤ n s · this · η₀ c₀, with c₀
/// = √(gη₀) (`crate::checks::lake`). ADR-0007 asks for a few ULP a step. The factor is derived for
/// the scheme that the M3 plan's Numerics describe, hydrostatic reconstruction with the flux LLF or
/// HLLE, at [`COURANT_NUMBER`] and over a bed of at most half the level. HLLC's fluxes of h and hu
/// are HLLE's, so it holds for HLLC too.
///
/// **What one step introduces.** In exact arithmetic the step keeps the lake. With e the error of h
/// + b over η₀ and q that of hu over c₀ η₀, in units of u, one forward-Euler step from a lake adds:
///
/// - to e, 1 + ν: the new average rounds once. Of the depths `h*_K` = `h_K` − (b* − `b_K`) of a
///   face one is exact, since its b* is its own bed, and the other rounds b* − `b_K` and the
///   difference, by at most 1 together, as the two add up to `h_K`. The mass flux is ½ s times the
///   difference of the two, on two faces;
/// - to q, 10ν. At each face, half the difference of its two pressures ½gh*², which the flux has
///   beside the cell's own: ½ for the depths' 1, and ½ · 2 · 3 · ½ for at most 3 roundings of each
///   pressure of at most ½gη₀²; and the flux's own roundings, HLLE's 5 of a pressure (LLF's are 2),
///   2.5. That is 4.5 per face. Then the difference of the fluxes and that of the source's
///   pressures, ½ each. The second part of the source is 0, as donor cell has one state per cell.
///
/// So (1.45, 4.5) per step at ν = 9/20. PLM's face states add their own roundings: each depth and
/// bed rounds once, 1 together, and the two slopes, which are opposite, by 6 roundings of a slope
/// of at most 0.05 η₀, 0.3. The two depths h* of a face then differ by up to 2 · 1.3 + 1 = 3.6. One
/// stage adds 1 + 3.6ν = 2.6 to e. To q it adds ν times: per face ½ · 3.6 + 1.5 + 2.5 = 5.8; the
/// two differences, 1; and the source's second part, whose two levels differ by 2 (1.3 + 1) = 4.6.
/// Those are 17.2ν = 7.7. The weights of an SSP Runge–Kutta step sum to 1 over the stages, so a
/// step adds that much once, and to e the roundings of the registers, h's and b's together: 1 for
/// SSP-RK2 and 4.2 for SSP-RK3 ([`SHALLOW_WATER_BED_ROUNDING`]). So (3.6, 7.7) and (6.8, 7.7).
///
/// **What the later steps make of it.** An error is carried on by the step linearised about the
/// lake. Summed over the steps, and over the errors of all the cells, each with the sign that hurts
/// most, the build-up of donor cell's step is at most 7.4 per step for donor cell's errors, 13.9
/// for SSP-RK2's and 17.1 for SSP-RK3's, over the bump of half the level and the step of 3/7 of it,
/// which are the check's two beds under the lower of their two levels.
/// `m3_margins_match_their_derivations` computes those, at N = 32 and 64 for 2N steps. At N = 128,
/// the check's finest grid, the same computation, done once and too slow for that test, gives 7.6,
/// 14.2 and 17.6. Under the higher level, 1, the errors build up less: computed once at N = 32, 64
/// and 128, to at most 7.0, 13.2 and 16.5. Beside them the initial depth η₀ − b rounds once, which
/// grows to at most 1.4, and the check's own sum h + b once. So donor cell stays below 7.6 n + 2.4
/// ≤ 12 n.
///
/// PLM's own step is not linear, since its limiter is not, and no proof and no test here bounds how
/// it carries errors on: that it builds them up to at most 3/2 of what donor cell's does is an
/// assumption. With it SSP-RK2 stays below 21.3 n + 2.4 ≤ 24 n and SSP-RK3 below 26.4 n + 2.4 ≤ 36
/// n. A run that breaks it may fail a correct scheme; no flaw passes by it.
///
/// **Several active axes.** The lake over a hill (`crate::multi_axis`) is held to d times this for
/// d active axes, on the check's grids of 32 × 16 and 32 × 64 cells and at the Courant number
/// [`MULTI_AXIS_COURANT_SHARE`] of the limit: 9/20 for donor cell and 9/40 for PLM with d = 2. At
/// rest the difference and the source along an axis change h and the momentum along that axis
/// alone. So one step adds the above to e once per axis, 2 (1 + ν) for donor cell and 2 (1 + 3.6ν)
/// and the registers' for PLM, and to each momentum what it adds in 1D, 10ν or 17.2ν. Built up by
/// donor cell's step linearised about the lake, as above, these are at most 17.7 per step for donor
/// cell, 18.5 for SSP-RK2 and 24.4 for SSP-RK3, largest on 32 × 64 over the bump under its lower
/// level, for as many steps as the runs take. The rounding of the initial depth grows to at most
/// 2.8, and the check's own sum adds 1. So donor cell stays below 21.5 n ≤ 24 n, and PLM, with the
/// 3/2 assumed above, below 31.6 n ≤ 48 n and 40.4 n ≤ 72 n. Those figures were computed once:
/// `m4_margins_match_their_derivations` recomputes them on 16 × 16 cells, where they are 12.6, 12.9
/// and 16.8. **It is derived for these grids only.** In 1D the build-up levels off as the cells
/// grow in number, and on these grids it does not: computed once on 64 × 64, donor cell's is 21.3,
/// and with the rest, which is no smaller there than 3.8, that is above 24 n at n = 1.
///
/// A centred source without the hydrostatic step gives |hu|/√g = 0.016 at N = 64 (the M3 plan,
/// Checks), more than 10¹⁰ times this bound after 200 stages.
pub const SHALLOW_WATER_LAKE_ROUNDING: f64 = 6.0 * f64::EPSILON;

/// The share of a row's Courant limit at which its runs with several active axes step.
///
/// The limit for d active axes is the row's own over d
/// ([`Row::courant_limit_for`](crate::combinations::Row::courant_limit_for)). 9/10 of it is ν =
/// 9/20 for donor cell and 9/40 for PLM with two active axes, and 3/10 and 3/20 with three, so dν
/// is 9/10 or 9/20. It lies below the limit, so that no round-off in the step passes it, and as
/// near to it as 1D's [`COURANT_NUMBER`] lies to PLM's ½. The conservation constants of several
/// axes count on it: at the whole limit PLM's roundings for Euler would pass
/// [`CONSERVATION_CONSTANT_EULER_PLM_STAGE`].
pub const MULTI_AXIS_COURANT_SHARE: f64 = 0.9;

/// The conservation constant of one donor-cell step for the Euler equations with several active
/// axes, up to three, on a periodic box.
///
/// `|M_end − M_0| ≤ this · ε · N M_k ΔV · steps` for a box of N cells of volume ΔV. The scales are
/// those of [`CONSERVATION_CONSTANT_EULER`], with `S_b` the largest |`u_b`| + c along the axis b in
/// place of S, V₁ and V₂: R for ρ, R `S_b` for the momentum along b, and P/(γ − 1) + R times the
/// sum of the three `S_b`² for E. Each is at least the 1D scale of the flux along any one axis, so
/// the bound φ = 8 holds for each.
///
/// Derived like it, at dν = 9/10 ([`MULTI_AXIS_COURANT_SHARE`]). The update subtracts d increments
/// δ, each at most 2φν `M_k`. In units of u `M_k` per cell:
///
/// - the roundings of the d sums. The last is the new average, 1. The ones before it are no
///   averages of the run, but the old average less j < d increments, at most 1 + 2φνj: 5.8 and 10.6
///   with d = 3 and ν = 3/10. In all 17.4;
/// - the two compensated sums of the check, 4;
/// - the k = 4 roundings of each increment, 2kφ dν = 57.6.
///
/// Half of the sum, 39.5 with d = 3, rounded up; with d = 2 it is 35.4. 40 allows no rounding more
/// in δ (k = 5 gives 46.7). A PLM stage, by the count of [`CONSERVATION_CONSTANT_EULER_PLM_STAGE`]
/// at dν = 9/20 and without what an outflow run adds, comes to 48.6 with d = 3, which that constant
/// covers, so it has none of its own.
///
/// The assumptions are those of the constants for 1D. A run that breaks one may fail a correct
/// scheme; no flaw passes by it.
pub const MULTI_AXIS_CONSERVATION_CONSTANT_EULER: f64 = 40.0;

/// The conservation constant of one donor-cell step for the shallow water equations with two active
/// axes, on a periodic box.
///
/// Used as [`MULTI_AXIS_CONSERVATION_CONSTANT_EULER`] is, with the scales of
/// [`CONSERVATION_CONSTANT_SHALLOW_WATER`]: H for h and `S_b` (H + B) for the momentum along b,
/// with `S_b` the largest |`u_b`| + c along that axis. The momenta are held over a flat bed only,
/// where donor cell's source is 0.
///
/// Derived like it, with φ = 3 and ν = 9/20. In units of u `M_k` per cell: the sum after the first
/// increment, 1 + 2φν = 3.7, and the new average, 1; the check's sums, 4; and the k = 4 roundings
/// of each increment, 2kφ dν = 21.6. Half of the sum is 15.2, rounded up. 16 allows no rounding
/// more in δ (k = 5 gives 17.9). A PLM stage, by the count of
/// [`CONSERVATION_CONSTANT_SHALLOW_WATER_PLM_STAGE`] at dν = 9/20, comes to 22.2, as each momentum
/// has the source of one axis, and that constant covers it.
pub const MULTI_AXIS_CONSERVATION_CONSTANT_SHALLOW_WATER: f64 = 16.0;

/// How much the averages of the vortex may change when the quadrature's nodes are doubled: at most
/// this share of the smallest error that a control has on the same grid (the M4 plan,
/// `m4-reference-vortex`).
///
/// A chosen bound: it leaves the measured ceilings and the error ratios three digits that do not
/// depend on the quadrature, where [`ERROR_CEILING_FACTOR`] leaves them half.
pub const VORTEX_QUADRATURE_SHARE: f64 = 1.0e-3;

/// The residual of the balance laws on the vortex, over a cell of width ⅛ and an interval of ⅛ in
/// time, per volume of the cell: at most this, for each conserved variable.
///
/// The residual is Ū(t + ⅛) − Ū(t) + Σₐ (F̄ₐ,high − F̄ₐ,low), as Δt/Δx = 1, of means over the cell
/// and over its faces and the interval. For cells inside r < R it is that of polynomials, so two
/// errors are left:
///
/// - **the quadrature's,** below 3 · 10⁻¹⁵ in all. Each mean takes the rule of eight nodes, exact
///   to degree 15, on 8 parts along each of its two directions. Within ¼ of a part's middle, along
///   one coordinate or the time made complex, |B| ≤ 3½, and no variable or flux passes 10⁸. By
///   Taylor's series the rule misses the mean over a part of half-width 1/128 by at most 2 · 10⁸
///   (1/32)¹⁶/(1 − 1/32) < 1.8 · 10⁻¹⁶, for each direction of each of six means;
/// - **the rounding's.** A node's offset from the centre errs by at most 4u along each axis. The
///   largest and steepest flux is (E + p)u, at most 8.8 and with a gradient of at most 71, by the
///   product rule from the largest gradients of ρ, p, u and v, so a flux errs by at most 2 · 4 · 71
///   u, and by its own roundings, at most 20u of 8.8. The shares add up to 1 within 4u, and the
///   compensated sum adds 2u. So the four means of a flux err by less than 800u each, and the two
///   of a variable by less.
///
/// 6 · 800 u = 2400 ε, rounded up to a power of 2. A flux with the wrong γ or half the gravity
/// leaves more than 10⁹ times this in some cell.
pub const VORTEX_BALANCE_ROUNDING: f64 = 4096.0 * f64::EPSILON;

/// How far the error of a scheme on the vortex in the plane (z, x) may lie from that in (x, y), as
/// a share of it, at N = 32.
///
/// The two runs solve the same problem, turned. A correct scheme adds the differences along the
/// axes in the order x, y, z in both, so only the order of the sums differs, and the averages by
/// round-off: some 150 stages, each of some 10 ε of values below 8, are below 3 · 10⁻¹², where the
/// smallest error of a control is 8 · 10⁻³. The share of that is below 10⁻⁹. A scheme that takes
/// full steps along the axes x, y, z in turn has another error in each plane, since (z, x) turned
/// into (x, y) takes them in the other order. Measured once, with donor cell and PLM for Euler,
/// each limiter, integrator and flux: the two errors differ by at least 3.4 · 10⁻³ of the one in
/// (x, y), and by at least 1.3 · 10⁻² if the scheme takes the axes in turn in (z, x) alone. 10⁻³
/// separates them from round-off. `a_control_split_by_axis_fails_the_order` of
/// `crate::multi_axis` holds that donor cell with LLF, split in (z, x) alone, fails it.
pub const VORTEX_PLANE_SHARE: f64 = 1.0e-3;

/// The rounding of the averages of an oblique wave over the cells of a grid with N cells along each
/// of its d axes: each average of f is within this · `N^d` ε of the exact one, f = 16z² (1 − z)².
///
/// An average is 8/15 plus `N^d` times a d-th difference of P (`crate::multi_axis`), at the sums of
/// whole multiples of 1/N and a shift that is a multiple of 1/16, so the fractions z are exact. P
/// is 8/15 B₆(z) in 2D and 8/105 B₇(z) in 3D, by Horner's rule: every partial value is at most 3½,
/// and the roundings of all of them keep B₆ within 12u and B₇ within 17u, so P within 7.5u and
/// 1.5u. The weights of the difference add up to 4 in 2D and to 8 in 3D in magnitude, so it errs by
/// at most 30u or 12u. With `N^d` that is at most 15 `N^d` ε, and the sum with 8/15 adds less than
/// ε. 16 covers both.
///
/// On the largest grids, N = 128 in 2D and N = 32 in 3D, that is 5.8 · 10⁻¹¹ and 1.2 · 10⁻¹⁰. Times
/// the wave's amplitude over the variables, it is below 10⁻⁵ of the smallest error of a control.
pub const OBLIQUE_AVERAGE_ROUNDING: f64 = 16.0;

/// The leading term of Fromm's L1 error with SSP-RK2 on Euler's oblique wave in 2D at t = ⅛, summed
/// over the conserved variables, as the coefficient of Δx² (`crate::multi_axis`).
///
/// The error is about this · Δx² with each flux. It anchors the unsplit controls that the field
/// `vortex` of [`ERROR_CEILINGS_EULER_PLM`] is measured from (ADR-20261215-2128, rule 3).
///
/// The wave is ρ = 1 + ⅛ f(x + y − 3t/2) at the uniform velocity (1, ½) and p = 1/γ. The scheme
/// keeps the velocity and p uniform, so it advects ρ. Along the axis a, Fromm's scheme leaves the
/// spatial error uₐ Δx²/12 f‴ per unit of time, as in [`FROMM_ERROR_COEFFICIENT_SSP_RK2`], and
/// every derivative of f along an axis is the same, so the two add up to (u + v) Δx²/12 f‴. In the
/// unsplit scheme SSP-RK2 leaves (u + v) Δx² μ²/6 f‴, with μ = (u + v) Δt/Δx the Courant number of
/// the sum. The step is ν Δx/2 with ν = 9/40, since the largest |u| + c is 1 + 1, so μ = 3/2 ·
/// 9/80 = 0.16875. ‖f‴‖₁ is [`SMOOTH_THIRD_DERIVATIVE_L1_NORM`].
///
/// The amplitude is ⅛ in ρ and ρu, 1/16 in ρv, and ½ · 5/4 · ⅛ = 5/64 in E, 25/64 in all. So the
/// term is ⅛ · 3/2 · 96 · 25/64 (1/12 + μ²/6), rounded to nine decimals.
///
/// The controls of both systems, with every flux and both integrators, measure 0.95 to 1.29 of
/// their terms at N = 32 and 0.97 to 1.13 at N = 64, which
/// `the_oblique_fromm_controls_match_their_leading_terms` and, for HLLC in shallow water,
/// `the_hydrostatic_hllc_ceilings_match_their_controls` hold within [`ERROR_CEILING_FACTOR`],
/// and 0.98 to 1.05 at N = 128, measured once.
pub const OBLIQUE_FROMM_ERROR_COEFFICIENT_EULER_SSP_RK2: f64 = 0.619_308_472;

/// The leading term of Fromm's L1 error with SSP-RK3 on Euler's oblique wave in 2D at t = ⅛, as the
/// coefficient of Δx².
///
/// As [`OBLIQUE_FROMM_ERROR_COEFFICIENT_EULER_SSP_RK2`], but SSP-RK3's time error is of a higher
/// order, which leaves the spatial term, ⅛ · 3/2 · 96 · 25/64 / 12 = 75/128, exactly.
pub const OBLIQUE_FROMM_ERROR_COEFFICIENT_EULER_SSP_RK3: f64 = 0.585_937_5;

/// The leading term of Fromm's L1 error with SSP-RK2 on the oblique wave of the shallow water
/// equations at t = ⅛, as [`OBLIQUE_FROMM_ERROR_COEFFICIENT_EULER_SSP_RK2`] is Euler's.
///
/// The wave is the velocity (½, ½) + ⅛ f(x + y − t) (1, −1) at h = 1/g over a flat bed. u + v is
/// uniform, so nothing flows together: h stays, and u and v are advected along the diagonal at the
/// speed u + v = 1. The largest |u| + c is ⅝ + 1, so μ = 9/40 / (13/8) = 9/65. hu and hv have the
/// amplitude ⅛/g each. So the term is ⅛ · 96 · ¼/g (1/12 + μ²/6), rounded to nine decimals.
pub const OBLIQUE_FROMM_ERROR_COEFFICIENT_SHALLOW_WATER_SSP_RK2: f64 = 0.026_488_347;

/// The leading term of Fromm's L1 error with SSP-RK3 on the oblique wave of the shallow water
/// equations at t = ⅛, as the coefficient of Δx².
///
/// It is the spatial term of [`OBLIQUE_FROMM_ERROR_COEFFICIENT_SHALLOW_WATER_SSP_RK2`] alone, ¼/g,
/// rounded to nine decimals.
pub const OBLIQUE_FROMM_ERROR_COEFFICIENT_SHALLOW_WATER_SSP_RK3: f64 = 0.025_510_204;

/// One unit in the last digit of the star states and wave speeds that anchor the exact Riemann
/// solver of the shallow water equations (`crate::shallow_water`), printed to four decimals.
///
/// The anchor is Tables 10 to 12 of Toro, Müller and Siviglia (arXiv:2005.04898), and a solved
/// value must lie within this of the printed one. A value rounded to the digits would lie within
/// half of it, but Table 10 does not round consistently: the first test's exact h* = 0.843087 and
/// u* = 0.512163 are printed as 0.8430 and 0.5121, as if cut off (the M3 plan, The anchor).
pub const SHALLOW_WATER_ANCHOR_UNIT: f64 = 1.0e-4;

/// The rounding bound of the exact cell averages of the shallow water equations' Riemann problems
/// (`crate::shallow_water`).
///
/// Each is within this · N · ε · `M_k` of the exact average on N cells, N a power of two and at
/// least 32, and their mean within this · ε · `M_k`, with the scales `M_k` H, S H and H V of h, hu
/// and hv, of [`CONSERVATION_CONSTANT_SHALLOW_WATER`] over a flat bed at 0, over the solution's
/// states.
///
/// In units of u, for the five problems of `crate::shallow_water` and the outflow runs, whose h*
/// the test recomputes the conditioning of:
///
/// - **the star state.** A celerity errs by 2: gh by 1, of which the root takes half, and the root
///   by 1.5. So `f_K`(h) errs by at most 10 `c_K` across a rarefaction, 2 (2c + 2 `c_K`) from its
///   celerities and 2 `c_K` from their difference, and by 6 |`f_K`| across a shock: the difference
///   of the depths 1, the radicand's 4 roundings, 2, the root 1.5 and the product 1. The residual
///   φ(h) errs by those and by twice the size of its terms, δ in all. Newton's method stops where
///   the residual's sign is lost, so h* errs by a relative κ = δ/(h* φ′(h*)) + 1, at most 83 on the
///   two rarefactions and 16 on those with a shock. On the two rarefactions h* may be the
///   closed-form guess itself, of which the first step finds no residual to correct: the sum it
///   squares, 2.52, errs by 2 · 12.5 + 12.5 + 10 + 2.5 = 50, so the guess by 2 · 20 + 3 = 43, below
///   that κ. u* errs by δ + ½ h* φ′(h*) + 2S, at most 17 S;
/// - **the states.** h* errs by κ and hu* by κ + 17 + 1. Inside a fan c = (`u_K` + 2 `c_K` − ξ)/3
///   errs by 4.7 S, where S is at most 2.7 times the largest celerity, u by 7.7 S, and a product of
///   n linear factors by 6n: h by 2 · 4.7 · 2.7 + 13 and hu by 2 · 4.7 · 2.7 + 7.7 + 19. All are at
///   most 102;
/// - **the places.** The average is continuous at the ends of a fan, so only the contact, where hv
///   alone jumps, and the shocks count. The contact lies within 17 t S + t S + 1 of its place. The
///   shock's speed relative to the water ahead of it errs by κ + 6.5 of itself: the ratio of the
///   depths by κ + 1, the radicand by twice that and 2, of which the root takes half, the root by
///   1.5, and the celerity and the product by 3. That relative speed is at most S, so the shock
///   lies within (κ + 6.5) t S + 2 t S + 1 of its place. Each of them moves the average of its cell
///   by its error times N times a jump of at most 2 `M_k`. Summed over the jumps of a problem the
///   errors are at most 16, so that is 32 N;
/// - **the sum** of the at most six parts of a cell adds 8.
///
/// So an average errs by at most 32 N + 110, below 18 N ε at N ≥ 32. In the mean each place counts
/// once and each state at most once, 32 + 110, and the mean that it is compared with adds 20, which
/// makes 81 ε. 128 covers both. The checks compare L1 distances of order 10⁻³ `M_k` and more, so
/// this bound matters only to the tests of the averages themselves.
pub const SHALLOW_WATER_EXACT_AVERAGE_ROUNDING: f64 = 128.0;

/// The largest ratio of a scheme's L1 distance to the exact averages over the initial averages'
/// that the moved-correctly check of a shallow water Riemann problem admits
/// (`crate::shallow_water`).
///
/// Both distances are summed over the four variables.
///
/// A no-op has ratio 1. A consistent scheme smears each wave over some cells, so its distance falls
/// as N grows. `reference`'s donor-cell controls measure at most 0.266 (LLF on the sheared dam
/// break at N = 32). ½ separates the two by a factor of 1.8 or more on each side, as
/// [`EULER_MOVED_CORRECTLY_RATIO`] does for Euler.
///
/// It does not show that a scheme updates hv: a donor-cell control that never does passes, on the
/// sheared dam break at 0.297 at most, measured once with a prototype and held by no test. The
/// observed order on the shear wave judges that (`crate::shallow_water::smooth`).
pub const SHALLOW_WATER_MOVED_CORRECTLY_RATIO: f64 = 0.5;

/// The largest distance, in cells, between the position of a shock that moves right as the
/// integrals of h and hu each place it and the exact one (`crate::shallow_water`).
///
/// A conservative, consistent scheme converges to a solution with the right shock speed (the
/// Lax–Wendroff theorem, FVM §12.10), and what is in the window differs from the exact solution by
/// what the start of the run leaves there and what the smeared shock spills over its edges, which
/// is a share of a cell. `reference`'s donor-cell controls place the shock at most 0.290 cells
/// off on the runs, N = 32 to 128 (HLLE on the two shocks at N = 128).
///
/// The worst of the two is at least 1.963 cells for LLF's flux with half the gravity, on the two
/// shocks at N = 32, and grows with N. ¾ separates them by a factor of 2.5 or more on each side. A
/// flaw that moves the shock by less than that at N = 128 passes.
pub const SHALLOW_WATER_SHOCK_POSITION_TOLERANCE: f64 = 0.75;

/// The largest ratio of a scheme's L1 distance to the exact averages over the initial averages'
/// that the outflow check admits (`crate::shallow_water`).
///
/// Both distances are summed over the four variables.
///
/// At t = ¼ the shock and the rarefaction's head of the dam break have left. `reference`'s
/// donor-cell controls, whose ghost cells copy the cell beside the face, measure at most 0.013
/// (LLF at N = 32), falling as N grows. Reflecting ghost cells at one face, whichever wave leaves
/// there, measure at least 0.208 (Godunov at N = 128) and tend to a positive limit as N grows,
/// since the reflected wave is part of their limit. 0.05 separates them by a factor of 3.9 or more
/// on each side.
pub const SHALLOW_WATER_OUTFLOW_RATIO: f64 = 0.05;

/// The rounding bound of the exact cell averages of the smooth shallow water waves
/// (`crate::shallow_water::smooth`).
///
/// Each is within this · N · ε of the exact average on N cells, N a power of two and at least 4, up
/// to t = ¼, and their mean within this · ε of the total. In units of u, with U one of h, hu and
/// hv, which are at most (9/8)²/g < 0.13 on the simple wave and 1/g < 0.103 on the shear wave, and
/// J = 1 + t b φ′ ≤ 1.29, so that |U J| ≤ 0.167:
///
/// - the feet of the simple wave. Its speed 1 + ⅜ φ is that of the Euler equations' simple wave,
///   and so are its feet, which err by at most 8 ([`EULER_SMOOTH_AVERAGE_ROUNDING`]). The two feet
///   move the cell's integral by 2 · 8 · 0.167 < 2.7, and the average by 2.7 N. The shear wave's
///   are exact;
/// - the places of the nodes in a piece, which err by at most 3: the piece's start by 1, its length
///   and the node's share of it by ½ in all, the product by ⅛, and the sum by 1. The slope of U J
///   is at most 0.51, h's 2c c′/g · 1.29 + 0.13 · 3, which makes 1.6;
/// - the values at a node. y (1 − y) errs by ⅜, φ by 3½, c by 1.5 and h by 0.6, u by 0.9 and hu by
///   0.3, and hv = φ/g by 0.6. J, 1 + 3 y (1 − y)(1 − 2y), errs by 3.5. So U J errs by 0.6 · 1.29
///   + 0.13 · 3.5 + 0.17 < 1.5;
/// - the shares of the sixteen nodes, their products and their sum, 18 of 0.167, and the pieces'
///   lengths, products and sum, 5 of it: 3.9.
///
/// So an average errs by at most 2.7 N + 7, below 2.3 N ε at N ≥ 4. In the mean the feet between
/// cells cancel, and the two outer ones and the rest count: 2.7 + 7, or 4.9 ε. 8 covers both, and
/// the rounding of the quadrature they are compared with.
///
/// It covers the averages of the solutions over a bed that is not flat too, at N ≥ 64. The wave on
/// a slope adds ¼ of the average of h to that of hu, which makes 1.25 (2.7 N + 7) and two roundings
/// of at most 0.1, below 1.8 N ε. The edges of the steady flow's cells are exact, so only the
/// terms that do not grow with N remain. The checks compare L1 distances above 7 · 10⁻⁸, the
/// smallest those of MC on the steady flow at N = 256, where this bound is below 5 · 10⁻¹³. So it
/// matters only to the tests of the averages themselves.
///
/// This · ε also bounds the rounding of the rule's own means of x²ᵏ over [−1, 1], k ≤ 7, by which
/// a test holds its nodes and shares. In units of u again: x² errs by 3 of itself, a rounded node's
/// 2 and the square's 1, so x²ᵏ by 3k and its k − 1 products; the share and its product add 2. So a
/// term errs by 4k + 1 of itself, for k = 0 by the share's 1 alone, the compensated sum by 2 of the
/// mean, and 1/(2k + 1), which it is compared with, by 1 of it: (4k + 4)/(2k + 1) ≤ 4, or 2 ε.
pub const SHALLOW_WATER_SMOOTH_AVERAGE_ROUNDING: f64 = 8.0;

/// The rounding bound of the shallow water simple wave's characteristics
/// (`crate::shallow_water::smooth`).
///
/// A computed foot ξ satisfies ξ + t s = x within this · ε, for x in [0, 1] and t = 0, ⅛ or ¼,
/// whose product with s is exact. As [`EULER_SIMPLE_WAVE_FOOT_ROUNDING`], in units of u: the foot
/// lies within 8 of the true one, and the left side has the slope J ≤ 1.29 in ξ, which gives 10.4.
/// Evaluating it adds t ≤ ¼ of the error of s and one rounding, less than 5, for each of the two
/// forms of s that the tests take:
///
/// - s = 1 + ⅜ φ, the speed that the bisection solves with, errs by 4.1;
/// - s = u + c of the water, with c = 1 + 2 (y (1 − y))² and u = 2 (c − 1), errs by 11.4: y by 1,
///   so y (1 − y) by 2.25, its square by 1.2 and c by 3.4, which u + c takes three times, and the
///   rounding of the sum.
///
/// In all less than 16 u, or 8 ε. A speed with a wrong bump, ¼ φ say, misses x by up to 1/32.
pub const SHALLOW_WATER_SIMPLE_WAVE_FOOT_ROUNDING: f64 = 8.0;

/// The coefficient K of the quadrature test of the shallow water simple wave's averages
/// (`crate::shallow_water::smooth`).
///
/// Composite Simpson with step h over a cell errs by at most K h⁴ on the average of each conserved
/// variable. It is derived as [`EULER_SIMPLE_WAVE_QUADRATURE_COEFFICIENT`] is, from the same
/// characteristics: the derivatives of θ(x) = φ(ξ(x)) are at most 4.33, 89, 2332 and 93 500. With
/// c = 1 + θ/8 the depth is h = c²/g and hu = 2 c² (c − 1)/g = (θ/4 + θ²/16 + θ³/256)/g, whose
/// coefficients are positive, so their derivatives are largest at the crest, θ = 1. The bound of
/// ∂⁴(hu)/∂x⁴ is the larger, 4686, and that of h is 2889.
///
/// 4686 / 180 < 26.04, and 26.1 rounds that up.
pub const SHALLOW_WATER_SIMPLE_WAVE_QUADRATURE_COEFFICIENT: f64 = 26.1;

/// The rounding bound of Bernoulli's relation on the steady flow over a bump
/// (`crate::shallow_water::smooth`).
///
/// u²/2 + g (h + b) of the computed flow at any φ is within this · ε of its constant, 1 + ½ 0.3².
/// In units of u: m = 1 − ¼ φ, at least ¾, errs by ½, so h = m/g by a share of 1.7, and u =
/// (hu)/h ≤ 0.4 by 1.5; u²/2 errs by 0.7 and gh by 2.7. g b errs by 0.8, mostly the roundings of
/// b itself, since m⁻² counts by 0.045. The sum h + b, its product with g and the last sum
/// round once each. That is 7.2 u, below 4 ε. A bed without the kinetic term misses by 0.035.
pub const SHALLOW_WATER_STEADY_BERNOULLI_ROUNDING: f64 = 4.0;

/// The coefficient K of the quadrature test of the steady flow's averages
/// (`crate::shallow_water::smooth`).
///
/// Composite Simpson with step h over a cell errs by at most K h⁴ on the average of each conserved
/// variable, K the largest fourth derivative over 180. Those of φ are at most 3.08, 32, 192 and
/// 384. g b = ¼ φ − 0.045 (m⁻² − 1), and m⁻² = F(φ) with the derivatives (k + 1)! 4⁻ᵏ m⁻⁽ᵏ⁺²⁾ in
/// φ, largest at the crest, where m = ¾: 1.186, 1.186, 1.581 and 2.634. By the chain rule the
/// fourth derivative of m⁻² is at most 10 015, so that of b is at most (0.045 · 10 015 + 96)/g <
/// 55.79. That of h is 96/g.
///
/// 55.79 / 180 < 0.31.
pub const SHALLOW_WATER_STEADY_QUADRATURE_COEFFICIENT: f64 = 0.31;

/// The bound of the residual of the balance laws on the wave on a slope
/// (`crate::shallow_water::smooth`).
///
/// Over a cell of Δx = 1/64 and an interval of ½ Δx in time, the change of a variable's integral,
/// plus what flows out less what flows in, less the force, is within this · ε · Δx of 0, with each
/// integral by the Gauss–Legendre rule on eight nodes. In units of u · Δx:
///
/// - the sampled solution. The place x − t² errs by 2.2, so the foot by 10.8
///   ([`SHALLOW_WATER_SMOOTH_AVERAGE_ROUNDING`] has 8 of it), φ by 36.8, c by 5.6, h by 1.5, u by
///   12.5, hu by 2.6 and hu² + ½gh² by 4.4;
/// - the rule's sums, 18 roundings of at most 0.13: 2.4. So the mean of h or hu errs by 5, and that
///   of a flux by 6.8. Two of the first and two halves of the second make 16.8, and the force and
///   the last sums 0.6;
/// - the rule's own error. Within 1/12 in x and 1/24 in t, in the complex plane, of a point of the
///   cells and times read, all ahead of the kink that the profile's wrap carries, the foot is
///   analytic, by Rouché's theorem: on the circle of radius r = ⅛ round it, ξ + t s(ξ) − x + t² is
///   at least r J − (3/64)(16 r² + 32 r³ + 16 r⁴) > 0.092 with J ≥ 0.855, and changes by less than
///   0.0834 or 0.0805. So the fluxes and variables are analytic there and at most 0.21. The rule
///   misses at most twice the terms of their series from the 16th on, at half a cell or half an
///   interval, 3/32 of either distance: 2 · 0.21 (3/32)¹⁶/(1 − 3/32) < 2 · 10⁻¹⁷, or 0.2, and three
///   such means weigh 0.6.
///
/// That is 18 u, or 9 ε, and 10 covers it. A bed whose fall g s is wrong by δ puts the
/// balance out by ½ Δx² δ h. With h ≥ 1/g that is above 7 · 10⁻⁴ |δ| Δx.
pub const SHALLOW_WATER_SLOPE_BALANCE_ROUNDING: f64 = 10.0;

/// The largest share of the error of the wave on a slope in its window that the boundaries may
/// add (`crate::shallow_water::smooth`).
///
/// The source is the M3 plan (`m3-reference-bed`, The window's margin): above a tenth of the error
/// at N = 128 or 256 the window or the end time must change, not the ceiling. The error compared is
/// that of the same control on a domain twice as wide, whose boundaries lie ½ further from the
/// window.
pub const SHALLOW_WATER_WINDOW_SHARE: f64 = 0.1;

/// The coefficient of the leading L1 error of donor cell with LLF and forward Euler on the shear
/// wave at t = ¼, summed over the four variables (`crate::shallow_water::smooth`).
///
/// The error is about this · Δx, and the order-1 ceiling is [`ERROR_CEILING_FACTOR`] times it, one
/// per flux.
///
/// Derived, not measured. Every scheme here keeps h = 1/g and u = ½ on the wave in exact
/// arithmetic, so it advects v with the flux h (½ u (`v_L` + `v_R`) − ½ D (`v_R` − `v_L`)), D its
/// dissipation on a jump of v. Its modified equation is M0's ([`ERROR_CEILING_FACTOR`]; FVM §8.6):
/// ½ D Δx from the flux, less the ½ Δt u² of forward Euler, Δt = ν Δx / s with s = |u| + c = 3/2,
/// gives `v_t` + u `v_x` = β Δx `v_xx`, β = ½ (D − ν u²/s). s is uniform, so β is constant, and the
/// error of v at time t is t β Δx v₀″, moved by u t. v₀ is M0's profile, whose ‖v₀″‖₁ is
/// [`SMOOTH_CURVATURE_L1_NORM`], and only hv = v/g errs. So the coefficient is t β ‖v₀″‖₁ / g.
///
/// LLF has D = |u| + c = 3/2: at a jump of v alone the bounds on the fan are u ± c. So β = 0.7125,
/// and the value is ¼ · 0.7125 · (64√3/9) / 9.8, rounded to nine decimals.
///
/// `reference`'s donor-cell control (`crate::shallow_water`) measures 0.951, 0.975 and 0.988 of it
/// at N = 64, 128 and 256, and with twice β 1.806, 1.901 and 1.950, so [`ERROR_CEILING_FACTOR`]
/// passes the first and fails the second at every N.
pub const SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_LLF: f64 = 0.223_870_513;

/// The coefficient of the leading L1 error of donor cell with HLLE and forward Euler on the shear
/// wave at t = ¼, derived as [`SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_LLF`] is.
///
/// HLLE has D = max(|u|, c) = 1: with b⁻ = u − c = −½ and b⁺ = u + c = 3/2 its flux dissipates
/// ((b⁺ + b⁻) u − 2 b⁺ b⁻)/(b⁺ − b⁻) = c. So β = 0.4625.
///
/// The control measures 0.968, 0.984 and 0.992 of it at N = 64, 128 and 256, and with twice β
/// 1.873, 1.935 and 1.968.
pub const SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_HLLE: f64 = 0.145_319_456;

/// The coefficient of the leading L1 error of donor cell with HLLC and forward Euler on the shear
/// wave at t = ¼, derived as [`SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_LLF`] is.
///
/// HLLC has D = |u| = ½: where h and u are uniform its flux of h is hu, and that of hv is hu times
/// the v on the side that the water comes from, the upwind flux. So β = ½ (½ − 0.075) = 0.2125.
///
/// The control measures 0.9855, 0.993 and 0.996 of it at N = 64, 128 and 256, and with twice β
/// 1.941, 1.971 and 1.985. HLLE's flux in its place measures 2.106, 2.141 and 2.159, so it fails
/// this ceiling.
pub const SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_HLLC: f64 = 0.066_768_398;

/// The leading term of Fromm's L1 error with SSP-RK2 on the shear wave at t = ¼, summed over the
/// four variables, as the coefficient of Δx² (`crate::shallow_water::smooth`).
///
/// The error is about this · Δx² with each of LLF, HLLE and HLLC. It anchors the PLM controls that
/// [`ERROR_CEILINGS_SHALLOW_WATER_PLM`] is measured from (ADR-20261215-2128, rule 3).
///
/// With Fromm's slope on h, u, v and b the scheme keeps h and u uniform too, and v = hv/h is read
/// from the averages without an error, so it advects v as in [`FROMM_ERROR_COEFFICIENT_SSP_RK2`]:
/// the error of v is t u Δx² (1/12 + μ²/6) v₀‴, moved by u t, with the Courant number μ = ν u/s =
/// 0.15 of the speed u, s = |u| + c = 3/2. The flux's dissipation does not enter: Fromm's two face
/// states differ by −¼ Δx³ v‴, so ½ D times that adds an error only at Δx³. ‖v₀‴‖₁ is
/// [`SMOOTH_THIRD_DERIVATIVE_L1_NORM`], and only hv = v/g errs: ¼ · ½ · 96 (1/12 + μ²/6)/g =
/// (1 + 2μ²)/g = 1.045/9.8, rounded to nine decimals.
///
/// The controls measure 1.00 to 1.12 of it for N = 64 to 256 with LLF and HLLE, and 0.98 to 0.99
/// with HLLC. No such term is known for the simple wave, so its ceilings rest on this anchor of the
/// code that its controls share with the shear wave's.
pub const SHALLOW_WATER_SHEAR_FROMM_ERROR_COEFFICIENT_SSP_RK2: f64 = 0.106_632_653;

/// The leading term of Fromm's L1 error with SSP-RK3 on the shear wave at t = ¼, as the
/// coefficient of Δx².
///
/// As [`SHALLOW_WATER_SHEAR_FROMM_ERROR_COEFFICIENT_SSP_RK2`], but SSP-RK3's time error is of a
/// higher order, which leaves the spatial term, ¼ · ½ · 96/12/g = 1/g, rounded to nine decimals.
/// The controls measure 1.00 to 1.13 of it with LLF and HLLE, and 0.98 to 0.99 with HLLC.
pub const SHALLOW_WATER_SHEAR_FROMM_ERROR_COEFFICIENT_SSP_RK3: f64 = 0.102_040_816;

/// The measured error ceilings of one shallow water PLM row on the four smooth solutions and on the
/// vortex, each as the coefficient of Δx².
#[derive(Clone, Copy, Debug)]
pub struct ShallowWaterCeilings {
    /// The row's limiter.
    pub limiter: Limiter,
    /// The row's Riemann solver.
    pub solver: WaterSolver,
    /// The row's integrator.
    pub integrator: SspRungeKutta,
    /// The ceiling on the shear wave.
    pub shear: f64,
    /// The ceiling on the simple wave.
    pub simple: f64,
    /// The ceiling on the steady flow over a bump.
    pub steady: f64,
    /// The ceiling on the wave on a slope, over its window.
    pub slope: f64,
    /// The ceiling on the moving vortex in 2D.
    pub vortex: f64,
}

/// The error ceilings of the 18 shallow water PLM rows on the four smooth solutions at their end
/// times, t = ⅛ for the wave on a slope and ¼ for the others, and on the vortex, as coefficients of
/// Δx².
///
/// Every L1 error on the four on N = 64, 128 and 256, summed over the four variables and, on the
/// slope, over the cells of the window, is at most its coefficient · Δx².
///
/// Measured, as [`ERROR_CEILING_PLM_MINMOD_SSP_RK2`] is for advection (ADR-20261215-2128):
/// [`ERROR_CEILING_FACTOR`] times the largest error · N² of `reference`'s own PLM control with the
/// row's limiter, Riemann solver and integrator (`crate::shallow_water`, written independently of
/// `kernels`), over those resolutions at [`COURANT_NUMBER`], rounded up to three decimals. So
/// each fails the control with twice its error. The control with Fromm's slope is held to
/// [`SHALLOW_WATER_SHEAR_FROMM_ERROR_COEFFICIENT_SSP_RK2`] and its like by the same code, with each
/// flux. That anchors the code that the controls share on all four solutions, but not the bed's
/// source, which is zero there. No derived term is known for the simple wave, the steady flow or
/// the wave on a slope.
///
/// **The vortex.** The field `vortex` is that of the moving vortex in 2D at t = ⅛, for the errors
/// on N × N cells with N = 32, 64 and 128 (the ADR's point 6), at the Courant number
/// [`MULTI_AXIS_COURANT_SHARE`] of the limit for two axes, 9/40. Its controls are those of
/// `crate::multi_axis`, unsplit and written independently of `kernels` too. With Fromm's slope
/// the same code is held to [`OBLIQUE_FROMM_ERROR_COEFFICIENT_SHALLOW_WATER_SSP_RK2`] and its like
/// on the oblique wave, with each flux. No derived term is known for the vortex.
///
/// The controls' largest errors · N² were:
///
/// | Limiter | Solver | Integrator | Shear wave | Simple wave | Steady flow | Slope | Vortex |
/// |---|---|---|---|---|---|---|---|
/// | minmod | LLF | SSP-RK2 | 2.1626 | 1.0295 | 0.1070 | 0.2772 | 2.4001 |
/// | minmod | LLF | SSP-RK3 | 2.1613 | 0.9957 | 0.1070 | 0.2675 | 2.3995 |
/// | minmod | HLLE | SSP-RK2 | 1.4537 | 1.0295 | 0.0651 | 0.2772 | 1.5356 |
/// | minmod | HLLE | SSP-RK3 | 1.4524 | 0.9957 | 0.0651 | 0.2674 | 1.5351 |
/// | minmod | HLLC | SSP-RK2 | 0.7681 | 1.0295 | 0.0651 | 0.2772 | 1.3344 |
/// | minmod | HLLC | SSP-RK3 | 0.7661 | 0.9957 | 0.0651 | 0.2674 | 1.3337 |
/// | van Leer | LLF | SSP-RK2 | 0.6119 | 0.4473 | 0.0223 | 0.1312 | 0.7671 |
/// | van Leer | LLF | SSP-RK3 | 0.6069 | 0.3899 | 0.0222 | 0.1111 | 0.7655 |
/// | van Leer | HLLE | SSP-RK2 | 0.4653 | 0.4473 | 0.0153 | 0.1312 | 0.5796 |
/// | van Leer | HLLE | SSP-RK3 | 0.4602 | 0.3899 | 0.0153 | 0.1111 | 0.5778 |
/// | van Leer | HLLC | SSP-RK2 | 0.3337 | 0.4473 | 0.0153 | 0.1312 | 0.5340 |
/// | van Leer | HLLC | SSP-RK3 | 0.3277 | 0.3899 | 0.0153 | 0.1111 | 0.5321 |
/// | MC | LLF | SSP-RK2 | 0.2592 | 0.3357 | 0.0088 | 0.1008 | 0.4736 |
/// | MC | LLF | SSP-RK3 | 0.2538 | 0.2644 | 0.0088 | 0.0817 | 0.4720 |
/// | MC | HLLE | SSP-RK2 | 0.2481 | 0.3331 | 0.0087 | 0.1008 | 0.3998 |
/// | MC | HLLE | SSP-RK3 | 0.2436 | 0.2643 | 0.0086 | 0.0817 | 0.3974 |
/// | MC | HLLC | SSP-RK2 | 0.2386 | 0.3331 | 0.0087 | 0.1008 | 0.3876 |
/// | MC | HLLC | SSP-RK3 | 0.2327 | 0.2643 | 0.0086 | 0.0817 | 0.3850 |
///
/// Provenance: measured on 2026-12-25, and re-measured on every run by
/// `the_shallow_water_measured_ceilings_match_their_controls` and
/// `the_measured_ceilings_over_a_bed_match_their_controls`, which fail if a control's error moves a
/// rounded value; the vortex's on 2026-12-31, and re-measured by
/// `the_vortex_ceilings_match_their_controls` and, on every grid, by
/// `every_vortex_control_passes_every_check_of_its_properties` of `crate::multi_axis`. HLLC's were
/// all measured on 2026-12-31, and are re-measured by
/// `the_hydrostatic_hllc_ceilings_match_their_controls` and, on the vortex, by
/// `the_vortex_ceilings_match_their_controls` and, on every grid, by
/// `every_hydrostatic_hllc_control_passes_the_checks_on_the_vortex` of `crate::multi_axis`.
pub const ERROR_CEILINGS_SHALLOW_WATER_PLM: [ShallowWaterCeilings; 18] = [
    ShallowWaterCeilings {
        limiter: Limiter::Minmod,
        solver: WaterSolver::Llf,
        integrator: SspRungeKutta::Two,
        shear: 3.244,
        simple: 1.545,
        steady: 0.161,
        slope: 0.416,
        vortex: 3.601,
    },
    ShallowWaterCeilings {
        limiter: Limiter::Minmod,
        solver: WaterSolver::Llf,
        integrator: SspRungeKutta::Three,
        shear: 3.243,
        simple: 1.494,
        steady: 0.161,
        slope: 0.402,
        vortex: 3.600,
    },
    ShallowWaterCeilings {
        limiter: Limiter::Minmod,
        solver: WaterSolver::Hlle,
        integrator: SspRungeKutta::Two,
        shear: 2.181,
        simple: 1.545,
        steady: 0.098,
        slope: 0.416,
        vortex: 2.304,
    },
    ShallowWaterCeilings {
        limiter: Limiter::Minmod,
        solver: WaterSolver::Hlle,
        integrator: SspRungeKutta::Three,
        shear: 2.179,
        simple: 1.494,
        steady: 0.098,
        slope: 0.402,
        vortex: 2.303,
    },
    ShallowWaterCeilings {
        limiter: Limiter::VanLeer,
        solver: WaterSolver::Llf,
        integrator: SspRungeKutta::Two,
        shear: 0.918,
        simple: 0.671,
        steady: 0.034,
        slope: 0.197,
        vortex: 1.151,
    },
    ShallowWaterCeilings {
        limiter: Limiter::VanLeer,
        solver: WaterSolver::Llf,
        integrator: SspRungeKutta::Three,
        shear: 0.911,
        simple: 0.585,
        steady: 0.034,
        slope: 0.167,
        vortex: 1.149,
    },
    ShallowWaterCeilings {
        limiter: Limiter::VanLeer,
        solver: WaterSolver::Hlle,
        integrator: SspRungeKutta::Two,
        shear: 0.698,
        simple: 0.671,
        steady: 0.023,
        slope: 0.197,
        vortex: 0.870,
    },
    ShallowWaterCeilings {
        limiter: Limiter::VanLeer,
        solver: WaterSolver::Hlle,
        integrator: SspRungeKutta::Three,
        shear: 0.691,
        simple: 0.585,
        steady: 0.023,
        slope: 0.167,
        vortex: 0.867,
    },
    ShallowWaterCeilings {
        limiter: Limiter::MonotonizedCentral,
        solver: WaterSolver::Llf,
        integrator: SspRungeKutta::Two,
        shear: 0.389,
        simple: 0.504,
        steady: 0.014,
        slope: 0.152,
        vortex: 0.711,
    },
    ShallowWaterCeilings {
        limiter: Limiter::MonotonizedCentral,
        solver: WaterSolver::Llf,
        integrator: SspRungeKutta::Three,
        shear: 0.381,
        simple: 0.397,
        steady: 0.014,
        slope: 0.123,
        vortex: 0.709,
    },
    ShallowWaterCeilings {
        limiter: Limiter::MonotonizedCentral,
        solver: WaterSolver::Hlle,
        integrator: SspRungeKutta::Two,
        shear: 0.373,
        simple: 0.5,
        steady: 0.013,
        slope: 0.152,
        vortex: 0.600,
    },
    ShallowWaterCeilings {
        limiter: Limiter::MonotonizedCentral,
        solver: WaterSolver::Hlle,
        integrator: SspRungeKutta::Three,
        shear: 0.366,
        simple: 0.397,
        steady: 0.013,
        slope: 0.123,
        vortex: 0.597,
    },
    ShallowWaterCeilings {
        limiter: Limiter::Minmod,
        solver: WaterSolver::Hllc,
        integrator: SspRungeKutta::Two,
        shear: 1.153,
        simple: 1.545,
        steady: 0.098,
        slope: 0.416,
        vortex: 2.002,
    },
    ShallowWaterCeilings {
        limiter: Limiter::Minmod,
        solver: WaterSolver::Hllc,
        integrator: SspRungeKutta::Three,
        shear: 1.150,
        simple: 1.494,
        steady: 0.098,
        slope: 0.402,
        vortex: 2.001,
    },
    ShallowWaterCeilings {
        limiter: Limiter::VanLeer,
        solver: WaterSolver::Hllc,
        integrator: SspRungeKutta::Two,
        shear: 0.501,
        simple: 0.671,
        steady: 0.023,
        slope: 0.197,
        vortex: 0.802,
    },
    ShallowWaterCeilings {
        limiter: Limiter::VanLeer,
        solver: WaterSolver::Hllc,
        integrator: SspRungeKutta::Three,
        shear: 0.492,
        simple: 0.585,
        steady: 0.023,
        slope: 0.167,
        vortex: 0.799,
    },
    ShallowWaterCeilings {
        limiter: Limiter::MonotonizedCentral,
        solver: WaterSolver::Hllc,
        integrator: SspRungeKutta::Two,
        shear: 0.358,
        simple: 0.500,
        steady: 0.013,
        slope: 0.152,
        vortex: 0.582,
    },
    ShallowWaterCeilings {
        limiter: Limiter::MonotonizedCentral,
        solver: WaterSolver::Hllc,
        integrator: SspRungeKutta::Three,
        shear: 0.350,
        simple: 0.397,
        steady: 0.013,
        slope: 0.123,
        vortex: 0.578,
    },
];

/// The rounding bound of the exact cell averages of the Euler equations' Riemann problems
/// (`crate::euler`).
///
/// Each is within this · N · ε · `M_k` of the exact average on N cells, N a power of two and at
/// least 32, and their mean within this · ε · `M_k`, with the scales `M_k` of
/// [`CONSERVATION_CONSTANT_EULER`] over the solution's states.
///
/// In units of u, for the seven problems of `crate::euler` and the outflow runs, whose p* the test
/// recomputes the conditioning of:
///
/// - **the star state.** A sound speed errs by 3.5, and a seventh root by 4, or 5.2 for a value
///   above 1. So `f_K`(p) errs by at most 30 `c_K` across a rarefaction, a difference of values of
///   size 5 `c_K`, and by 6 |`f_K`| across a shock. The residual f(p) errs by those and by twice
///   the size of its terms, δ in all. Newton's method stops where the residual's sign is lost, so
///   p* errs by a relative κ = δ/(p* f′(p*)) + 1, at most 125 on the 123 problem and 45 on those
///   with a shock, and u* by 1.2 δ, at most 32 S. On the 123 problem p* may be the closed-form
///   guess itself, of which the first step finds no residual to correct: there both sound speeds
///   are equal, and it errs by at most 7 (1.15 · 3.5 + 2.2 + 5 + 1) + 6 ≤ 92, from the sound
///   speeds, the velocities, the weight, the quotient and the power, which is below that κ;
/// - **the states.** The star densities err by 5 (κ/7 + 4.2) + 4 ≤ 115 behind a rarefaction, and by
///   ¾ κ + 5 behind a shock, so the star momenta by 115 + 32 + 1 and the star energies by κ + 4 of
///   their scales. Inside a fan the depth s errs by 7, u by 41 S and a product of n linear factors
///   by 6n more, so ρu by at most 5 · 7 + 41 + 36 + 4 and p by 7 · 7 + 42 + 4. All are at most 150;
/// - **the places.** The average is continuous at the ends of a fan, so only the contact and the
///   shocks count, at most three of them. The contact lies within 33 t S + 1 of its place. A
///   shock's speed errs by ½ (κ + 1) + 7 of its speed relative to the gas ahead, so it lies within
///   30 t S and 1 of its place. With t S ≤ 1.1 on every run each is at most 37.3 off, and moves the
///   average of its cell by that times N times a jump of at most 2 `M_k`: 3 · 37.3 · 2 N = 224 N;
/// - **the sum** of the at most six parts of a cell adds 8.
///
/// So an average errs by at most 224 N + 158, below 115 N ε at N ≥ 32. In the mean each place
/// counts once and each state at most once, 224 + 158, and the mean that it is compared with adds
/// 20, which makes 201 ε. 256 covers both. The checks compare L1 distances of order 10⁻³ `M_k` and
/// more, so this bound matters only to the tests of the averages themselves.
pub const EULER_EXACT_AVERAGE_ROUNDING: f64 = 256.0;

/// The largest ratio of a scheme's L1 distance to the exact averages over the initial averages'
/// that a moved-correctly check of Euler admits.
///
/// The checks are those of a Riemann problem (`crate::euler`) and of the oblique wave in 3D
/// (`crate::multi_axis`). Both distances are summed over the five conserved variables.
///
/// A no-op has ratio 1. A consistent scheme smears each wave over some cells, so its distance falls
/// as N grows. `reference`'s donor-cell controls measure at most 0.215 (LLF on sheared
/// Sod at N = 32). ½ separates the two by a factor of 2 on each side, as [`MOVED_CORRECTLY_RATIO`]
/// does for advection.
///
/// The variables count in the problem's units, so on Toro's tests 3 to 5 the energy decides, and an
/// error in the density alone may pass there: LLF's own density is at 0.753 of its initial
/// distance on test 3 at N = 32, since the dense gas between contact and shock is 1.5 cells wide.
/// Nor does it show that a scheme updates ρv and ρw: a donor-cell control that never does passes,
/// on sheared Sod at 0.350 at most, measured once and held by no test, and passes the shock
/// position, outflow and the generic checks too. The shear wave (`crate::euler::smooth`) judges
/// them: such a scheme fails its observed order.
///
/// On the oblique wave at N = 32, the prototype of the M4 plan (The references) is at 0.014 for a
/// correct scheme, and at 0.27 for one that skips y or z, which passes.
pub const EULER_MOVED_CORRECTLY_RATIO: f64 = 0.5;

/// The largest distance, in cells, between an isolated shock's position as the integrals of ρ, ρu
/// and E each place it and the exact one (`crate::euler`).
///
/// A conservative, consistent scheme converges to a solution with the right shock speed (the
/// Lax–Wendroff theorem, FVM §12.10), and what is in the window differs from the exact solution by
/// what the smeared contact and the start of the run leave there, which is a share of a cell.
/// `reference`'s donor-cell controls place the shock at most 0.739 cells off on the runs, N = 32
/// to 128 (LLF on sonic Sod at N = 32). The error is not bounded in cells on sheared Sod, whose
/// smeared shear heats the gas at the contact: LLF's grows from 0.721 at N = 128 to 0.916 at 256
/// and 1.171 at 512, so the tolerance serves the resolutions of the runs alone.
///
/// The worst of the three is at least 1.216 cells for the non-conservative update, on Sod at
/// N = 32, and at least 1.713 for a gas of γ = 5/3 on Sod, and both grow with N. One cell separates
/// them from the controls. A flaw that moves the shock by less than a cell at N = 128 passes.
pub const EULER_SHOCK_POSITION_TOLERANCE: f64 = 1.0;

/// The largest ratio of a scheme's L1 distance to the exact averages over the initial averages'
/// that the outflow check admits (`crate::euler`).
///
/// Both distances are summed over the five conserved variables.
///
/// At t = ½ the shock and the rarefaction's head of Sod's problem have left. `reference`'s
/// donor-cell controls, whose ghost cells copy the cell beside the face, measure at most 0.089 (LLF
/// at N = 32), falling as N grows. Reflecting ghost cells at the face that the shock leaves through
/// measure at least 0.233 (Godunov at N = 128) and tend to a positive limit as N grows, since the
/// reflected shock is part of their limit; periodic ones at either face at least 0.365. 0.15, near
/// the geometric mean of 0.089 and 0.233, separates them by a factor of 1.5 or more on each side.
///
/// A wall at the other face alone, which only the rarefaction reaches, measures as little as 0.051
/// and passes: the mirrored run catches it. Ghost cells that are filled once and never again pass
/// both runs, measured once at 0.086 at most and held by no test. They keep the far state, and the
/// wave that joins the gas inside the face to it is the one that has left, which runs outwards, so
/// nothing is reflected. So the check does not show that a scheme fills them before every stage.
pub const EULER_OUTFLOW_RATIO: f64 = 0.15;

/// The rounding bound of the exact cell averages of the smooth Euler waves
/// (`crate::euler::smooth`).
///
/// Each is within this · N · ε of the exact average on N cells, N a power of two and at least 4, up
/// to t = ¼, and their mean within this · ε of the total. In units of u, with |U J| ≤ 3.62, since a
/// conserved variable is at most 3.32 on the waves of b = 0, where J = 1, and at most 2.8 on the
/// simple wave, where J = 1 + t b φ′ ≤ 1.29:
///
/// - the feet of the simple wave. Its speed 1 + ⅜ φ errs by 2.9, and by 1.2 more where ξ < 0 and
///   `y` = ξ + 1 rounds: 4.1. The product with t = ¼ is exact, and the sum ξ + t s, near the edge x
///   ≤ 1, rounds once. So its sign changes within 2.1/0.71 < 3 of the true foot, with J ≥ 0.71. The
///   bracket of 8 holds that change, and its rounded midpoint lies within 5 of it: 8 in all. The
///   two feet move the cell's integral by at most 2 · 8 · 3.62 < 58, and the average by 58 N;
/// - the ends y of a piece, which lie 9 off with their own rounding, and move the mean of U J,
///   whose slope is at most 13.6 (4 · 1.29 from U and 2.8 · 3 from J), by 123;
/// - the coefficients. Those of any one polynomial but 1 − 2y and its product with y (1 − y) have
///   one sign, on a whole period and so on each piece: not positive for the shear wave's w and ρw,
///   not negative for the others. So the terms of a product do not cancel, and a coefficient that
///   adds m of them takes m roundings more than its two factors have: y (1 − y) errs by 1 + 2, and
///   its square φ by 9. φ's coefficients are at most 8/3, which makes φ/16 at most 1/7 of c₀: c₀
///   errs by 9/7 + 1 < 2.3, and c₀², c₀⁴, c₀⁵ and c₀⁷, with at most 5, 9, 5 and 9 terms, by 9.6,
///   28.2, 35.5 and 54.1. The factors 1/γ and 1/(γ − 1) add 6.3, the product with J 4, and J itself
///   13: 6 of 3 y (1 − y)(1 − 2y), whose terms add up to at most 3/2, and two roundings of its own.
///   The mean, the lengths of the pieces and the sums add 8. The kinetic energy, at most 2.6 % of
///   E, errs by 7.3 more than the rest. In all that is at most 86 of the value, 312.
///
/// So an average errs by at most 58 N + 435, below 84 N ε at N ≥ 4. In the mean the feet between
/// cells cancel, and the two outer ones and the rest count: 58 + 435, or 247 ε. 256 covers both.
/// The checks compare L1 distances of order 10⁻⁵ and more, so this bound matters only to the tests
/// of the averages themselves.
pub const EULER_SMOOTH_AVERAGE_ROUNDING: f64 = 256.0;

/// The rounding bound of the simple wave's characteristics (`crate::euler::smooth`).
///
/// A computed foot ξ satisfies ξ + t s = x within this · ε, for x in [0, 1] and t = 0, ⅛ or
/// ¼, whose product with s is exact. In units of u: the foot lies within 8 of the true one
/// ([`EULER_SMOOTH_AVERAGE_ROUNDING`]), and the left side has the slope J ≤ 1.29 in ξ, which gives
/// 10.4. Evaluating it adds t ≤ ¼ of the error of s and one rounding, less than 5, for each of the
/// two forms of s that the tests take:
///
/// - s = 1 + ⅜ φ, the speed that the bisection solves with, errs by 4.1;
/// - s = u + c of the gas, with c = 1 + (y (1 − y))² and u = 5 (c − 1), errs by 14.6: y by 1, so y
///   (1 − y) by 2.25, its square by 1.2 and c by 2.2, which u + c takes six times, and the
///   roundings of u, at most 5/16, and of the sum.
///
/// In all less than 16 u, or 8 ε. A speed with a wrong bump, 5/16 φ say, misses x by up to 1/64.
pub const EULER_SIMPLE_WAVE_FOOT_ROUNDING: f64 = 8.0;

/// The coefficient K of the quadrature test of the simple wave's averages (`crate::euler::smooth`).
///
/// Composite Simpson with step h over a cell errs by at most K h⁴ on the average of each conserved
/// variable.
///
/// As [`BURGERS_QUADRATURE_COEFFICIENT`] is derived: h⁴ max |∂⁴U/∂x⁴| / 180, where the image of the
/// kink of φ, ξ = 0, lies on a cell edge, x = t = ¼. With θ(x) = φ(ξ(x)), k = t b = 3/32 and
/// J = 1 + k φ′ ≥ 0.711:
///
/// - θ′ = φ′/J, θ″ = φ″/J³, θ‴ = φ‴/J⁴ − 3k φ″²/J⁵ and θ⁗ = φ⁗/J⁵ − 10k φ″ φ‴/J⁶ + 15k² φ″³/J⁷.
///   From |φ′| ≤ 16√3/9, |φ″| ≤ 32, |φ‴| ≤ 192 and φ⁗ = 384 they are at most 4.33, 89, 2332 and 93
///   500;
/// - U is a polynomial P of θ, by c₀ = 1 + θ/16, with ∂⁴U/∂x⁴ = P′ θ⁗ + P″ (4 θ′ θ‴ + 3 θ″²) + 6 P‴
///   θ′² θ″ + P⁗ θ′⁴. Every coefficient of ρ, ρu and E in powers of c₀ − 1 is positive, so their
///   derivatives are largest at the crest, θ = 1. E's bound is the largest, 161 039.
///
/// 161 039 / 180 < 895, and 900 rounds that up.
pub const EULER_SIMPLE_WAVE_QUADRATURE_COEFFICIENT: f64 = 900.0;

/// The coefficient of the leading L1 error of donor cell with LLF and forward Euler on the entropy
/// wave at t = ¼, summed over the five conserved variables (`crate::euler::smooth`).
///
/// The error is about this · Δx, and the order-1 ceiling is [`ERROR_CEILING_FACTOR`] times it, one
/// per flux.
///
/// Derived, not measured. Every scheme here keeps u = p = 1 on the wave in exact arithmetic (the M2
/// plan, Problems), so it advects ρ with the flux ½ (`ρ_L` + `ρ_R`) − ½ D (`ρ_R` − `ρ_L`), D its
/// dissipation on a contact. Its modified equation is M0's ([`ERROR_CEILING_FACTOR`]; FVM §8.6)
/// with a D that varies: ½ D Δx from the flux, less the ½ Δt u² of forward Euler, Δt = ν Δx / s,
/// which gives `ρ_t` + `ρ_x` = Δx ∂x(β(ρ) `ρ_x`), β = ½ (D − ν/s). So the error of ρ at time t is
/// t Δx (β(ρ₀) ρ₀′)′, moved by t, with the L1 norm t Δx TV(β(ρ₀) ρ₀′) over a period. With u and p
/// uniform the error of U = (ρ, ρ, 0, 0, 5/2 + ½ρ) is (1, 1, 0, 0, ½) times that of ρ, whose
/// magnitudes add up to 5/2. The coefficient is 5/2 · t · TV(β(ρ₀) ρ₀′).
///
/// ρ₀ = 1 + ½ · 16x² (1 − x)², and s = 1 + √(7/5) = 2.183 is the largest |u| + c, that of the least
/// density, 1. The scheme's own s follows its least average, which its dissipation raises by O(Δx),
/// so it moves the error only at O(Δx²). LLF has D = 1 + c, c = √(7/(5ρ)): on a contact the fan
/// bounds are u ± c with the larger c of the two states. β ρ₀′ is odd about ½, with one maximum,
/// 1.437 629 620 at x = 0.201 335, so its total variation is four times that. The value is rounded
/// to nine decimals.
///
/// `reference`'s donor-cell control (`crate::euler`) measures 0.934, 0.967 and 0.984 of it at N =
/// 64, 128 and 256, and with twice β 1.742, 1.867 and 1.933, so [`ERROR_CEILING_FACTOR`] passes the
/// first and fails the second at every N.
pub const EULER_ENTROPY_ERROR_COEFFICIENT_LLF: f64 = 3.594_074_050;

/// The coefficient of the leading L1 error of donor cell with HLLE and forward Euler on the entropy
/// wave at t = ¼, derived as [`EULER_ENTROPY_ERROR_COEFFICIENT_LLF`] is.
///
/// HLLE has D = max(c, 1). With b⁻ = min(0, 1 − c) and b⁺ = 1 + c its flux dissipates
/// ((b⁺ + b⁻) − 2 b⁺ b⁻)/(b⁺ − b⁻), which is c where c > 1. Where ρ₀ is above 7/5, c is below 1, b⁻
/// is 0 and the flux is upwind's. β ρ₀′ has its maximum, 0.670 805 232, at x = 0.190 267.
///
/// The control measures 0.971, 0.986 and 0.993 of it at N = 64, 128 and 256, and with twice β
/// 1.875, 1.937 and 1.968.
pub const EULER_ENTROPY_ERROR_COEFFICIENT_HLLE: f64 = 1.677_013_080;

/// The coefficient of the leading L1 error of donor cell with HLLC and forward Euler on the entropy
/// wave at t = ¼, derived as [`EULER_ENTROPY_ERROR_COEFFICIENT_LLF`] is.
///
/// HLLC has D = |u| = 1, upwind's, so β = ½ (1 − ν/s) is constant and TV(ρ₀′) is half of
/// [`SMOOTH_CURVATURE_L1_NORM`]: the coefficient is (5/2)(¼)(½)(1 − ν/s) 32√3/9.
///
/// The control measures 0.972, 0.986 and 0.993 of it at N = 64, 128 and 256, and with twice β
/// 1.888, 1.943 and 1.971.
pub const EULER_ENTROPY_ERROR_COEFFICIENT_HLLC: f64 = 1.527_826_715;

/// The leading term of Fromm's L1 error with SSP-RK2 on the entropy wave at t = ¼, summed over the
/// five conserved variables, as the coefficient of Δx² (`crate::euler::smooth`).
///
/// The error is about this · Δx² with each of LLF, HLLE and HLLC. It anchors the PLM controls that
/// [`ERROR_CEILINGS_EULER_PLM`] is measured from (ADR-20261215-2128, rule 3).
///
/// With Fromm's slope on ρ, u, v, w and p the scheme keeps u = p = 1 too, and advects ρ as in
/// [`FROMM_ERROR_COEFFICIENT_SSP_RK2`]: its error is t Δx² (1/12 + (ν/s)²/6) ρ₀‴, with the Courant
/// number ν/s of the speed 1. The flux's dissipation does not enter: Fromm's two face states differ
/// by −¼ Δx³ ρ‴, so ½ D times that adds an error only at Δx³. ‖ρ₀‴‖₁ is half of
/// [`SMOOTH_THIRD_DERIVATIVE_L1_NORM`], and the five variables' errors add up to 5/2 of ρ's
/// ([`EULER_ENTROPY_ERROR_COEFFICIENT_LLF`]): (5/2)(¼)(48)(1/12 + (ν/s)²/6) = 5/2 + 5 (ν/s)²,
/// rounded to nine decimals.
///
/// No such term is derived for the shear wave and the simple wave, where the averages' conversion
/// to the primitive variables errs at Δx² and couples the fields, so their ceilings rest on this
/// anchor of the same code.
pub const EULER_ENTROPY_FROMM_ERROR_COEFFICIENT_SSP_RK2: f64 = 2.712_423_049;

/// The leading term of Fromm's L1 error with SSP-RK3 on the entropy wave at t = ¼, as the
/// coefficient of Δx².
///
/// As [`EULER_ENTROPY_FROMM_ERROR_COEFFICIENT_SSP_RK2`], but SSP-RK3's time error is of a higher
/// order, which leaves the spatial term, (5/2)(¼)(48)/12 = 5/2.
pub const EULER_ENTROPY_FROMM_ERROR_COEFFICIENT_SSP_RK3: f64 = 2.5;

/// The measured error ceilings of one Euler PLM row on the three smooth waves and on the vortex,
/// each as the coefficient of Δx².
#[derive(Clone, Copy, Debug)]
pub struct EulerCeilings {
    /// The row's limiter.
    pub limiter: Limiter,
    /// The row's Riemann solver.
    pub solver: RiemannSolver,
    /// The row's integrator.
    pub integrator: SspRungeKutta,
    /// The ceiling on the entropy wave.
    pub entropy: f64,
    /// The ceiling on the shear wave.
    pub shear: f64,
    /// The ceiling on the simple wave.
    pub simple: f64,
    /// The ceiling on the moving vortex in 2D.
    pub vortex: f64,
}

/// The error ceilings of the 18 Euler PLM rows on the smooth waves at t = ¼ and on the vortex, as
/// coefficients of Δx².
///
/// Every L1 error on the waves on N = 64, 128 and 256, summed over the five conserved variables, is
/// at most its coefficient · Δx².
///
/// Measured, as [`ERROR_CEILING_PLM_MINMOD_SSP_RK2`] is for advection (ADR-20261215-2128):
/// [`ERROR_CEILING_FACTOR`] times the largest error · N² of `reference`'s own PLM control with the
/// row's limiter, Riemann solver and integrator (`crate::euler`, written independently of
/// `kernels`), over those resolutions at [`COURANT_NUMBER`], rounded up to two decimals. So each
/// fails the control with twice its error. The control with Fromm's slope is held to
/// [`EULER_ENTROPY_FROMM_ERROR_COEFFICIENT_SSP_RK2`] and its like by the same code, with each flux.
///
/// **The vortex.** The field `vortex` is that of the moving vortex in 2D at t = ⅛, for the errors
/// on N × N cells with N = 32, 64 and 128 (the ADR's point 6), at the Courant number
/// [`MULTI_AXIS_COURANT_SHARE`] of the limit for two axes, 9/40. Its controls are those of
/// `crate::multi_axis`, unsplit and written independently of `kernels` too. With Fromm's slope
/// the same code is held to [`OBLIQUE_FROMM_ERROR_COEFFICIENT_EULER_SSP_RK2`] and its like on
/// the oblique wave, with each flux. No derived term is known for the vortex.
///
/// The controls' largest errors · N² were:
///
/// | Limiter | Solver | Integrator | Entropy wave | Shear wave | Simple wave | Vortex |
/// |---|---|---|---|---|---|---|
/// | minmod | LLF | SSP-RK2 | 37.245 | 53.615 | 30.745 | 59.784 |
/// | minmod | LLF | SSP-RK3 | 37.196 | 53.539 | 29.595 | 59.773 |
/// | minmod | HLLE | SSP-RK2 | 20.561 | 29.481 | 30.764 | 39.074 |
/// | minmod | HLLE | SSP-RK3 | 20.512 | 29.393 | 29.614 | 39.064 |
/// | minmod | HLLC | SSP-RK2 | 18.803 | 27.204 | 30.759 | 32.979 |
/// | minmod | HLLC | SSP-RK3 | 18.689 | 27.032 | 29.614 | 32.969 |
/// | van Leer | LLF | SSP-RK2 | 10.859 | 15.728 | 13.525 | 18.937 |
/// | van Leer | LLF | SSP-RK3 | 10.654 | 15.418 | 11.761 | 18.904 |
/// | van Leer | HLLE | SSP-RK2 | 7.951 | 11.475 | 13.524 | 14.227 |
/// | van Leer | HLLE | SSP-RK3 | 7.696 | 11.095 | 11.760 | 14.190 |
/// | van Leer | HLLC | SSP-RK2 | 7.672 | 11.113 | 13.524 | 12.787 |
/// | van Leer | HLLC | SSP-RK3 | 7.402 | 10.714 | 11.760 | 12.749 |
/// | MC | LLF | SSP-RK2 | 5.607 | 8.107 | 10.177 | 10.817 |
/// | MC | LLF | SSP-RK3 | 5.275 | 7.620 | 7.989 | 10.779 |
/// | MC | HLLE | SSP-RK2 | 5.434 | 7.850 | 10.143 | 9.115 |
/// | MC | HLLE | SSP-RK3 | 5.099 | 7.361 | 7.974 | 9.073 |
/// | MC | HLLC | SSP-RK2 | 5.402 | 7.808 | 10.143 | 8.708 |
/// | MC | HLLC | SSP-RK3 | 5.064 | 7.315 | 7.974 | 8.661 |
///
/// Provenance: measured on 2026-12-23, and re-measured on every run by
/// `the_euler_measured_ceilings_match_their_controls`, which fails if a control's error moves a
/// rounded value; the vortex's on 2026-12-31, and re-measured by
/// `the_vortex_ceilings_match_their_controls` and, on every grid, by
/// `every_vortex_control_passes_every_check_of_its_properties` of `crate::multi_axis`.
pub const ERROR_CEILINGS_EULER_PLM: [EulerCeilings; 18] = [
    EulerCeilings {
        limiter: Limiter::Minmod,
        solver: RiemannSolver::Llf,
        integrator: SspRungeKutta::Two,
        entropy: 55.87,
        shear: 80.43,
        simple: 46.12,
        vortex: 89.68,
    },
    EulerCeilings {
        limiter: Limiter::Minmod,
        solver: RiemannSolver::Llf,
        integrator: SspRungeKutta::Three,
        entropy: 55.8,
        shear: 80.31,
        simple: 44.4,
        vortex: 89.67,
    },
    EulerCeilings {
        limiter: Limiter::Minmod,
        solver: RiemannSolver::Hlle,
        integrator: SspRungeKutta::Two,
        entropy: 30.85,
        shear: 44.23,
        simple: 46.15,
        vortex: 58.62,
    },
    EulerCeilings {
        limiter: Limiter::Minmod,
        solver: RiemannSolver::Hlle,
        integrator: SspRungeKutta::Three,
        entropy: 30.77,
        shear: 44.09,
        simple: 44.43,
        vortex: 58.60,
    },
    EulerCeilings {
        limiter: Limiter::Minmod,
        solver: RiemannSolver::Hllc,
        integrator: SspRungeKutta::Two,
        entropy: 28.21,
        shear: 40.81,
        simple: 46.14,
        vortex: 49.47,
    },
    EulerCeilings {
        limiter: Limiter::Minmod,
        solver: RiemannSolver::Hllc,
        integrator: SspRungeKutta::Three,
        entropy: 28.04,
        shear: 40.55,
        simple: 44.43,
        vortex: 49.46,
    },
    EulerCeilings {
        limiter: Limiter::VanLeer,
        solver: RiemannSolver::Llf,
        integrator: SspRungeKutta::Two,
        entropy: 16.29,
        shear: 23.6,
        simple: 20.29,
        vortex: 28.41,
    },
    EulerCeilings {
        limiter: Limiter::VanLeer,
        solver: RiemannSolver::Llf,
        integrator: SspRungeKutta::Three,
        entropy: 15.99,
        shear: 23.13,
        simple: 17.65,
        vortex: 28.36,
    },
    EulerCeilings {
        limiter: Limiter::VanLeer,
        solver: RiemannSolver::Hlle,
        integrator: SspRungeKutta::Two,
        entropy: 11.93,
        shear: 17.22,
        simple: 20.29,
        vortex: 21.35,
    },
    EulerCeilings {
        limiter: Limiter::VanLeer,
        solver: RiemannSolver::Hlle,
        integrator: SspRungeKutta::Three,
        entropy: 11.55,
        shear: 16.65,
        simple: 17.65,
        vortex: 21.29,
    },
    EulerCeilings {
        limiter: Limiter::VanLeer,
        solver: RiemannSolver::Hllc,
        integrator: SspRungeKutta::Two,
        entropy: 11.51,
        shear: 16.67,
        simple: 20.29,
        vortex: 19.19,
    },
    EulerCeilings {
        limiter: Limiter::VanLeer,
        solver: RiemannSolver::Hllc,
        integrator: SspRungeKutta::Three,
        entropy: 11.11,
        shear: 16.08,
        simple: 17.65,
        vortex: 19.13,
    },
    EulerCeilings {
        limiter: Limiter::MonotonizedCentral,
        solver: RiemannSolver::Llf,
        integrator: SspRungeKutta::Two,
        entropy: 8.42,
        shear: 12.16,
        simple: 15.27,
        vortex: 16.23,
    },
    EulerCeilings {
        limiter: Limiter::MonotonizedCentral,
        solver: RiemannSolver::Llf,
        integrator: SspRungeKutta::Three,
        entropy: 7.92,
        shear: 11.43,
        simple: 11.99,
        vortex: 16.17,
    },
    EulerCeilings {
        limiter: Limiter::MonotonizedCentral,
        solver: RiemannSolver::Hlle,
        integrator: SspRungeKutta::Two,
        entropy: 8.16,
        shear: 11.78,
        simple: 15.22,
        vortex: 13.68,
    },
    EulerCeilings {
        limiter: Limiter::MonotonizedCentral,
        solver: RiemannSolver::Hlle,
        integrator: SspRungeKutta::Three,
        entropy: 7.65,
        shear: 11.05,
        simple: 11.97,
        vortex: 13.61,
    },
    EulerCeilings {
        limiter: Limiter::MonotonizedCentral,
        solver: RiemannSolver::Hllc,
        integrator: SspRungeKutta::Two,
        entropy: 8.11,
        shear: 11.72,
        simple: 15.22,
        vortex: 13.07,
    },
    EulerCeilings {
        limiter: Limiter::MonotonizedCentral,
        solver: RiemannSolver::Hllc,
        integrator: SspRungeKutta::Three,
        entropy: 7.6,
        shear: 10.98,
        simple: 11.97,
        vortex: 13.00,
    },
];

/// The rounding bound of the exact cell averages of Burgers' equation (`crate::burgers`).
///
/// Each is within this · N · ε of the exact average on N cells, N a power of two and at least 4,
/// and their mean within this · ε of the mass.
///
/// A Riemann problem's averages at the runs' end time are exact: every wave end is a whole
/// multiple of 1/32, so a cell holds one piece, and the piece's length times its value at the
/// midpoint, scaled by N, is the value, exact. The smooth profile's average is N [W(`ξ_b`) −
/// W(`ξ_a`)] with W = U₀ + ½ t u₀² at the feet of the cell's edges. In units of u, for the profile
/// with |c| = 1, |b| = ½ at t ≤ ¼, whose |u₀| ≤ 3/2, |u₀′| ≤ 8√3/9 < 1.54 and J = 1 + t u₀′ ≥
/// 0.615:
///
/// - u₀ at a foot: the four roundings of 16 (y (1 − y))² and the two of c + b · that, at most 4.5u,
///   and 1.54u more where ξ < 0 and y = ξ + 1 rounds: 6.1u. t = ¼ multiplies exactly, and ξ + t
///   u₀(ξ), near the edge x ≤ 1, rounds by u. So the computed ξ + t u₀(ξ) − x errs by at most 2.6u,
///   and its sign changes within 2.6u / 0.615 < 4.3u of the true foot;
/// - the foot: the bracket of at most `FOOT_WIDTH` = 8u holds that sign change, and its rounded
///   midpoint lies within 4u + u of it: at most 9.3u from the true foot, which moves W, whose slope
///   is u₀ J ≤ 1.5 (1 + 0.385) < 2.08, by at most 19.4u;
/// - W at the computed foot: the mass c + 8b/15, 1.6u; y where ξ < 0, u times the slope 1.5 of U₀;
///   the bump's integral b (8/15) y³ ((6y − 15) y + 10), whose bracket errs by at most 40u absolute
///   and is multiplied by at most 8/15 · ½, 10.7u, with 1.3u from the other products; the two
///   additions of values at most 1.5, 3u; ½ t u₀², 2.6u with u₀'s error; and the last addition,
///   1.5u: 22.2u, and 41.6u per edge with the foot's;
/// - the average: the two edges, 83.2u; the subtraction of the two W, u times |`W_b` − `W_a`| ≤
///   1.5/N, at most 0.4u at N ≥ 4; and the scaling by N is exact. So at most 83.6u N = 41.8 N ε.
///
/// 64 covers the 41.8 counted and the comparisons' own roundings: the quadrature it is compared
/// with, and the mass, where the edges' errors telescope to the two outer ones, 83.2u, the N
/// subtractions add at most 1.5u to the mean, and the compensated sum (`sum_compensated`) 3u:
/// 88u = 44 ε. A 60-digit evaluation of the same formulas found at most 7.3 N ε on the runs and
/// 1.1 ε on the mass. The checks compare L1 distances of order 10⁻⁴ and more, so this bound
/// matters only to the tests of the averages themselves.
pub const BURGERS_EXACT_AVERAGE_ROUNDING: f64 = 64.0;

/// The coefficient of the leading L1 error of a donor-cell scheme with forward Euler on the
/// smooth Burgers profile at t = ¼ (`crate::burgers`).
///
/// The error is about this · Δx, and the order-1 ceiling is [`ERROR_CEILING_FACTOR`] times it (the
/// plan's decision 4).
///
/// Derived, not measured. Upwind for u > 0 is `u_t` + (f(uᵢ) − f(uᵢ₋₁))/Δx = 0 with f = ½u², and
/// the backward difference is `f_x` − ½ Δx `f_xx` + O(Δx²). Forward Euler adds ½ Δt `u_tt`, and
/// `u_tt` = ∂x(f′(u)² `u_x`) = ∂x(u² `u_x`). With Δt = ν Δx / U, U = max |ū| = 3/2 and
/// ν = [`BURGERS_COURANT_NUMBER`], the modified equation is
/// `u_t` + `f_x` = Δx ∂x(β(u) `u_x`), β(u) = ½(u − ν u²/U): FVM §8.6 with the nonlinear
/// flux, and β(u) = ½(|u| − ν u²/U) for u < 0 by the mirror image. LLF, HLLE and Godunov agree
/// with upwind to leading order where u has one sign, as here. The error e obeys
/// `e_t` + (u e)_x = Δx ∂x(β `u_x`). Along a characteristic x = ξ + t u₀(ξ), with J = 1 + t u₀′(ξ),
/// `u_x` = u₀′/J and `D_t` J = u₀′, so `D_t`(e J) = Δx ∂ξ(β(u₀) u₀′/J), and with e = 0 at t = 0,
/// e J = Δx ∂ξ G with G(ξ) = β(u₀(ξ)) ln(1 + t u₀′(ξ)). So ‖e‖₁ = ∫ |e| J dξ = Δx `TV_ξ`(G).
///
/// The scheme's U is the largest average of the step, not of u₀: smooth Burgers keeps max |u|
/// until it breaks, and the averages' maximum falls below it by O(Δx) under the scheme's
/// dissipation, about Δx by t = ¼. That moves β by about 0.5 to 0.9 % at N = 32, and the
/// error only at O(Δx²). Small-t forms such as t ‖(β u₀′)′‖₁ = 0.718 are 5 % low at t = ¼, so the
/// logarithm stays. G is periodic with one maximum, 0.152 069 354 589 at ξ = 0.238 126 739 021, and
/// one minimum, −0.226 112 495 460 at ξ = 0.770 564 434 786, so `TV_ξ`(G) = 2 (max G − min G) =
/// 0.756 363 700 098. The value is that rounded to nine decimals; the test recomputes it with a
/// series for the logarithm and refines both extrema. u₀ is only C², its third derivative jumps
/// at ξ = 0, so the checks bound the L1 error and no max norm.
///
/// `reference`'s donor-cell controls (`crate::burgers`) measure error / (TV Δx) of 0.912, 0.952
/// and 0.975 (Godunov and HLLE) and 0.931, 0.964 and 0.982 (LLF) at N = 32, 64 and 128, and
/// 1.696, 1.838 and 1.913 with twice the dissipation β, so [`ERROR_CEILING_FACTOR`] passes the
/// first and fails the second at every N.
pub const BURGERS_ORDER_ONE_ERROR_COEFFICIENT: f64 = 0.756_363_700;

/// The leading term of Fromm's L1 error with SSP-RK3 on the smooth Burgers profile at t = ¼, as
/// the coefficient of Δx².
///
/// The error is about this · Δx². It anchors the PLM controls of
/// `crate::burgers`, as [`FROMM_ERROR_COEFFICIENT_SSP_RK3`] anchors advection's.
///
/// Fromm's semi-discrete error is the phase lead of [`FROMM_ERROR_COEFFICIENT_SSP_RK2`] with the
/// local speed: `u_t` + `f_x` = (Δx²/12) ∂x(u `u_xx`) + O(Δx³), where u > 0 (or u < 0) everywhere.
/// Along the characteristics, as in [`BURGERS_ORDER_ONE_ERROR_COEFFICIENT`], e J = Δx² ∂ξ H/12
/// with H(ξ) = u₀ u₀″ t (2 + t u₀′) / (2 J²), the integral over [0, t] of u `u_xx` = u₀ u₀″/J³.
/// So ‖e‖₁ = Δx² `TV_ξ`(H)/12. H has its maximum 4 at ξ = 0, a kink, and its minimum −3.560 728 2
/// at ξ = 0.603 16, so `TV_ξ`(H) = 15.121 456 446 9, and its twelfth is this, rounded to nine
/// decimals. SSP-RK3's time error is O(Δt³). The control measures 1.2618, 1.2579 and 1.2581 at
/// N = 64, 128 and 256.
pub const BURGERS_FROMM_ERROR_COEFFICIENT_SSP_RK3: f64 = 1.260_121_371;

/// The leading term of Fromm's L1 error with SSP-RK2 on the smooth Burgers profile at t = ¼, as
/// the coefficient of Δx².
///
/// As [`BURGERS_FROMM_ERROR_COEFFICIENT_SSP_RK3`], plus SSP-RK2's leading time error. SSP-RK2
/// is Heun's method, whose local error in the elementary differentials of `u_t` = F(u) = −u `u_x`
/// is Δt³ (F′F′F/6 − F″(F, F)/12) (Hairer, Nørsett and Wanner, *Solving Ordinary Differential
/// Equations I*, §II.2), which for Burgers is −Δt³ ∂x((1/4) u² `u_x²` + (1/6) u³ `u_xx`). With
/// Δt = ν Δx / U, U = 3/2, its contribution to e J is (ν²/U²) Δx² ∂ξ K, where
/// K(ξ) = t ((1/4) u₀² u₀′² / J + (1/12) u₀³ u₀″ (2 + t u₀′) / J²) is its integral along the
/// characteristic. So at ν = [`BURGERS_COURANT_NUMBER`], ‖e‖₁ = Δx² `TV_ξ`(H/12 + (ν²/U²) K),
/// whose maximum is 0.36 at ξ = 0 and minimum −0.343 65 at ξ = 0.594 32: this, rounded to nine
/// decimals. The control measures 1.3965, 1.3995 and 1.4028 at N = 64, 128 and 256.
pub const BURGERS_FROMM_ERROR_COEFFICIENT_SSP_RK2: f64 = 1.407_307_039;

/// The largest ratio of the L1 distance to the exact averages over the initial averages'
/// distance to them that the moved-correctly check of a Burgers Riemann problem admits
/// (`crate::burgers`).
///
/// A no-op has ratio 1. A consistent scheme smears each jump over a few cells and rounds each
/// fan's corners, so its distance falls as N grows: `reference`'s controls measure at most 0.33
/// (donor cell with LLF on problem 2 at N = 32), and PLM at most 0.16. A flux of u², which
/// moves the waves twice as fast, measures at least 0.65. ½ separates the two, as
/// [`MOVED_CORRECTLY_RATIO`] does for advection.
pub const BURGERS_MOVED_CORRECTLY_RATIO: f64 = 0.5;

/// The largest distance, in cells, between a Burgers shock's position as its mass places it and
/// its Rankine–Hugoniot position ½ + ½ (`u_L` + `u_R`) t (`crate::burgers`).
///
/// The window round the shock runs from midway in the constant state before it to midway in
/// the one after it, both cell edges for N ≥ 32. The exact mass M in it is `u_L` (`x_s` − `x_l`) +
/// `u_R` (`x_r` − `x_s`), so x̂ = (M + `u_L` `x_l` − `u_R` `x_r`)/(`u_L` − `u_R`) is the shock
/// position `x_s` when M is exact. A conservative scheme gets the mass right, and so the shock
/// speed (the Lax–Wendroff theorem, FVM §12.10), up to the smearing near the window's edges:
/// `reference`'s controls place the shock at most 0.06 cells off. A non-conservative update
/// puts it 1.04 to 8 cells off, and a flux of u², which moves it at twice the speed, 1.00 to
/// 10.2 cells. Half a cell separates them.
pub const BURGERS_SHOCK_POSITION_TOLERANCE: f64 = 0.5;

/// The largest ratio of the L1 distance to the exact averages over the transonic fan, and two
/// cells either side, over the distance of the unopened jump that the transonic check admits
/// (`crate::burgers`).
///
/// The unopened jump keeps `u_L` left of the wave's origin and `u_R` right of it, each cell of
/// the window at its own position, so that the margin cells past problem 3's fan head keep `u_R`
/// as the exact solution does: its distance is t = ¼ on problem 2 and t/2 + 2t = ⅝ on problem
/// 3, the margins adding nothing. Roe's flux without an entropy fix (FVM §12.3) holds an initial
/// jump from −1 to 1 there exactly, since f(−1) = f(1): ratio 1 on problem 2. On problem 3, from
/// −1 to 2, it keeps the sonic part from −1 to 1 as that stationary expansion shock and opens only
/// the fan from 1 to 2 over [t, 2t]. That leaves a distance of t/2 + t/2 = t against the unopened
/// jump's t/2 + 2t, a ratio of 0.4 to leading order, and its control measures 0.48, 0.45 and 0.43
/// at N = 32, 64 and 128, falling toward it. A scheme whose fan opens is within a few cells of the
/// exact fan: `reference`'s controls measure at most 0.20 (Godunov on problem 2 at N = 32) and
/// 0.15 on problem 3, and PLM at most 0.10. ¼ separates the two.
pub const BURGERS_TRANSONIC_RATIO: f64 = 0.25;

/// The coefficient K of the quadrature test of the smooth exact averages (`crate::burgers`):
/// composite Simpson with step h over a cell errs by at most K h⁴ on the average.
///
/// Simpson's error on an average is h⁴ max |`u_xxxx`| / 180 where u is smooth over the cell, which
/// holds because the image of the profile's kink, ξ = 0, lies on a cell edge at t = ¼
/// (x = t c = ±¼). With u = u₀(ξ), ∂x = J⁻¹ ∂ξ and J = 1 + t u₀′,
/// `u_xxxx` = u₀⁗/J⁵ − 10 t u₀″ u₀‴/J⁶ + 15 t² u₀″³/J⁷. For |b| = ½, |u₀⁗| = 192, |u₀‴| ≤ 96,
/// |u₀″| ≤ 16 and J ≥ 3/5 (8√3/9 · ¼ < 2/5), so |`u_xxxx`| ≤ 2470 + 82 305 + 137 175 < 222 000,
/// and 222 000 / 180 < 1234. 1250 rounds that up.
pub const BURGERS_QUADRATURE_COEFFICIENT: f64 = 1250.0;

/// The error ceiling of PLM with minmod, LLF and SSP-RK2 on the smooth Burgers
/// profile and its negation at t = ¼, as the coefficient of Δx²: every L1 error on N = 64, 128
/// and 256 is at most this · Δx².
///
/// Measured, as [`ERROR_CEILING_PLM_MINMOD_SSP_RK2`] is for advection (ADR-20261215-2128), one
/// per Burgers PLM row (the plan's "Checks"): [`ERROR_CEILING_FACTOR`] times the largest
/// error · N² of `reference`'s own control with that row's limiter, Riemann solver and
/// integrator (`crate::burgers`, written independently of `kernels` and held to Fromm's derived
/// error, [`BURGERS_FROMM_ERROR_COEFFICIENT_SSP_RK2`], by the same code), over those resolutions
/// and both signs, at [`BURGERS_COURANT_NUMBER`], rounded up to two decimals. So it fails the
/// control with twice its error. Provenance: measured on 2026-12-22, and re-measured on every
/// run by
/// `the_burgers_measured_ceilings_match_their_controls`, which fails if the control's error
/// moves the rounded value. The control's largest error · N² was 9.050971; 1.5 times that is
/// 13.576457.
pub const ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK2: f64 = 13.58;

/// The error ceiling of PLM with minmod, LLF and SSP-RK3, measured as
/// [`ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK2`] is.
///
/// The control's largest error · N² was 8.971587; 1.5 times that is 13.457380.
pub const ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK3: f64 = 13.46;

/// The error ceiling of PLM with minmod, HLLE and SSP-RK2, measured as
/// [`ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK2`] is.
///
/// The control's largest error · N² was 9.050731; 1.5 times that is 13.576096.
pub const ERROR_CEILING_BURGERS_PLM_MINMOD_HLLE_SSP_RK2: f64 = 13.58;

/// The error ceiling of PLM with minmod, HLLE and SSP-RK3, measured as
/// [`ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK2`] is.
///
/// The control's largest error · N² was 8.971308; 1.5 times that is 13.456962.
pub const ERROR_CEILING_BURGERS_PLM_MINMOD_HLLE_SSP_RK3: f64 = 13.46;

/// The error ceiling of PLM with minmod, the exact solver and SSP-RK2, measured as
/// [`ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK2`] is.
///
/// The control's largest error · N² was 9.050731; 1.5 times that is 13.576096.
pub const ERROR_CEILING_BURGERS_PLM_MINMOD_EXACT_SSP_RK2: f64 = 13.58;

/// The error ceiling of PLM with minmod, the exact solver and SSP-RK3, measured as
/// [`ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK2`] is.
///
/// The control's largest error · N² was 8.971308; 1.5 times that is 13.456962.
pub const ERROR_CEILING_BURGERS_PLM_MINMOD_EXACT_SSP_RK3: f64 = 13.46;

/// The error ceiling of PLM with van Leer, LLF and SSP-RK2, measured as
/// [`ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK2`] is.
///
/// The control's largest error · N² was 3.711912; 1.5 times that is 5.567868.
pub const ERROR_CEILING_BURGERS_PLM_VAN_LEER_LLF_SSP_RK2: f64 = 5.57;

/// The error ceiling of PLM with van Leer, LLF and SSP-RK3, measured as
/// [`ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK2`] is.
///
/// The control's largest error · N² was 3.512065; 1.5 times that is 5.268097.
pub const ERROR_CEILING_BURGERS_PLM_VAN_LEER_LLF_SSP_RK3: f64 = 5.27;

/// The error ceiling of PLM with van Leer, HLLE and SSP-RK2, measured as
/// [`ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK2`] is.
///
/// The control's largest error · N² was 3.711827; 1.5 times that is 5.567741.
pub const ERROR_CEILING_BURGERS_PLM_VAN_LEER_HLLE_SSP_RK2: f64 = 5.57;

/// The error ceiling of PLM with van Leer, HLLE and SSP-RK3, measured as
/// [`ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK2`] is.
///
/// The control's largest error · N² was 3.511985; 1.5 times that is 5.267977.
pub const ERROR_CEILING_BURGERS_PLM_VAN_LEER_HLLE_SSP_RK3: f64 = 5.27;

/// The error ceiling of PLM with van Leer, the exact solver and SSP-RK2, measured as
/// [`ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK2`] is.
///
/// The control's largest error · N² was 3.711827; 1.5 times that is 5.567741.
pub const ERROR_CEILING_BURGERS_PLM_VAN_LEER_EXACT_SSP_RK2: f64 = 5.57;

/// The error ceiling of PLM with van Leer, the exact solver and SSP-RK3, measured as
/// [`ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK2`] is.
///
/// The control's largest error · N² was 3.511985; 1.5 times that is 5.267977.
pub const ERROR_CEILING_BURGERS_PLM_VAN_LEER_EXACT_SSP_RK3: f64 = 5.27;

/// The error ceiling of PLM with MC, LLF and SSP-RK2, measured as
/// [`ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK2`] is.
///
/// The control's largest error · N² was 2.713412; 1.5 times that is 4.070118.
pub const ERROR_CEILING_BURGERS_PLM_MC_LLF_SSP_RK2: f64 = 4.08;

/// The error ceiling of PLM with MC, LLF and SSP-RK3, measured as
/// [`ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK2`] is.
///
/// The control's largest error · N² was 2.473972; 1.5 times that is 3.710959.
pub const ERROR_CEILING_BURGERS_PLM_MC_LLF_SSP_RK3: f64 = 3.72;

/// The error ceiling of PLM with MC, HLLE and SSP-RK2, measured as
/// [`ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK2`] is.
///
/// The control's largest error · N² was 2.713406; 1.5 times that is 4.070109.
pub const ERROR_CEILING_BURGERS_PLM_MC_HLLE_SSP_RK2: f64 = 4.08;

/// The error ceiling of PLM with MC, HLLE and SSP-RK3, measured as
/// [`ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK2`] is.
///
/// The control's largest error · N² was 2.473966; 1.5 times that is 3.710950.
pub const ERROR_CEILING_BURGERS_PLM_MC_HLLE_SSP_RK3: f64 = 3.72;

/// The error ceiling of PLM with MC, the exact solver and SSP-RK2, measured as
/// [`ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK2`] is.
///
/// The control's largest error · N² was 2.713406; 1.5 times that is 4.070109.
pub const ERROR_CEILING_BURGERS_PLM_MC_EXACT_SSP_RK2: f64 = 4.08;

/// The error ceiling of PLM with MC, the exact solver and SSP-RK3, measured as
/// [`ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK2`] is.
///
/// The control's largest error · N² was 2.473966; 1.5 times that is 3.710950.
pub const ERROR_CEILING_BURGERS_PLM_MC_EXACT_SSP_RK3: f64 = 3.72;

const _: () = assert!(COURANT_NUMBER < 1.0, "upwind at ν = 1 is an exact shift (COURANT_NUMBER)");
const _: () = assert!(
    BURGERS_COURANT_NUMBER < COURANT_NUMBER,
    "the Burgers runs step below advection's ν, at which OVERSHOOT_CONSTANT_BURGERS is counted",
);
const _: () = assert!(ORDER_SHORTFALL < 1.0, "a first-order scheme must still have to converge");
const _: () = assert!(ERROR_RATIO_FIRST_ORDER < 2.0, "2^(1 − δ) must be below first order's 2");
const _: () = assert!(ERROR_CEILING_FACTOR > 1.0, "the leading error term must pass the ceiling");
const _: () = assert!(ERROR_CEILING_FACTOR < 2.0, "twice the diffusion must fail the ceiling");
const _: () = assert!(MOVED_CORRECTLY_RATIO < 1.0, "a no-op scheme, at ratio 1, must fail");
const _: () = assert!(ERROR_RATIO_FIRST_ORDER > 1.0, "2^(1 − δ) must be above zeroth order's 1");

#[cfg(test)]
mod tests {
    use core::cmp::Ordering;
    use core::f64::consts::LN_2;
    use std::panic::resume_unwind;
    use std::thread;

    use base::index::{CellCount, CellIndex};

    use super::{
        BURGERS_COURANT_NUMBER, BURGERS_EXACT_AVERAGE_ROUNDING,
        BURGERS_FROMM_ERROR_COEFFICIENT_SSP_RK2, BURGERS_FROMM_ERROR_COEFFICIENT_SSP_RK3,
        BURGERS_MOVED_CORRECTLY_RATIO, BURGERS_ORDER_ONE_ERROR_COEFFICIENT,
        BURGERS_QUADRATURE_COEFFICIENT, BURGERS_SHOCK_POSITION_TOLERANCE, BURGERS_TRANSONIC_RATIO,
        CONSERVATION_CONSTANT, CONSERVATION_CONSTANT_BURGERS,
        CONSERVATION_CONSTANT_BURGERS_PLM_STAGE, CONSERVATION_CONSTANT_EULER,
        CONSERVATION_CONSTANT_EULER_PLM_STAGE, CONSERVATION_CONSTANT_PLM_STAGE,
        CONSERVATION_CONSTANT_SHALLOW_WATER, CONSERVATION_CONSTANT_SHALLOW_WATER_PLM_STAGE,
        COURANT_NUMBER, ERROR_CEILING_BURGERS_PLM_MC_EXACT_SSP_RK2,
        ERROR_CEILING_BURGERS_PLM_MC_EXACT_SSP_RK3, ERROR_CEILING_BURGERS_PLM_MC_HLLE_SSP_RK2,
        ERROR_CEILING_BURGERS_PLM_MC_HLLE_SSP_RK3, ERROR_CEILING_BURGERS_PLM_MC_LLF_SSP_RK2,
        ERROR_CEILING_BURGERS_PLM_MC_LLF_SSP_RK3, ERROR_CEILING_BURGERS_PLM_MINMOD_EXACT_SSP_RK2,
        ERROR_CEILING_BURGERS_PLM_MINMOD_EXACT_SSP_RK3,
        ERROR_CEILING_BURGERS_PLM_MINMOD_HLLE_SSP_RK2,
        ERROR_CEILING_BURGERS_PLM_MINMOD_HLLE_SSP_RK3,
        ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK2, ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK3,
        ERROR_CEILING_BURGERS_PLM_VAN_LEER_EXACT_SSP_RK2,
        ERROR_CEILING_BURGERS_PLM_VAN_LEER_EXACT_SSP_RK3,
        ERROR_CEILING_BURGERS_PLM_VAN_LEER_HLLE_SSP_RK2,
        ERROR_CEILING_BURGERS_PLM_VAN_LEER_HLLE_SSP_RK3,
        ERROR_CEILING_BURGERS_PLM_VAN_LEER_LLF_SSP_RK2,
        ERROR_CEILING_BURGERS_PLM_VAN_LEER_LLF_SSP_RK3, ERROR_CEILING_FACTOR,
        ERROR_CEILING_PLM_MC_SSP_RK2, ERROR_CEILING_PLM_MC_SSP_RK3,
        ERROR_CEILING_PLM_MINMOD_SSP_RK2, ERROR_CEILING_PLM_MINMOD_SSP_RK3,
        ERROR_CEILING_PLM_VAN_LEER_SSP_RK2, ERROR_CEILING_PLM_VAN_LEER_SSP_RK3,
        ERROR_CEILINGS_EULER_PLM, ERROR_CEILINGS_SHALLOW_WATER_PLM, ERROR_RATIO_FIRST_ORDER,
        ERROR_RATIO_MINMOD_RESIDUAL_TOLERANCE, ERROR_RATIO_RESIDUAL_TOLERANCE,
        ERROR_RATIO_SECOND_ORDER, ERROR_RATIO_SECOND_ORDER_MINMOD,
        ERROR_RATIO_SECOND_ORDER_RESIDUAL_TOLERANCE, EULER_ENTROPY_ERROR_COEFFICIENT_HLLC,
        EULER_ENTROPY_ERROR_COEFFICIENT_HLLE, EULER_ENTROPY_ERROR_COEFFICIENT_LLF,
        EULER_ENTROPY_FROMM_ERROR_COEFFICIENT_SSP_RK2,
        EULER_ENTROPY_FROMM_ERROR_COEFFICIENT_SSP_RK3, EULER_EXACT_AVERAGE_ROUNDING,
        EULER_MOVED_CORRECTLY_RATIO, EULER_OUTFLOW_RATIO, EULER_SHOCK_POSITION_TOLERANCE,
        EULER_SIMPLE_WAVE_FOOT_ROUNDING, EULER_SIMPLE_WAVE_QUADRATURE_COEFFICIENT,
        EULER_SMOOTH_AVERAGE_ROUNDING, EULER_SPEED_ROUNDING, EXACT_AVERAGE_ROUNDING, EulerCeilings,
        FROMM_ERROR_COEFFICIENT_SSP_RK2, FROMM_ERROR_COEFFICIENT_SSP_RK3,
        MOVED_CORRECTLY_CEILING_COEFFICIENT, MOVED_CORRECTLY_RATIO,
        MULTI_AXIS_CONSERVATION_CONSTANT_EULER, MULTI_AXIS_CONSERVATION_CONSTANT_SHALLOW_WATER,
        MULTI_AXIS_COURANT_SHARE, OBLIQUE_AVERAGE_ROUNDING,
        OBLIQUE_FROMM_ERROR_COEFFICIENT_EULER_SSP_RK2,
        OBLIQUE_FROMM_ERROR_COEFFICIENT_EULER_SSP_RK3,
        OBLIQUE_FROMM_ERROR_COEFFICIENT_SHALLOW_WATER_SSP_RK2,
        OBLIQUE_FROMM_ERROR_COEFFICIENT_SHALLOW_WATER_SSP_RK3, ORDER_SHORTFALL,
        ORDER_SHORTFALL_MINMOD, OVERSHOOT_CONSTANT, OVERSHOOT_CONSTANT_BURGERS,
        OVERSHOOT_CONSTANT_BURGERS_PLM_STAGE, OVERSHOOT_CONSTANT_PLM_STAGE,
        SHALLOW_WATER_ANCHOR_UNIT, SHALLOW_WATER_BED_ROUNDING,
        SHALLOW_WATER_EXACT_AVERAGE_ROUNDING, SHALLOW_WATER_LAKE_ROUNDING,
        SHALLOW_WATER_MOVED_CORRECTLY_RATIO, SHALLOW_WATER_OUTFLOW_RATIO,
        SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_HLLC, SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_HLLE,
        SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_LLF,
        SHALLOW_WATER_SHEAR_FROMM_ERROR_COEFFICIENT_SSP_RK2,
        SHALLOW_WATER_SHEAR_FROMM_ERROR_COEFFICIENT_SSP_RK3,
        SHALLOW_WATER_SHOCK_POSITION_TOLERANCE, SHALLOW_WATER_SIMPLE_WAVE_FOOT_ROUNDING,
        SHALLOW_WATER_SIMPLE_WAVE_QUADRATURE_COEFFICIENT, SHALLOW_WATER_SLOPE_BALANCE_ROUNDING,
        SHALLOW_WATER_SMOOTH_AVERAGE_ROUNDING, SHALLOW_WATER_SPEED_ROUNDING,
        SHALLOW_WATER_STEADY_BERNOULLI_ROUNDING, SHALLOW_WATER_STEADY_QUADRATURE_COEFFICIENT,
        SHALLOW_WATER_WINDOW_SHARE, SMOOTH_CURVATURE_L1_NORM, SMOOTH_THIRD_DERIVATIVE_L1_NORM,
        STEP_COUNT_ROUNDING, STEP_RULE_ROUNDING, ShallowWaterCeilings, VORTEX_BALANCE_ROUNDING,
        VORTEX_PLANE_SHARE, VORTEX_QUADRATURE_SHARE,
    };
    use crate::advection::{RESOLUTIONS_ORDER_TWO, smooth_errors};
    use crate::burgers::controls::{
        DonorCell, DoubleDissipation, Godunov, Hlle, Llf, PlmBurgers, Solver,
    };
    use crate::burgers::{Sign, measured_coefficient, smooth_errors as burgers_smooth_errors};
    use crate::checks::euler::square_root;
    use crate::checks::invariants::sum_compensated;
    use crate::checks::lake::{LAKES, LakeBed};
    use crate::checks::plm::{Central, Fromm, Minmod, Plm, Rk2, Rk3, Slope, Stages, VanLeer};
    use crate::checks::rusanov::{KeepsAverages, PrimitiveUpdate, Rusanov, WrongGas};
    use crate::checks::steps::STEP_LIMIT;
    use crate::checks::{Check, SPEEDS};
    use crate::combinations::{Row, rows_with};
    use crate::contract::{
        BurgersScheme, EulerScheme, EulerVariable, Limiter, Method, ShallowWaterScheme,
        ShallowWaterVariable, SspRungeKutta, System, euler_row, largest_magnitude,
        shallow_water_row,
    };
    use crate::euler::controls::{
        DonorCell as EulerCell, DoubleDissipation as EulerDoubled, Ends, Godunov as EulerGodunov,
        Hllc, Hlle as EulerHlle, Llf as EulerLlf, PeriodicLow, ReflectingHigh, ReflectingLow,
        Solver as EulerSolver,
    };
    use crate::euler::exact::{Riemann, Side, Solution, smaller};
    use crate::euler::plm::Plm as EulerPlm;
    use crate::euler::smooth::{SmoothWave, smooth_errors as euler_smooth_errors};
    use crate::euler::{
        Flow, ISOLATED_SHOCKS, OUTFLOW_END_TIME, RESOLUTIONS, RiemannProblem, RiemannSolver,
        shock_errors,
    };
    use crate::multi_axis::exact::{
        RESOLUTIONS as BOX_RESOLUTIONS, oblique_error, vortex_ceiling, vortex_errors,
    };
    use crate::multi_axis::oblique::Oblique;
    use crate::multi_axis::plm::{Fluid, GasChoice, Recipe, Reconstruction, Sweep, WaterChoice};
    use crate::multi_axis::vortex::Whirl;
    use crate::multi_axis::{Euler, ShallowWater};
    use crate::shallow_water::controls::{
        DonorCell as WaterCell, DoubleDissipation as WaterDoubled, Godunov as WaterGodunov,
        HalfGravity, Hllc as WaterHllc, Hlle as WaterHlle, Llf as WaterLlf, Solver as WaterFlux,
        Still,
    };
    use crate::shallow_water::exact::{
        GRAVITY, Riemann as WaterRiemann, Side as WaterSide, Solution as WaterSolution,
        State as WaterState,
    };
    use crate::shallow_water::plm::Plm as WaterPlm;
    use crate::shallow_water::smooth::{
        SmoothWave as WaterWave, smooth_errors as water_smooth_errors,
    };
    use crate::shallow_water::{
        Flow as WaterFlow, ISOLATED_SHOCKS as WATER_SHOCKS, RESOLUTIONS as WATER_RESOLUTIONS,
        RiemannProblem as WaterProblem, RiemannSolver as WaterSolver,
        shock_errors as water_shock_errors,
    };

    /// Every threshold with its name, for the checks that apply to all of them. Every `pub const`
    /// of this file belongs in this list, but the tables [`ERROR_CEILINGS_EULER_PLM`] and
    /// [`ERROR_CEILINGS_SHALLOW_WATER_PLM`], whose every value
    /// `the_euler_measured_ceilings_match_their_controls`,
    /// `the_shallow_water_measured_ceilings_match_their_controls`,
    /// `the_measured_ceilings_over_a_bed_match_their_controls`,
    /// `the_hydrostatic_hllc_ceilings_match_their_controls`,
    /// `the_vortex_ceilings_match_their_controls` and, of `crate::multi_axis`,
    /// `every_vortex_control_passes_every_check_of_its_properties` and
    /// `every_hydrostatic_hllc_control_passes_the_checks_on_the_vortex` check.
    const THRESHOLDS: [(&str, f64); 108] = [
        ("COURANT_NUMBER", COURANT_NUMBER),
        ("BURGERS_COURANT_NUMBER", BURGERS_COURANT_NUMBER),
        ("ORDER_SHORTFALL", ORDER_SHORTFALL),
        ("ERROR_RATIO_FIRST_ORDER", ERROR_RATIO_FIRST_ORDER),
        ("ERROR_RATIO_RESIDUAL_TOLERANCE", ERROR_RATIO_RESIDUAL_TOLERANCE),
        ("ERROR_CEILING_FACTOR", ERROR_CEILING_FACTOR),
        ("SMOOTH_CURVATURE_L1_NORM", SMOOTH_CURVATURE_L1_NORM),
        ("MOVED_CORRECTLY_RATIO", MOVED_CORRECTLY_RATIO),
        ("MOVED_CORRECTLY_CEILING_COEFFICIENT", MOVED_CORRECTLY_CEILING_COEFFICIENT),
        ("CONSERVATION_CONSTANT", CONSERVATION_CONSTANT),
        ("OVERSHOOT_CONSTANT", OVERSHOOT_CONSTANT),
        ("STEP_COUNT_ROUNDING", STEP_COUNT_ROUNDING),
        ("EXACT_AVERAGE_ROUNDING", EXACT_AVERAGE_ROUNDING),
        ("ORDER_SHORTFALL_MINMOD", ORDER_SHORTFALL_MINMOD),
        ("ERROR_RATIO_SECOND_ORDER", ERROR_RATIO_SECOND_ORDER),
        (
            "ERROR_RATIO_SECOND_ORDER_RESIDUAL_TOLERANCE",
            ERROR_RATIO_SECOND_ORDER_RESIDUAL_TOLERANCE,
        ),
        ("ERROR_RATIO_SECOND_ORDER_MINMOD", ERROR_RATIO_SECOND_ORDER_MINMOD),
        ("ERROR_RATIO_MINMOD_RESIDUAL_TOLERANCE", ERROR_RATIO_MINMOD_RESIDUAL_TOLERANCE),
        ("SMOOTH_THIRD_DERIVATIVE_L1_NORM", SMOOTH_THIRD_DERIVATIVE_L1_NORM),
        ("FROMM_ERROR_COEFFICIENT_SSP_RK2", FROMM_ERROR_COEFFICIENT_SSP_RK2),
        ("FROMM_ERROR_COEFFICIENT_SSP_RK3", FROMM_ERROR_COEFFICIENT_SSP_RK3),
        ("ERROR_CEILING_PLM_MINMOD_SSP_RK2", ERROR_CEILING_PLM_MINMOD_SSP_RK2),
        ("ERROR_CEILING_PLM_MINMOD_SSP_RK3", ERROR_CEILING_PLM_MINMOD_SSP_RK3),
        ("ERROR_CEILING_PLM_VAN_LEER_SSP_RK2", ERROR_CEILING_PLM_VAN_LEER_SSP_RK2),
        ("ERROR_CEILING_PLM_VAN_LEER_SSP_RK3", ERROR_CEILING_PLM_VAN_LEER_SSP_RK3),
        ("ERROR_CEILING_PLM_MC_SSP_RK2", ERROR_CEILING_PLM_MC_SSP_RK2),
        ("ERROR_CEILING_PLM_MC_SSP_RK3", ERROR_CEILING_PLM_MC_SSP_RK3),
        ("CONSERVATION_CONSTANT_PLM_STAGE", CONSERVATION_CONSTANT_PLM_STAGE),
        ("OVERSHOOT_CONSTANT_PLM_STAGE", OVERSHOOT_CONSTANT_PLM_STAGE),
        ("CONSERVATION_CONSTANT_BURGERS", CONSERVATION_CONSTANT_BURGERS),
        ("CONSERVATION_CONSTANT_BURGERS_PLM_STAGE", CONSERVATION_CONSTANT_BURGERS_PLM_STAGE),
        ("OVERSHOOT_CONSTANT_BURGERS", OVERSHOOT_CONSTANT_BURGERS),
        ("OVERSHOOT_CONSTANT_BURGERS_PLM_STAGE", OVERSHOOT_CONSTANT_BURGERS_PLM_STAGE),
        ("STEP_RULE_ROUNDING", STEP_RULE_ROUNDING),
        ("CONSERVATION_CONSTANT_EULER", CONSERVATION_CONSTANT_EULER),
        ("CONSERVATION_CONSTANT_EULER_PLM_STAGE", CONSERVATION_CONSTANT_EULER_PLM_STAGE),
        ("EULER_SPEED_ROUNDING", EULER_SPEED_ROUNDING),
        ("EULER_EXACT_AVERAGE_ROUNDING", EULER_EXACT_AVERAGE_ROUNDING),
        ("EULER_MOVED_CORRECTLY_RATIO", EULER_MOVED_CORRECTLY_RATIO),
        ("EULER_SHOCK_POSITION_TOLERANCE", EULER_SHOCK_POSITION_TOLERANCE),
        ("EULER_OUTFLOW_RATIO", EULER_OUTFLOW_RATIO),
        ("EULER_SMOOTH_AVERAGE_ROUNDING", EULER_SMOOTH_AVERAGE_ROUNDING),
        ("EULER_SIMPLE_WAVE_FOOT_ROUNDING", EULER_SIMPLE_WAVE_FOOT_ROUNDING),
        ("EULER_SIMPLE_WAVE_QUADRATURE_COEFFICIENT", EULER_SIMPLE_WAVE_QUADRATURE_COEFFICIENT),
        ("EULER_ENTROPY_ERROR_COEFFICIENT_LLF", EULER_ENTROPY_ERROR_COEFFICIENT_LLF),
        ("EULER_ENTROPY_ERROR_COEFFICIENT_HLLE", EULER_ENTROPY_ERROR_COEFFICIENT_HLLE),
        ("EULER_ENTROPY_ERROR_COEFFICIENT_HLLC", EULER_ENTROPY_ERROR_COEFFICIENT_HLLC),
        (
            "EULER_ENTROPY_FROMM_ERROR_COEFFICIENT_SSP_RK2",
            EULER_ENTROPY_FROMM_ERROR_COEFFICIENT_SSP_RK2,
        ),
        (
            "EULER_ENTROPY_FROMM_ERROR_COEFFICIENT_SSP_RK3",
            EULER_ENTROPY_FROMM_ERROR_COEFFICIENT_SSP_RK3,
        ),
        ("BURGERS_EXACT_AVERAGE_ROUNDING", BURGERS_EXACT_AVERAGE_ROUNDING),
        ("BURGERS_ORDER_ONE_ERROR_COEFFICIENT", BURGERS_ORDER_ONE_ERROR_COEFFICIENT),
        ("BURGERS_FROMM_ERROR_COEFFICIENT_SSP_RK3", BURGERS_FROMM_ERROR_COEFFICIENT_SSP_RK3),
        ("BURGERS_FROMM_ERROR_COEFFICIENT_SSP_RK2", BURGERS_FROMM_ERROR_COEFFICIENT_SSP_RK2),
        ("BURGERS_MOVED_CORRECTLY_RATIO", BURGERS_MOVED_CORRECTLY_RATIO),
        ("BURGERS_SHOCK_POSITION_TOLERANCE", BURGERS_SHOCK_POSITION_TOLERANCE),
        ("BURGERS_TRANSONIC_RATIO", BURGERS_TRANSONIC_RATIO),
        ("BURGERS_QUADRATURE_COEFFICIENT", BURGERS_QUADRATURE_COEFFICIENT),
        (
            "ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK2",
            ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK2,
        ),
        (
            "ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK3",
            ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK3,
        ),
        (
            "ERROR_CEILING_BURGERS_PLM_MINMOD_HLLE_SSP_RK2",
            ERROR_CEILING_BURGERS_PLM_MINMOD_HLLE_SSP_RK2,
        ),
        (
            "ERROR_CEILING_BURGERS_PLM_MINMOD_HLLE_SSP_RK3",
            ERROR_CEILING_BURGERS_PLM_MINMOD_HLLE_SSP_RK3,
        ),
        (
            "ERROR_CEILING_BURGERS_PLM_MINMOD_EXACT_SSP_RK2",
            ERROR_CEILING_BURGERS_PLM_MINMOD_EXACT_SSP_RK2,
        ),
        (
            "ERROR_CEILING_BURGERS_PLM_MINMOD_EXACT_SSP_RK3",
            ERROR_CEILING_BURGERS_PLM_MINMOD_EXACT_SSP_RK3,
        ),
        (
            "ERROR_CEILING_BURGERS_PLM_VAN_LEER_LLF_SSP_RK2",
            ERROR_CEILING_BURGERS_PLM_VAN_LEER_LLF_SSP_RK2,
        ),
        (
            "ERROR_CEILING_BURGERS_PLM_VAN_LEER_LLF_SSP_RK3",
            ERROR_CEILING_BURGERS_PLM_VAN_LEER_LLF_SSP_RK3,
        ),
        (
            "ERROR_CEILING_BURGERS_PLM_VAN_LEER_HLLE_SSP_RK2",
            ERROR_CEILING_BURGERS_PLM_VAN_LEER_HLLE_SSP_RK2,
        ),
        (
            "ERROR_CEILING_BURGERS_PLM_VAN_LEER_HLLE_SSP_RK3",
            ERROR_CEILING_BURGERS_PLM_VAN_LEER_HLLE_SSP_RK3,
        ),
        (
            "ERROR_CEILING_BURGERS_PLM_VAN_LEER_EXACT_SSP_RK2",
            ERROR_CEILING_BURGERS_PLM_VAN_LEER_EXACT_SSP_RK2,
        ),
        (
            "ERROR_CEILING_BURGERS_PLM_VAN_LEER_EXACT_SSP_RK3",
            ERROR_CEILING_BURGERS_PLM_VAN_LEER_EXACT_SSP_RK3,
        ),
        ("ERROR_CEILING_BURGERS_PLM_MC_LLF_SSP_RK2", ERROR_CEILING_BURGERS_PLM_MC_LLF_SSP_RK2),
        ("ERROR_CEILING_BURGERS_PLM_MC_LLF_SSP_RK3", ERROR_CEILING_BURGERS_PLM_MC_LLF_SSP_RK3),
        ("ERROR_CEILING_BURGERS_PLM_MC_HLLE_SSP_RK2", ERROR_CEILING_BURGERS_PLM_MC_HLLE_SSP_RK2),
        ("ERROR_CEILING_BURGERS_PLM_MC_HLLE_SSP_RK3", ERROR_CEILING_BURGERS_PLM_MC_HLLE_SSP_RK3),
        ("ERROR_CEILING_BURGERS_PLM_MC_EXACT_SSP_RK2", ERROR_CEILING_BURGERS_PLM_MC_EXACT_SSP_RK2),
        ("ERROR_CEILING_BURGERS_PLM_MC_EXACT_SSP_RK3", ERROR_CEILING_BURGERS_PLM_MC_EXACT_SSP_RK3),
        ("CONSERVATION_CONSTANT_SHALLOW_WATER", CONSERVATION_CONSTANT_SHALLOW_WATER),
        (
            "CONSERVATION_CONSTANT_SHALLOW_WATER_PLM_STAGE",
            CONSERVATION_CONSTANT_SHALLOW_WATER_PLM_STAGE,
        ),
        ("SHALLOW_WATER_SPEED_ROUNDING", SHALLOW_WATER_SPEED_ROUNDING),
        ("SHALLOW_WATER_BED_ROUNDING", SHALLOW_WATER_BED_ROUNDING),
        ("SHALLOW_WATER_LAKE_ROUNDING", SHALLOW_WATER_LAKE_ROUNDING),
        ("MULTI_AXIS_COURANT_SHARE", MULTI_AXIS_COURANT_SHARE),
        ("MULTI_AXIS_CONSERVATION_CONSTANT_EULER", MULTI_AXIS_CONSERVATION_CONSTANT_EULER),
        (
            "MULTI_AXIS_CONSERVATION_CONSTANT_SHALLOW_WATER",
            MULTI_AXIS_CONSERVATION_CONSTANT_SHALLOW_WATER,
        ),
        ("VORTEX_QUADRATURE_SHARE", VORTEX_QUADRATURE_SHARE),
        ("VORTEX_BALANCE_ROUNDING", VORTEX_BALANCE_ROUNDING),
        ("VORTEX_PLANE_SHARE", VORTEX_PLANE_SHARE),
        ("OBLIQUE_AVERAGE_ROUNDING", OBLIQUE_AVERAGE_ROUNDING),
        (
            "OBLIQUE_FROMM_ERROR_COEFFICIENT_EULER_SSP_RK2",
            OBLIQUE_FROMM_ERROR_COEFFICIENT_EULER_SSP_RK2,
        ),
        (
            "OBLIQUE_FROMM_ERROR_COEFFICIENT_EULER_SSP_RK3",
            OBLIQUE_FROMM_ERROR_COEFFICIENT_EULER_SSP_RK3,
        ),
        (
            "OBLIQUE_FROMM_ERROR_COEFFICIENT_SHALLOW_WATER_SSP_RK2",
            OBLIQUE_FROMM_ERROR_COEFFICIENT_SHALLOW_WATER_SSP_RK2,
        ),
        (
            "OBLIQUE_FROMM_ERROR_COEFFICIENT_SHALLOW_WATER_SSP_RK3",
            OBLIQUE_FROMM_ERROR_COEFFICIENT_SHALLOW_WATER_SSP_RK3,
        ),
        ("SHALLOW_WATER_ANCHOR_UNIT", SHALLOW_WATER_ANCHOR_UNIT),
        ("SHALLOW_WATER_EXACT_AVERAGE_ROUNDING", SHALLOW_WATER_EXACT_AVERAGE_ROUNDING),
        ("SHALLOW_WATER_MOVED_CORRECTLY_RATIO", SHALLOW_WATER_MOVED_CORRECTLY_RATIO),
        ("SHALLOW_WATER_SHOCK_POSITION_TOLERANCE", SHALLOW_WATER_SHOCK_POSITION_TOLERANCE),
        ("SHALLOW_WATER_OUTFLOW_RATIO", SHALLOW_WATER_OUTFLOW_RATIO),
        ("SHALLOW_WATER_SMOOTH_AVERAGE_ROUNDING", SHALLOW_WATER_SMOOTH_AVERAGE_ROUNDING),
        ("SHALLOW_WATER_SIMPLE_WAVE_FOOT_ROUNDING", SHALLOW_WATER_SIMPLE_WAVE_FOOT_ROUNDING),
        (
            "SHALLOW_WATER_SIMPLE_WAVE_QUADRATURE_COEFFICIENT",
            SHALLOW_WATER_SIMPLE_WAVE_QUADRATURE_COEFFICIENT,
        ),
        ("SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_LLF", SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_LLF),
        ("SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_HLLE", SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_HLLE),
        ("SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_HLLC", SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_HLLC),
        (
            "SHALLOW_WATER_SHEAR_FROMM_ERROR_COEFFICIENT_SSP_RK2",
            SHALLOW_WATER_SHEAR_FROMM_ERROR_COEFFICIENT_SSP_RK2,
        ),
        (
            "SHALLOW_WATER_SHEAR_FROMM_ERROR_COEFFICIENT_SSP_RK3",
            SHALLOW_WATER_SHEAR_FROMM_ERROR_COEFFICIENT_SSP_RK3,
        ),
        ("SHALLOW_WATER_STEADY_BERNOULLI_ROUNDING", SHALLOW_WATER_STEADY_BERNOULLI_ROUNDING),
        (
            "SHALLOW_WATER_STEADY_QUADRATURE_COEFFICIENT",
            SHALLOW_WATER_STEADY_QUADRATURE_COEFFICIENT,
        ),
        ("SHALLOW_WATER_SLOPE_BALANCE_ROUNDING", SHALLOW_WATER_SLOPE_BALANCE_ROUNDING),
        ("SHALLOW_WATER_WINDOW_SHARE", SHALLOW_WATER_WINDOW_SHARE),
    ];

    /// The end times of the reference runs, as fractions: t = 1/4 (order) and t = 3/10 (pulse).
    const END_TIMES: [Fraction; 2] =
        [Fraction { numerator: 1, denominator: 4 }, Fraction { numerator: 3, denominator: 10 }];

    /// An unsigned 576-bit integer, its nine `u64` limbs least significant first.
    type Wide = [u64; 9];

    /// A non-negative rational number, for derivations that must be exact.
    #[derive(Clone, Copy)]
    struct Fraction {
        /// The numerator.
        numerator: u128,
        /// The denominator, positive.
        denominator: u128,
    }

    // Goal: no threshold is zero, negative, infinite or NaN, any of which would make a check
    // pass or fail whatever the scheme does. Method: each value of the list of all thresholds
    // must be finite and above zero; the comparisons fail on NaN.
    #[test]
    fn every_threshold_is_finite_and_positive() {
        for (name, value) in THRESHOLDS {
            assert!(value.is_finite(), "{name} must be finite, is {value}");
            assert!(value > 0.0, "{name} must be positive, is {value}");
        }
    }

    // Goal: each M0 constant but the two irrational ones, which the test below checks, has the
    // value its doc comment derives, so an empty or edited file fails. Method: redo each
    // derivation in integers where it is exact, else in floating point where the bound it checks
    // leaves a wide margin, and compare bitwise or against the bounds that the derivation sets.
    #[test]
    fn m0_constants_match_their_derivations() {
        m0_constants_courant_number();
        m0_constants_order();
        m0_constants_moved_correctly();
        m0_constants_rounding();
        m0_constants_exact_averages();
    }

    // Goal: the Burgers runs' Courant number is 3/10, below the least Courant limit of a
    // Burgers row, ⅓, and below advection's, and no run whose max |ū| stays at 1 or 2 has a
    // whole step count at t = ¼, so a scheme that never shortens its last step fails the step
    // rule. Method: compare bitwise, and count t max |ū| N / ν = 10 max |ū| N / 12 in integers
    // for N from 2⁵ to 2¹².
    #[test]
    fn the_burgers_courant_number_keeps_the_rows_and_no_whole_step_count() {
        let courant = BURGERS_COURANT_NUMBER;
        assert_eq!(courant.to_bits(), (3.0_f64 / 10.0).to_bits(), "ν must be 3/10");
        assert!(courant < 1.0 / 3.0, "ν must be below ⅓, the least limit of a Burgers row");
        assert!(
            courant < COURANT_NUMBER,
            "ν must be below advection's, where OVERSHOOT_CONSTANT_BURGERS counts",
        );
        for exponent in 5_u32..=12 {
            let cells = u128::from(1_u32 << exponent);
            for largest in [1_u128, 2] {
                // The count t M N / ν, with t = 1/4 and ν = 3/10, is (10 · M · N) / (4 · 3).
                let remainder = (10 * largest * cells).rem_euclid(4 * 3);
                assert_ne!(remainder, 0, "the step count at N = {cells}, M = {largest} is whole");
            }
        }
    }

    // Goal: the two irrational constants are correctly rounded, and a value one ulp off is
    // caught. Method: ‖u₀″‖₁ exactly, in `u128`, from its derivation; 2^0.9 exactly, in 576-bit
    // integers, and through the residual c¹⁰ − 2⁹ against its named tolerance. Both neighbours
    // of each constant must fail every check.
    #[test]
    fn derived_constants_are_correctly_rounded_and_their_neighbours_fail() {
        let norm_squared = curvature_norm_squared();
        assert!(
            is_root_correctly_rounded(SMOOTH_CURVATURE_L1_NORM, norm_squared),
            "SMOOTH_CURVATURE_L1_NORM must be √(4096/27) correctly rounded",
        );
        for neighbour in [SMOOTH_CURVATURE_L1_NORM.next_down(), SMOOTH_CURVATURE_L1_NORM.next_up()]
        {
            assert!(
                !is_root_correctly_rounded(neighbour, norm_squared),
                "the neighbour {neighbour} of SMOOTH_CURVATURE_L1_NORM must fail",
            );
        }

        assert!(
            is_ratio_correctly_rounded(ERROR_RATIO_FIRST_ORDER),
            "ERROR_RATIO_FIRST_ORDER must be 2^0.9 correctly rounded",
        );
        let residual = ratio_residual(ERROR_RATIO_FIRST_ORDER);
        assert!(
            residual.abs() <= ERROR_RATIO_RESIDUAL_TOLERANCE,
            "ERROR_RATIO_FIRST_ORDER must solve c¹⁰ = 2⁹, residual {residual}",
        );
        for neighbour in [ERROR_RATIO_FIRST_ORDER.next_down(), ERROR_RATIO_FIRST_ORDER.next_up()] {
            assert!(
                !is_ratio_correctly_rounded(neighbour),
                "the neighbour {neighbour} of ERROR_RATIO_FIRST_ORDER must not be 2^0.9 rounded",
            );
            let neighbour_residual = ratio_residual(neighbour);
            assert!(
                neighbour_residual.abs() > ERROR_RATIO_RESIDUAL_TOLERANCE,
                "the neighbour {neighbour} of ERROR_RATIO_FIRST_ORDER must fail, residual \
                 {neighbour_residual}",
            );
        }
    }

    // Goal: each constant that M0b adds and derives has the value its doc comment derives, and
    // each irrational one is correctly rounded with both neighbours failing, so an edited value
    // fails. Method: redo each derivation in integers or exact dyadic arithmetic; the ratios
    // 2^1.9 and 2^1.8 exactly in 576-bit integers and through their residuals.
    #[test]
    fn m0b_constants_match_their_derivations() {
        m0b_constants_order();
        m0b_constants_ratios();
        m0b_constants_fromm();
        m0b_constants_rounding();
    }

    // Goal: each margin that M1 adds for Burgers has the value its doc comment derives from the
    // roundings it counts, and allows a few roundings more but not many, so an edited value or
    // count fails; and the entropy margins' spare step covers their terms of order ε², in one
    // step and up to the step limit. Method: recount each flux's roundings j, HLLE's on a grid of
    // face states to find its largest, recompute each bound at its Courant number, and compare
    // bitwise and with the neighbouring counts that must pass and fail.
    #[test]
    fn m1_margins_match_their_derivations() {
        let fluxes = m1_flux_roundings();
        m1_constants_conservation();
        m1_constants_overshoot(fluxes);
        m1_constants_step_rule();
        m1_constants_entropy();
    }

    /// The roundings j of each Burgers flux in units of u M², and its Lipschitz constant ℓ in
    /// units of M, as `OVERSHOOT_CONSTANT_BURGERS` and `OVERSHOOT_CONSTANT_BURGERS_PLM_STAGE`
    /// count them: the exact flux, LLF and HLLE, in that order.
    fn m1_flux_roundings() -> [(f64, f64); 3] {
        // LLF at the shock u_L = M = −u_R: the half sum ½ (½ + ½ + 1), the jump and its product
        // with ½ s, 1 + 1, and the final subtraction, |F| = 3/2.
        let llf: f64 = 0.5 * (0.5 + 0.5 + 1.0) + (1.0 + 1.0) + 1.5;
        assert_eq!(llf.to_bits(), 4.5_f64.to_bits(), "LLF rounds by at most 4.5 u M²");
        // HLLE with face states p = |u_L| and q = |u_R| in units of M, on a grid of 1/16.
        let (mut weighted, mut textbook) = (0.0_f64, 0.0_f64);
        let grid = (0_u32..=16).flat_map(|p_step| (1_u32..=16).map(move |q| (p_step, q)));
        for (p_step, q_step) in grid {
            let (p, q) = (f64::from(p_step) / 16.0, f64::from(q_step) / 16.0);
            let width = p + q;
            // A shock, u_L = p and u_R = −q, F = ½ (p² + pq + q²): the products' 4 roundings
            // and their sum's one, the jump term's 7, and the final addition's one.
            let shock_flux = 0.5 * p * p + 0.5 * p * q + 0.5 * q * q;
            let cubes = 0.5 * p * p * p + 0.5 * q * q * q;
            let shock = 5.0 * cubes / width + 7.0 * p * q + shock_flux;
            // A transonic rarefaction, u_L = −p and u_R = q, F = −½ pq.
            let fan = 5.0 * (0.5 * p * p * q + 0.5 * p * q * q) / width + 7.0 * p * q + 0.5 * p * q;
            // The textbook form, over W: at a shock, whose numerator's terms have one sign, 4
            // roundings in each term; at a rarefaction 3 in each and the final sum's 1 on the
            // numerator, 5u pq in all; and the width and the division, 2 |F|.
            let shock_textbook = 4.0 * (cubes + p * q * width) / width + 2.0 * shock_flux;
            let fan_textbook = 5.0 * p * q + 2.0 * 0.5 * p * q;
            weighted = larger(weighted, larger(shock, fan));
            textbook = larger(textbook, larger(shock_textbook, fan_textbook));
        }
        assert_eq!(weighted.to_bits(), 11.0_f64.to_bits(), "HLLE rounds by 11 u M², at p = q = M");
        assert_eq!(textbook.to_bits(), 9.0_f64.to_bits(), "its textbook form by 9 u M²");
        // The Lipschitz constants ℓ: the exact flux's derivatives are u or 0, so 1; LLF's
        // ½ (u_L + s) − ½ (u_R − u_L) ∂s/∂u_L is at most ½ (1 + 1) + 1 = 2; HLLE's is p + ½ q
        // at a shock, at most 3/2.
        let lipschitz_llf = 0.5 * 2.0 + 1.0;
        let lipschitz_hlle = 1.0 + 0.5 * 1.0;
        assert!(lipschitz_hlle < lipschitz_llf, "HLLE's Lipschitz constant is below LLF's");
        [(0.5, 1.0), (llf, lipschitz_llf), (weighted, lipschitz_hlle)]
    }

    /// The larger of `left` and `right`, both finite.
    ///
    /// # Symmetric
    ///
    /// Swapping them gives the same result: the larger of two values does not depend on their
    /// order, and the counts compared are never negative and never −0, so none differ only in
    /// the sign of zero.
    fn larger(left: f64, right: f64) -> f64 {
        assert!(left.is_finite(), "a count is finite, not {left}");
        assert!(right.is_finite(), "a count is finite, not {right}");
        if left >= right { left } else { right }
    }

    /// The Burgers conservation constants bound the roundings they count, and no more.
    fn m1_constants_conservation() {
        let (single, stage) =
            (CONSERVATION_CONSTANT_BURGERS, CONSERVATION_CONSTANT_BURGERS_PLM_STAGE);
        assert_eq!(single.to_bits(), 8.0_f64.to_bits(), "Burgers' C_mass must be 8");
        assert_eq!(stage.to_bits(), 7.5_f64.to_bits(), "Burgers' PLM stage C_mass must be 7.5");
        // One donor-cell step at ν = 1, (5 + 2kν)/2, with k roundings in the increment.
        let step_bound = |roundings: f64| 2.5 + roundings * 1.0;
        assert!(step_bound(4.0) <= single, "it must allow the k = 4 counted");
        assert!(step_bound(5.0) <= single, "and one more");
        assert!(single < step_bound(6.0), "not two more");
        // One PLM stage at ν = ½, (9 + 2kν)/2, and (11 + 2kν)/2 with the S₂ accumulation.
        let stage_bound = |fixed: f64, roundings: f64| 0.5 * fixed + roundings * 0.5;
        assert!(stage_bound(9.0, 4.0) <= stage, "it must allow the k = 4 counted");
        assert!(stage_bound(9.0, 6.0) <= stage, "and two more in the increment");
        assert!(stage_bound(11.0, 4.0) <= stage, "or the two of the S₂ accumulation");
        assert!(stage < stage_bound(9.0, 7.0), "not three more");
    }

    /// The Burgers overshoot constants bound the roundings they count, with the flux that
    /// rounds most of `fluxes`, and no more.
    fn m1_constants_overshoot(fluxes: [(f64, f64); 3]) {
        let (single, stage) = (OVERSHOOT_CONSTANT_BURGERS, OVERSHOOT_CONSTANT_BURGERS_PLM_STAGE);
        assert_eq!(single.to_bits(), 9.0_f64.to_bits(), "Burgers' overshoot margin must be 9");
        assert_eq!(stage.to_bits(), 18.0_f64.to_bits(), "Burgers' PLM stage margin must be 18");
        let increment = 4.0;
        let mut flux_most = 0.0;
        for (roundings, _) in fluxes {
            if roundings > flux_most {
                flux_most = roundings;
            }
        }
        // One donor-cell step at advection's ν, above the Burgers runs': (1 + 2(k + j)ν)/2.
        let step_bound = |count: f64| 0.5 + count * COURANT_NUMBER;
        let counted = increment + flux_most;
        assert_eq!(counted.to_bits(), 15.0_f64.to_bits(), "k + j counts 15, with HLLE's j");
        assert!(step_bound(counted) <= single, "it must allow k + j = 15");
        assert!(step_bound(18.0) <= single, "and three more");
        assert!(single < step_bound(19.0), "not four more");
        // One PLM stage at ν = ½: (5 + wν)/2, w = 2k + 2(j + 2ℓ(r + 1)) with r = 4.
        let slope = 4.0;
        let weights = fluxes.map(|(roundings, lipschitz)| {
            2.0 * increment + 2.0 * (roundings + 2.0 * lipschitz * (slope + 1.0))
        });
        for (weight, expected) in weights.into_iter().zip([29.0_f64, 57.0, 60.0]) {
            assert_eq!(weight.to_bits(), expected.to_bits(), "w is 29, 57 and 60 by flux");
        }
        let stage_bound = |weight: f64, courant: f64| 2.5 + 0.5 * weight * courant;
        assert!(stage_bound(60.0, 0.5) <= stage, "it must allow w = 60");
        assert!(stage_bound(62.0, 0.5) <= stage, "and one more per flux");
        assert!(stage < stage_bound(64.0, 0.5), "not two more");
        assert!(stage_bound(60.0, COURANT_NUMBER) < stage, "at advection's ν");
        assert!(stage_bound(60.0, BURGERS_COURANT_NUMBER) < stage, "and at the Burgers runs'");
        assert!(OVERSHOOT_CONSTANT <= single, "Burgers rounds at least as often as advection");
    }

    /// The step rule's factor covers the roundings it counts, with two to spare, and is far
    /// below the flawed schemes' errors.
    fn m1_constants_step_rule() {
        assert_eq!(STEP_RULE_ROUNDING.to_bits(), (4.0 * f64::EPSILON).to_bits(), "it is 4ε");
        let unit = f64::EPSILON / 2.0;
        // On τ: the check's division, the scheme's four, the check's difference; on t, the clock.
        let on_step = (1.0 + 4.0 + 1.0) * unit;
        assert!(on_step + 2.0 * unit <= STEP_RULE_ROUNDING, "6u τ, with two roundings to spare");
        assert!(unit <= STEP_RULE_ROUNDING, "u t for the clock");
        // The shortest step of the self-tests, N = 128 and max |ū| = 2, to t = ¼: a step 1/9
        // shorter is more than 10¹¹ times the tolerance.
        let (step, end_time) = (BURGERS_COURANT_NUMBER / (128.0 * 2.0), 0.25);
        let tolerance = STEP_RULE_ROUNDING * (step + end_time);
        assert!(step / 9.0 > 1.0e11 * tolerance, "a step 1/9 short is far off: {tolerance:e}");
    }

    /// The entropy margins' spare step covers the comparison's roundings and the terms of
    /// order ε², in one step and up to the step limit, for every Burgers method's overshoot
    /// constant.
    fn m1_constants_entropy() {
        let steps = f64::from(STEP_LIMIT);
        let three_stages = OVERSHOOT_CONSTANT_BURGERS_PLM_STAGE * 3.0;
        for constant in [OVERSHOOT_CONSTANT_BURGERS, three_stages] {
            // In units of ε N M²: the spare step 2K, less the comparison's 3.5.
            let spare = 2.0 * constant - 3.5;
            assert!(spare > 0.0, "the spare step covers the comparison for K = {constant}");
            // One step's terms of order ε²: ρ², K² ε; the growth of max |ū| in the second
            // sum's roundings, 3K ε; and the margin's roundings and its addition's, 6K ε.
            let one_step = (constant * constant + 9.0 * constant) * f64::EPSILON;
            assert!(one_step < spare, "one step's terms of order ε², {one_step} for {constant}");
            // The run's: M's growth in the margins, 2n² K² ε; ρ², n K² ε; M's growth in the last
            // sum's roundings, 3n K ε; and the margin's roundings and its addition's,
            // 4K (n + 1) ε.
            let growth = (2.0 * steps * steps + steps) * constant * constant;
            let roundings = (3.0 * steps + 4.0 * (steps + 1.0)) * constant;
            let second_order = (growth + roundings) * f64::EPSILON;
            assert!(
                second_order < spare,
                "and the run's terms of order ε², {second_order} for {constant}"
            );
        }
    }

    // Goal: each margin that M2 adds for the Euler equations has the value its doc comment
    // derives from the flux bounds and the roundings it counts, and allows at most one rounding
    // more in the increment, so an edited value or count fails. Method: recompute the bound φ
    // of each flux over γ, each margin at ν = ½ and the counts of the two computations of the
    // speed, compare bitwise and with the neighbouring counts that must pass and fail, and compute
    // the fan bounds of the M2 plan at the initial jumps of its Riemann problems, which must keep
    // the assumed β.
    #[test]
    fn m2_margins_match_their_derivations() {
        m2_constants_conservation();
        m2_constants_speed();
        m2_constants_fan_bounds();
    }

    /// The bound φ of the largest flux in units of S `M_k`, where every fan bound is at most
    /// `beta` S, over γ in (1, 5/3]: the largest of LLF's and HLLE's 2 + β and of HLLC's in ρ, the
    /// normal momentum and E.
    fn m2_flux_bound(beta: f64) -> f64 {
        let mut most = 0.0;
        for step in 0_u32..=64 {
            // 1/γ falls from 1, which γ > 1 does not reach, to 3/5.
            let inverse = 1.0 - 0.4 * f64::from(step) / 64.0;
            let mass = 1.0 + beta;
            let momentum = inverse + mass * (1.0 + 0.5 * beta);
            let energy = mass + inverse + 0.5 * beta * (inverse + mass);
            assert!(energy > momentum, "HLLC's energy flux has the largest bound");
            assert!(energy > 2.0 + beta, "above LLF's and HLLE's");
            most = larger(most, energy);
        }
        most
    }

    /// The Euler conservation constants bound the roundings they count, with the flux bounds at
    /// β = 2 for a step and at β = 3 for a stage, and no more.
    fn m2_constants_conservation() {
        let (flux_step, flux_stage) = (m2_flux_bound(2.0), m2_flux_bound(3.0));
        let (single, stage) = (CONSERVATION_CONSTANT_EULER, CONSERVATION_CONSTANT_EULER_PLM_STAGE);
        assert_eq!(single.to_bits(), 25.0_f64.to_bits(), "Euler's C_mass must be 25");
        assert_eq!(stage.to_bits(), 50.0_f64.to_bits(), "Euler's PLM stage C_mass must be 50");
        assert_eq!(flux_step.to_bits(), 8.0_f64.to_bits(), "φ is 8 at β = 2");
        assert_eq!(flux_stage.to_bits(), 12.5_f64.to_bits(), "φ is 12.5 at β = 3");
        // What an outflow run adds, at ν = ½ and N = 32: the two faces' fluxes, the clock and
        // the check's own products; for PLM also the drift of the far states.
        let courant = 0.5;
        assert!(COURANT_NUMBER <= courant, "the runs step below ν = ½");
        let outflow = 2.0 * courant * 64.0 / 32.0 + 2.0 * courant + 6.0 / 32.0;
        assert!(outflow <= 4.0, "a donor-cell step adds at most 4, not {outflow}");
        let outflow_stage = outflow + 28.0 * courant * 0.25;
        assert!(outflow_stage <= 7.0, "a PLM stage adds at most 7, not {outflow_stage}");
        // One donor-cell step, (9 + 2kφν)/2 with 9 = 1 + 4 + 4, with k roundings in the increment.
        let step_bound = |roundings: f64| 4.5 + roundings * flux_step * courant;
        assert!(step_bound(4.0) <= single, "it must allow the k = 4 counted");
        assert!(step_bound(5.0) <= single, "and one more");
        assert!(single < step_bound(6.0), "not two more");
        // One PLM stage. Assumed, not tested: the averages inside a step are at most 5/4 of those
        // between steps, and their fluxes at most 3/2 of what the step's speed allows.
        let (growth, growth_flux) = (1.25, 1.5);
        let stage_bound = |roundings: f64| {
            0.5 * (5.0 * growth + 4.0 + 7.0 + 2.0 * roundings * flux_stage * courant * growth_flux)
        };
        assert!(stage_bound(4.0) <= stage, "it must allow the k = 4 counted");
        assert!(stage < stage_bound(5.0), "not one more");
    }

    /// The speed's factor covers the roundings of the check's speed and of a scheme's, and is far
    /// below a missing sound speed or a step twice too long.
    fn m2_constants_speed() {
        assert_eq!(EULER_SPEED_ROUNDING.to_bits(), (6.0 * f64::EPSILON).to_bits(), "it is 6ε");
        // The error of c in units of u c E/e, with E/e = 1 + K/e: half the 4 + r K/e of c², with
        // r the roundings of K, and the root's own. It is largest at K = 0 or as K/e grows. The
        // sum |u| + c adds one.
        let sound = |kinetic: f64, root: f64| larger(0.5 * 4.0 + root, 0.5 * kinetic) + 1.0;
        let (reference, scheme) = (sound(4.0, 1.5), sound(8.0, 1.0));
        assert_eq!(reference.to_bits(), 4.5_f64.to_bits(), "the check's speed");
        assert_eq!(scheme.to_bits(), 5.0_f64.to_bits(), "a scheme's speed");
        let unit = f64::EPSILON / 2.0;
        let counted = (reference + scheme) * unit;
        assert!(2.0 + 3.0 <= reference + scheme, "the roundings of |u| count less");
        assert!(counted + 2.0 * unit <= EULER_SPEED_ROUNDING, "9.5u, with two roundings to spare");
        // A bound without c, or a step twice too long, is off by a share of order 1 of S.
        let share = (10.0 * EULER_SPEED_ROUNDING).recip();
        assert!(share > 1.0e13, "at W = 10 S the slack is far below it: 1/{share:e}");
    }

    /// The fan bounds of the M2 plan at the initial jumps of its Riemann problems (ρ, u, p), γ =
    /// 7/5, are at most 2 S, the β that the donor-cell margin assumes, and largest on Sod's, 1.49.
    fn m2_constants_fan_bounds() {
        let sod = m2_fan_ratio([1.0, 0.0, 1.0], [0.125, 0.0, 0.1]);
        assert!((sod - 1.49).abs() < 0.005, "Sod's fan bound is 1.49 S, not {sod}");
        let others = [
            ([1.0, -2.0, 0.4], [1.0, 2.0, 0.4]),
            ([1.0, 0.0, 1000.0], [1.0, 0.0, 0.01]),
            ([1.0, 0.0, 0.01], [1.0, 0.0, 100.0]),
            ([5.99924, 19.5975, 460.894], [5.99242, -6.19633, 46.0950]),
            ([1.0, 0.75, 1.0], [0.125, 0.0, 0.1]),
        ];
        for (left, right) in others {
            let ratio = m2_fan_ratio(left, right);
            assert!(ratio >= 1.0, "the bounds hold each state's own signals: {ratio}");
            assert!(ratio < sod, "Sod's is the largest, above {ratio}");
        }
        assert!(sod <= 2.0, "β = 2 holds them all");
    }

    /// The larger magnitude of the plan's fan bounds of the Riemann problem with the states
    /// `left` and `right`, (ρ, u, p) at γ = 7/5, over the larger |u| + c of the two states.
    fn m2_fan_ratio(left: [f64; 3], right: [f64; 3]) -> f64 {
        let gamma = 1.4;
        let ([_, u_left, p_left], [_, u_right, p_right]) = (left, right);
        let [c_left, c_right] = [left, right].map(|[rho, _, p]| square_root(gamma * p / rho));
        // The guess p̂ is a 7th power, since (γ − 1)/(2γ) = 1/7.
        let gap = c_left + c_right - 0.5 * (gamma - 1.0) * (u_right - u_left);
        assert!(gap > 0.0, "none of the problems opens a vacuum");
        let guess = gap / (c_left / seventh_root(p_left) + c_right / seventh_root(p_right));
        let star = seventh_power(guess);
        let head = |pressure: f64| {
            let excess = larger(star - pressure, 0.0) / pressure;
            square_root(1.0 + (gamma + 1.0) / (2.0 * gamma) * excess)
        };
        let low = larger((u_left - c_left * head(p_left)).abs(), (u_right - c_right).abs());
        let high = larger((u_right + c_right * head(p_right)).abs(), (u_left + c_left).abs());
        let speed = larger(u_left.abs() + c_left, u_right.abs() + c_right);
        assert!(speed > 0.0, "a gas has a sound speed");
        larger(low, high) / speed
    }

    // Goal: each margin that M3 adds for the shallow water equations has the value its doc comment
    // derives from the flux bounds and the roundings it counts, so an edited value or count fails.
    // Method: recompute the bound φ, each margin at ν = ½ and the counts of the two computations of
    // the speed and of the bed's registers, and compare bitwise and with the neighbouring counts
    // that must pass and fail; for the lake, build up the introduced errors through the linearised
    // donor-cell step over the two beds of the check, each as high as the check has it.
    #[test]
    fn m3_margins_match_their_derivations() {
        m3_constants_conservation();
        m3_constants_speed_and_bed();
        m3_constants_lake();
    }

    /// The shallow water conservation constants bound the roundings they count, with the flux
    /// bounds at β = 2 for a step and at β = 3 for a stage, and no more.
    fn m3_constants_conservation() {
        let single = CONSERVATION_CONSTANT_SHALLOW_WATER;
        let stage = CONSERVATION_CONSTANT_SHALLOW_WATER_PLM_STAGE;
        assert_eq!(single.to_bits(), 12.0_f64.to_bits(), "shallow water's C_mass must be 12");
        assert_eq!(stage.to_bits(), 28.0_f64.to_bits(), "its PLM stage C_mass must be 28");
        let (flux_step, flux_stage) = (1.0 + 2.0, 1.5 + 3.0);
        let courant = 0.5;
        assert!(COURANT_NUMBER <= courant, "the runs step below ν = ½");
        // What an outflow run adds at N = 32: the two faces' fluxes, the clock and the check's own
        // products; for PLM also the drift of the far states.
        let outflow = 2.0 * courant * 32.0 / 32.0 + 2.0 * courant + 6.0 / 32.0;
        assert!(outflow <= 3.0, "a donor-cell step adds at most 3, not {outflow}");
        let outflow_stage = outflow + 12.0 * courant * 0.25;
        assert!(outflow_stage <= 4.0, "a PLM stage adds at most 4, not {outflow_stage}");
        // One donor-cell step, with k roundings in the increment.
        let step_bound = |roundings: f64| 0.5 * (5.0 + 3.0 + 2.0 * roundings * flux_step * courant);
        assert!(step_bound(4.0) <= single, "it must allow the k = 4 counted");
        assert!(step_bound(5.0) <= single, "and one more");
        assert!(single < step_bound(6.0), "not two more");
        // One PLM stage, whose source rounds. Assumed, not tested: the averages inside a step are
        // at most 5/4 of those between steps, and their fluxes at most 3/2 of what the step's
        // speed allows.
        let (growth, growth_flux) = (1.25, 1.5);
        let pressures = 2.0 * 3.0 * 0.5 + 0.5;
        let centred = 3.0 * 0.5 + 2.0 + 0.5;
        let source = (pressures + centred) * courant * growth_flux;
        let rounding = 2.0 * flux_stage * courant * growth_flux;
        assert!(rounding > growth, "the source costs most when it joins the flux difference");
        let stage_bound = |roundings: f64| {
            0.5 * (5.0 * growth + 4.0 + 4.0 + source + rounding + roundings * rounding)
        };
        assert!(stage_bound(4.0) <= stage, "it must allow the k = 4 counted");
        assert!(stage < stage_bound(5.0), "not one more");
    }

    /// The speed's factor covers the roundings of the check's speed and of a scheme's, and the
    /// bed's those of the registers; both are far below what a flaw does.
    fn m3_constants_speed_and_bed() {
        let speed = SHALLOW_WATER_SPEED_ROUNDING;
        assert_eq!(speed.to_bits(), (4.0 * f64::EPSILON).to_bits(), "it is 4ε");
        let unit = f64::EPSILON / 2.0;
        // The error of |u| and of c, in units of u: half the rounding of gh, the root's own and
        // that of the sum.
        let celerity = |root: f64| 0.5 + root + 1.0;
        let (velocities, celerities) = (2.0 + 3.0, celerity(1.5) + celerity(1.0));
        let counted = larger(velocities, celerities);
        assert_eq!(counted.to_bits(), 5.5_f64.to_bits(), "the two speeds");
        assert!((counted + 2.0) * unit <= speed, "with two roundings to spare");
        assert!((10.0 * speed).recip() > 1.0e14, "a share of 1/10 of S is far above it");
        let bed = SHALLOW_WATER_BED_ROUNDING;
        assert_eq!(bed.to_bits(), (2.0 * f64::EPSILON).to_bits(), "it is 2ε");
        for (roundings, stages) in [(1.0, 2.0), (3.0 + 1.75 * 2.0 / 3.0, 3.0)] {
            assert!(roundings * unit <= bed * stages, "the registers of {stages} stages");
        }
        assert!(4.0 * unit <= bed, "and any combination of two registers, once per stage");
    }

    /// The lake's constant covers the errors that a step introduces, built up over the steps.
    fn m3_constants_lake() {
        let lake = SHALLOW_WATER_LAKE_ROUNDING;
        assert_eq!(lake.to_bits(), (6.0 * f64::EPSILON).to_bits(), "it is 6ε, 12 units of 2⁻⁵³");
        let courant = COURANT_NUMBER;
        // Per step (e, q): the donor cell's, and one PLM stage's with the registers'.
        let donor = [1.0 + courant, courant * (2.0 * 4.5 + 1.0)];
        let gap = 2.0 * 1.3 + 1.0;
        let stage_e = 1.0 + courant * gap;
        let stage_q = courant * (2.0 * (0.5 * gap + 1.5 + 2.5) + 1.0 + 2.0 * (1.3 + 1.0));
        let registers = 3.0 + 1.75 * 2.0 / 3.0;
        // (errors, stages, the assumed excess of PLM's build-up over donor cell's, the doc
        // comment's figures: computed here, and recorded for N = 128).
        let methods = [
            (donor, 1.0, 1.0, [7.4, 7.6]),
            ([stage_e + 1.0, stage_q], 2.0, 1.5, [13.9, 14.2]),
            ([stage_e + registers, stage_q], 3.0, 1.5, [17.1, 17.6]),
        ];
        let runs: Vec<Vec<Vec<[f64; 2]>>> = [LakeBed::Bump, LakeBed::Step]
            .into_iter()
            .flat_map(|bed| [32, 64].map(|cells| m3_reaches(bed, cells)))
            .collect();
        for (errors, stages, excess, [figure, finest]) in methods {
            let most = m3_build_up(&runs, errors);
            assert!(most <= figure, "{errors:?} build up by {most} per step, above {figure}");
            assert!(most > figure - 0.1, "{errors:?} build up by {most} per step, not {figure}");
            // With the initial depth's rounding, which grows to 1.4, and the check's sum, at n = 1.
            assert!(excess * finest + 2.4 <= 12.0 * stages, "{stages} stages of 12 units hold it");
        }
        let after = runs.iter().flatten().flatten().map(|[from_e, _]| *from_e);
        let initial = after.fold(0.0, larger);
        assert!(initial <= 1.3, "an error of h + b stays below 1.3 times itself: {initial}");
        let bound = lake * 200.0;
        assert!(0.016 / bound > 1.0e10, "a centred source's 0.016 is far above {bound:e}");
    }

    /// The largest build-up per step of the errors `introduced` in each step, (e, q) of
    /// [`SHALLOW_WATER_LAKE_ROUNDING`], over the runs whose reaches `m3_reaches` gives: the largest
    /// (1/n) Σ over k < n of the largest error after k steps.
    fn m3_build_up(runs: &[Vec<Vec<[f64; 2]>>], introduced: [f64; 2]) -> f64 {
        let [height, momentum] = introduced;
        let mut most = 0.0;
        for reaches in runs {
            let (mut total, mut steps) = (0.0, 0.0);
            for after in reaches {
                let errors =
                    after.iter().map(|[from_e, from_q]| from_e * height + from_q * momentum);
                total += errors.fold(0.0, larger);
                steps += 1.0;
                most = larger(most, total / steps);
            }
        }
        assert!(most >= height, "the errors introduced last are not carried on");
        assert!(most >= momentum, "neither are those of hu");
        most
    }

    /// The sums of the magnitudes in the even columns of `row`, those of e, and in the odd ones,
    /// those of q.
    fn m3_row_sums(row: &[f64]) -> [f64; 2] {
        assert!(row.len().is_multiple_of(2), "each cell has e and q");
        let sums = [0, 1]
            .map(|first| sum_compensated(row.iter().skip(first).step_by(2).map(|part| part.abs())));
        assert!(sums.iter().all(|sum| *sum >= 0.0), "magnitudes are not negative");
        sums
    }

    /// How far errors reach in the first 2N steps over `bed` on N = `cells` cells, under the lower
    /// of its levels in `LAKES`, by the donor-cell step A linearised about the lake: for each k <
    /// 2N and each row of Aᵏ, the sums of its entries' magnitudes in the columns of e and in
    /// those of q.
    fn m3_reaches(bed: LakeBed, cells: u32) -> Vec<Vec<[f64; 2]>> {
        let levels = LAKES.iter().filter(|lake| lake.bed == bed).map(|lake| lake.level);
        let level = levels.fold(1.0, smaller);
        let heights: Vec<f64> = bed.averages(cells).iter().map(|height| height / level).collect();
        let step = m3_linear_step(&heights);
        let size = 2 * step.len();
        assert_eq!(step.len(), heights.len(), "every cell has its step");
        let mut power: Vec<Vec<f64>> = (0..size)
            .map(|row| (0..size).map(|column| if row == column { 1.0 } else { 0.0 }).collect())
            .collect();
        let mut reaches = Vec::new();
        for _ in 0..2 * cells {
            reaches.push(power.iter().map(|row| m3_row_sums(row)).collect());
            power = m3_applied(&step, &power);
        }
        assert!(!reaches.is_empty(), "a run takes steps");
        reaches
    }

    /// The matrix of the step times `power`, whose rows are e and q of each cell in turn.
    fn m3_applied(step: &[LinearCell], power: &[Vec<f64>]) -> Vec<Vec<f64>> {
        let cells = step.len();
        assert_eq!(power.len(), 2 * cells, "each cell has e and q");
        let row = |cell: usize, parts: &[[f64; 2]; 3]| -> Vec<f64> {
            let near = [(cell + cells - 1).rem_euclid(cells), cell, (cell + 1).rem_euclid(cells)];
            let terms: Vec<(f64, &[f64])> = near
                .iter()
                .zip(parts)
                .flat_map(|(at_cell, [height, momentum])| {
                    [(*height, &*power[2 * at_cell]), (*momentum, &*power[2 * at_cell + 1])]
                })
                .collect();
            (0..2 * cells)
                .map(|column| sum_compensated(terms.iter().map(|(part, from)| part * from[column])))
                .collect()
        };
        step.iter()
            .enumerate()
            .flat_map(|(cell, equations)| equations.each_ref().map(|parts| row(cell, parts)))
            .collect()
    }

    /// The linearised step of one cell: for its e and then its q, the factors of e and q of the
    /// cell below, of the cell itself and of the cell above.
    type LinearCell = [[[f64; 2]; 3]; 2];

    /// The donor-cell step with Rusanov's flux, linearised about the lake at rest over `bed`, in
    /// units with g = η₀ = 1.
    fn m3_linear_step(bed: &[f64]) -> Vec<LinearCell> {
        let depth: Vec<f64> = bed.iter().map(|height| 1.0 - height).collect();
        let ratio = COURANT_NUMBER / square_root(depth.iter().copied().fold(0.0, larger));
        assert!(ratio >= COURANT_NUMBER, "no depth is above the level");
        let half = 0.5 * ratio;
        let cells = bed.len();
        let linear = |cell: usize| -> LinearCell {
            let near = [(cell + cells - 1).rem_euclid(cells), (cell + 1).rem_euclid(cells)];
            // The depth h* of each face, one for both its sides at rest, and √h*.
            let [low, high] = near.map(|other| 1.0 - larger(bed[cell], bed[other]));
            let (c_low, c_high) = (square_root(low), square_root(high));
            let [below, above] = near.map(|other| depth[other]);
            let own = depth[cell];
            let damping = (c_low * low + c_high * high) / own;
            [
                [
                    [half * c_low, half * low / below],
                    [1.0 - half * (c_low + c_high), -half * (high - low) / own],
                    [half * c_high, -half * high / above],
                ],
                [
                    [half * low, half * c_low * low / below],
                    [half * (high - low), 1.0 - half * damping],
                    [-half * high, half * c_high * high / above],
                ],
            ]
        };
        let step: Vec<LinearCell> = (0..cells).map(linear).collect();
        assert_eq!(step.len(), cells, "each cell has its two equations");
        step
    }

    // Goal: each margin that M4 adds for several active axes has the value its doc comment derives,
    // and the margins of 1D that such runs use cover them, so an edited value or count fails.
    // Method: recount the roundings of a donor-cell step and of a PLM stage with two and three axes
    // and compare with the constants and with one rounding more; for the lake over a hill, build up
    // the introduced errors through the linearised donor-cell step on 16 × 16 cells over both beds.
    #[test]
    fn m4_margins_match_their_derivations() {
        assert_eq!(MULTI_AXIS_COURANT_SHARE.to_bits(), 0.9_f64.to_bits(), "it is 9/10");
        m4_constants_conservation();
        m4_constants_lake();
    }

    /// One count of the roundings of a step or a stage with several active axes.
    struct Count {
        /// The active axes d.
        axes: u32,
        /// The Courant number ν.
        courant: f64,
        /// The bound φ of a flux.
        flux: f64,
        /// The assumed growth of the averages inside a step, and of their fluxes.
        growth: [f64; 2],
        /// What else rounds: the registers, and the sources.
        beside: f64,
    }

    impl Count {
        /// The roundings with `roundings` in each increment, in units of ε `M_k` per cell.
        fn total(&self, roundings: f64) -> f64 {
            let Self { axes, courant, flux, growth: [growth, growth_flux], beside } = *self;
            let increment = 2.0 * flux * courant * growth_flux;
            let partial = (1..axes).map(|applied| growth + f64::from(applied) * increment);
            let sums = sum_compensated(partial) + growth;
            let increments = roundings * f64::from(axes) * increment;
            assert!(sums >= growth, "the new average rounds");
            0.5 * (sums + 4.0 * growth + increments + beside)
        }
    }

    /// The conservation constants of several axes bound the roundings they count, and no more, and
    /// those of a PLM stage in 1D bound a stage's.
    fn m4_constants_conservation() {
        let euler = MULTI_AXIS_CONSERVATION_CONSTANT_EULER;
        let water = MULTI_AXIS_CONSERVATION_CONSTANT_SHALLOW_WATER;
        assert_eq!(euler.to_bits(), 40.0_f64.to_bits(), "Euler's C_mass must be 40");
        assert_eq!(water.to_bits(), 16.0_f64.to_bits(), "shallow water's C_mass must be 16");
        let share = MULTI_AXIS_COURANT_SHARE;
        let step = |axes: u32, flux: f64| {
            let courant = share / f64::from(axes);
            Count { axes, courant, flux, growth: [1.0, 1.0], beside: 0.0 }
        };
        for (axes, flux, constant, figure) in
            [(3, m2_flux_bound(2.0), euler, 39.5), (2, 1.0 + 2.0, water, 15.15)]
        {
            let count = step(axes, flux);
            assert!((count.total(4.0) - figure).abs() < 0.01, "{}", count.total(4.0));
            assert!(count.total(4.0) <= constant, "it must allow the k = 4 counted");
            assert!(constant < count.total(5.0), "not one more");
        }
        assert!(step(2, m2_flux_bound(2.0)).total(4.0) <= euler, "two axes round less than three");
        // A PLM stage, whose registers round by 4. Each momentum of shallow water has the source of
        // one axis, whose own roundings are 7.5 and which is added once.
        let stage = |axes: u32, flux: f64, limit: f64| {
            let courant = limit / f64::from(axes);
            Count { axes, courant, flux, growth: [1.25, 1.5], beside: 4.0 }
        };
        let gas = stage(3, m2_flux_bound(3.0), 0.5 * share).total(4.0);
        assert!((gas - 48.6).abs() < 0.05, "{gas}");
        assert!(gas <= CONSERVATION_CONSTANT_EULER_PLM_STAGE, "1D's constant covers a stage");
        let whole = stage(3, m2_flux_bound(3.0), 0.5).total(4.0);
        assert!(whole > CONSERVATION_CONSTANT_EULER_PLM_STAGE, "but not at the whole limit");
        let mut waves = stage(2, 1.5 + 3.0, 0.5 * share);
        waves.beside += (7.5 + 2.0 * waves.flux) * waves.courant * 1.5;
        let water_stage = waves.total(4.0);
        assert!((water_stage - 22.2).abs() < 0.05, "{water_stage}");
        assert!(
            water_stage <= CONSERVATION_CONSTANT_SHALLOW_WATER_PLM_STAGE,
            "nor does water need one"
        );
    }

    /// Two times the lake's constant covers the errors that a step with two active axes introduces,
    /// built up over the steps.
    fn m4_constants_lake() {
        let limits = [(1.0, 1.0, 1.0), (0.5, 3.6, 1.72)];
        let [donor, plm] = limits.map(|(limit, gap, momentum)| {
            let courant = 0.5 * MULTI_AXIS_COURANT_SHARE * limit;
            (courant, [2.0 * (1.0 + gap * courant), 10.0 * momentum * courant])
        });
        let with = |registers: f64| [plm.1[0] + registers, plm.1[1]];
        // (ν, errors, stages, the assumed excess of PLM's build-up, the doc comment's figures:
        // computed here on 16 × 16 cells, and recorded for the check's grids).
        let methods = [
            (donor.0, donor.1, 1.0, 1.0, [12.6, 17.7]),
            (plm.0, with(1.0), 2.0, 1.5, [12.9, 18.5]),
            (plm.0, with(3.0 + 1.75 * 2.0 / 3.0), 3.0, 1.5, [16.8, 24.4]),
        ];
        let reaches = [donor.0, plm.0].map(|courant| {
            (courant, [LakeBed::Bump, LakeBed::Step].map(|bed| m4_reaches(bed, courant)))
        });
        for (courant, errors, stages, excess, [figure, finest]) in methods {
            let (_, runs) = reaches
                .iter()
                .find(|(own, _)| own.to_bits() == courant.to_bits())
                .expect("each ν has its runs");
            let most = m3_build_up(runs, errors);
            assert!(most <= figure, "{errors:?} build up by {most} per step, above {figure}");
            assert!(most > figure - 0.1, "{errors:?} build up by {most} per step, not {figure}");
            // With the initial depth's rounding, which grows to 2.8, and the check's sum, at n = 1.
            let units = SHALLOW_WATER_LAKE_ROUNDING / (0.5 * f64::EPSILON);
            let bound = 2.0 * units * stages;
            assert!(excess * finest + 3.8 <= bound, "{stages} stages of {units} units hold it");
        }
        let after = reaches.iter().flat_map(|(_, runs)| runs.iter().flatten().flatten());
        let initial = after.map(|[from_e, _]| *from_e).fold(0.0, larger);
        assert!(initial <= 2.8, "an error of h + b stays below 2.8 times itself: {initial}");
    }

    /// The cells along each axis of the hills of `m4_reaches`.
    const HILL_CELLS: u32 = 16;

    /// The entries of one equation of a linear step, each with the place of its unknown: 3 × the
    /// cell for e, then the momenta along x and y.
    type Equation = Vec<(CellIndex, f64)>;

    /// How far errors reach over the hill of `bed`, as [`m3_reaches`] says, on 16 × 16 cells and
    /// for 32 steps at the Courant number 9/20 or 64 at 9/40, `courant`, about 1.3 times what a run
    /// to the check's end time takes: the sums of the magnitudes in the columns of e and in those
    /// of both momenta. A hill is its own mirror image about its top along each axis, so the rows
    /// of a quarter of the cells are enough.
    fn m4_reaches(bed: LakeBed, courant: f64) -> Vec<Vec<[f64; 2]>> {
        let levels = LAKES.iter().filter(|lake| lake.bed == bed).map(|lake| lake.level);
        let level = levels.fold(1.0, smaller);
        let (along, across) = (bed.averages(HILL_CELLS), bed.shares(HILL_CELLS));
        let hill: Vec<f64> = across
            .iter()
            .flat_map(|share| along.iter().map(move |height| share * height / level))
            .collect();
        let step = m4_linear_step(&hill, courant);
        let first = if bed == LakeBed::Bump { 0 } else { 6 };
        let quarter =
            (first..first + 8).flat_map(|upper| (first..first + 8).map(move |low| (low, upper)));
        let mut rows: Vec<Vec<f64>> = quarter
            .flat_map(|(low, upper)| (0..3).map(move |part| 3 * (HILL_CELLS * upper + low) + part))
            .map(|own| {
                (0..3 * HILL_CELLS * HILL_CELLS)
                    .map(|column| if column == own { 1.0 } else { 0.0 })
                    .collect()
            })
            .collect();
        assert_eq!(rows.len(), 192, "three rows for each of 64 cells");
        let steps = if courant < 0.3 { 64 } else { 32 };
        let mut reaches = Vec::new();
        for _ in 0..steps {
            reaches.push(rows.iter().map(|row| m4_row_sums(row)).collect());
            rows = rows.iter().map(|row| m4_applied(row, &step)).collect();
        }
        assert_eq!(reaches.len(), steps, "a run takes its steps");
        reaches
    }

    /// The sums of the magnitudes in `row` of e, and of both momenta.
    fn m4_row_sums(row: &[f64]) -> [f64; 2] {
        assert!(row.len().is_multiple_of(3), "each cell has e and two momenta");
        let mut sums = [0.0; 2];
        for [height, along_x, along_y] in row.as_chunks().0 {
            sums[0] += height.abs();
            sums[1] += along_x.abs() + along_y.abs();
        }
        assert!(sums.iter().all(|sum| *sum >= 0.0), "magnitudes are not negative");
        sums
    }

    /// The row vector `row` times the matrix `step`, whose rows list their columns with the
    /// entries.
    fn m4_applied(row: &[f64], step: &[Equation]) -> Vec<f64> {
        assert_eq!(row.len(), step.len(), "the step is square");
        let mut applied = vec![0.0; row.len()];
        for (value, entries) in row.iter().zip(step) {
            for (column, entry) in entries {
                applied[column.to_usize()] += value * entry;
            }
        }
        assert!(applied.iter().all(|value| value.is_finite()), "the build-up is finite");
        applied
    }

    /// The donor-cell step with Rusanov's flux and two active axes, linearised about the lake at
    /// rest over `hill`, in the units of [`m3_linear_step`]: per equation, e and the momenta
    /// along x and y of each cell in turn, its columns with their entries.
    fn m4_linear_step(hill: &[f64], courant: f64) -> Vec<Equation> {
        let cells = HILL_CELLS * HILL_CELLS;
        assert_eq!(hill.len(), CellCount::new(cells).to_usize(), "a hill has 16 × 16 cells");
        let deepest = hill.iter().map(|height| 1.0 - height).fold(0.0, larger);
        let half = 0.5 * courant / square_root(deepest);
        let mut step: Vec<Equation> =
            (0..3 * cells).map(|equation| vec![(CellIndex::new(equation), 1.0)]).collect();
        let height = |cell: u32| hill[CellIndex::new(cell).to_usize()];
        let next = |cell: u32| (cell + 1).rem_euclid(HILL_CELLS);
        // Each face, as its low and its high cell and the place of the momentum normal to it.
        let faces = (0..HILL_CELLS).flat_map(|upper| {
            (0..HILL_CELLS).flat_map(move |low| {
                let own = HILL_CELLS * upper + low;
                let along_x = HILL_CELLS * upper + next(low);
                [(own, along_x, 1), (own, HILL_CELLS * next(upper) + low, 2)]
            })
        });
        for (low, high, normal) in faces {
            // The depth h* of the face, one for both its sides at rest, and √h*.
            let face = 1.0 - larger(height(low), height(high));
            let celerity = square_root(face);
            // The flux leaves the low cell and enters the high one.
            for (own, near, out) in [(low, high, 1.0), (high, low, -1.0)] {
                let [here, there] =
                    [own, near].map(|cell| [0, 1, 2].map(|part| CellIndex::new(3 * cell + part)));
                let [gone, come] = [own, near].map(|cell| half * face / (1.0 - height(cell)));
                let equations = here.map(CellIndex::to_usize);
                step[equations[0]].extend([
                    (here[0], -half * celerity),
                    (there[0], half * celerity),
                    (here[normal], -out * gone),
                    (there[normal], -out * come),
                ]);
                step[equations[normal]]
                    .extend([(here[0], out * half * face), (there[0], -out * half * face)]);
                let (kept, brought) = (-celerity * gone, celerity * come);
                step[equations[1]].extend([(here[1], kept), (there[1], brought)]);
                step[equations[2]].extend([(here[2], kept), (there[2], brought)]);
            }
        }
        step
    }

    // Goal: the constants of the checks against the exact Riemann solutions have the values that
    // their doc comments derive, so an edited value fails. Method: recompute the conditioning κ of
    // each problem's star pressure, the error of its u* and the largest t S, add up the roundings
    // that they enter and compare with the bound; and re-measure the donor-cell controls and the
    // negative ones, whose extremes each separating value must part by the factors claimed.
    #[test]
    fn m2_riemann_constants_match_their_derivations() {
        m2_riemann_rounding();
        m2_riemann_moved_correctly();
        m2_riemann_shock_position();
        m2_riemann_outflow();
    }

    /// The conditioning of the star state of `riemann`, in units of u: κ, the relative error of p*,
    /// and the error of u* over S, with S itself, the largest |u| + c of its states.
    fn m2_star_errors(riemann: Riemann) -> [f64; 3] {
        let Riemann { left, right, .. } = riemann;
        let [star_left, star_right] = Solution::new(riemann).stars();
        let pressure = star_left.pressure;
        let step = (right.velocity[0] - left.velocity[0]).abs();
        let (mut residual, mut slope) = (2.0 * step, 0.0);
        for state in [left, right.mirrored()] {
            let jump = Side::new(state).jump(pressure);
            let size = jump.change.abs();
            let wave = if pressure > state.pressure { 6.0 * size } else { 30.0 * state.sound() };
            residual += wave + 2.0 * size;
            slope += jump.slope;
        }
        let speed = [left, star_left, star_right, right]
            .iter()
            .fold(0.0, |most, state| larger(most, state.velocity[0].abs() + state.sound()));
        assert!(speed > 0.0, "a gas has a sound speed");
        [residual / (pressure * slope) + 1.0, 1.2 * residual / speed, speed]
    }

    /// The terms of `EULER_EXACT_AVERAGE_ROUNDING` add up as its doc comment derives.
    fn m2_riemann_rounding() {
        let mut reach = 0.0;
        for problem in RiemannProblem::ALL {
            let [pressure, normal, speed] = m2_star_errors(problem.riemann());
            let fans = problem == RiemannProblem::ToroTwo;
            let most = if fans { 125.0 } else { 45.0 };
            assert!(pressure <= most, "{problem:?}: κ = {pressure} is at most {most}");
            assert!(normal <= 32.0, "{problem:?}: u* errs by {normal} S");
            reach = larger(reach, speed * problem.end_time());
        }
        let [_, _, speed] = m2_star_errors(RiemannProblem::ToroOne.riemann());
        reach = larger(reach, speed * OUTFLOW_END_TIME);
        assert!(reach <= 1.1, "t S is at most 1.1, not {reach}");
        // The closed-form guess on the 123 problem, which enters as κ does.
        let guess = 7.0 * (1.15 * 3.5 + 2.2 + 5.0 + 1.0) + 6.0;
        assert!(guess <= 92.0, "the guess errs by {guess}, below the κ of 125 used there");
        // The states: the star's density, momentum and energy, and a fan's momentum and pressure.
        let density = 5.0 * (125.0 / 7.0 + 4.2) + 4.0;
        assert!(density <= 115.0, "behind a rarefaction, {density}");
        for state in [115.0 + 32.0 + 1.0, 125.0 + 4.0, 35.0 + 41.0 + 36.0 + 4.0, 49.0 + 42.0 + 4.0]
        {
            assert!(state <= 150.0, "a state errs by {state}");
        }
        let place = larger(33.0 * reach, (0.5 * 46.0 + 7.0) * reach) + 1.0;
        assert!(place <= 37.3, "a jump is at most {place} off");
        let places = 3.0 * 2.0 * 37.3;
        assert!(places <= 224.0, "three jumps of at most 2 M_k");
        let average = f64::midpoint(224.0, 158.0 / 32.0);
        let mean = 0.5 * (224.0 + 158.0 + 20.0);
        assert!(average <= 115.0, "an average errs by {average} N ε");
        assert!(mean <= 201.0, "the mean errs by {mean} ε");
        assert!(mean < EULER_EXACT_AVERAGE_ROUNDING, "the bound covers both");
        assert_eq!(EULER_EXACT_AVERAGE_ROUNDING.to_bits(), 256.0_f64.to_bits(), "256");
    }

    /// The averages of the scheme `S` at the end of `flow` on `cells` cells.
    fn m2_averages<S: EulerScheme>(flow: &Flow, cells: CellCount) -> Box<[f64]> {
        let averages = flow
            .evolve::<S>(cells)
            .unwrap_or_else(|message| panic!("the controls stay admissible: {message}"));
        assert_eq!(averages.len(), 5 * cells.to_usize(), "five averages per cell");
        averages
    }

    /// The least and the largest ratio of the distances of `S` over the initial ones, over `flows`
    /// at every resolution.
    fn m2_ratios<S: EulerScheme>(flows: &[Flow]) -> (f64, f64) {
        assert!(!flows.is_empty(), "at least one flow");
        let (mut least, mut most) = (f64::INFINITY, 0.0);
        for flow in flows {
            for cells in RESOLUTIONS.map(CellCount::new) {
                let averages = m2_averages::<S>(flow, cells);
                let rows = EulerVariable::ALL.map(|variable| euler_row(&averages, variable));
                let [distance, start] = flow.distances(cells, rows);
                least = smaller(least, distance / start);
                most = larger(most, distance / start);
            }
        }
        assert!(least <= most, "the ratios are ordered");
        (least, most)
    }

    /// Whether `value` rounds to `printed`, a number of three decimals in a doc comment.
    fn m2_rounds_to(value: f64, printed: &str) -> bool {
        assert!(value.is_finite(), "a measured value is finite");
        assert_eq!(printed.len(), 5, "three decimals, such as 0.215");
        format!("{value:.3}") == printed
    }

    /// The largest of the four donor-cell controls' largest ratios over `flows`, and that of LLF.
    fn m2_controls_most(flows: &[Flow]) -> [f64; 2] {
        let (_, llf) = m2_ratios::<EulerCell<EulerLlf>>(flows);
        let (_, hlle) = m2_ratios::<EulerCell<EulerHlle>>(flows);
        let (_, hllc) = m2_ratios::<EulerCell<Hllc>>(flows);
        let (_, godunov) = m2_ratios::<EulerCell<EulerGodunov>>(flows);
        assert!(godunov > 0.0, "a donor-cell scheme errs");
        [larger(larger(llf, hlle), larger(hllc, godunov)), llf]
    }

    /// The ratio ½ parts the controls from the no-op, at ratio 1, by a factor of 2 on each side.
    fn m2_riemann_moved_correctly() {
        let flows = RiemannProblem::ALL.map(RiemannProblem::flow);
        let [most, _] = m2_controls_most(&flows);
        assert!(m2_rounds_to(most, "0.215"), "the controls' largest ratio is {most}");
        assert_eq!(EULER_MOVED_CORRECTLY_RATIO.to_bits(), 0.5_f64.to_bits(), "½");
        assert!(2.0 * most <= EULER_MOVED_CORRECTLY_RATIO, "twice the controls' ratio passes");
        let (still, _) = m2_ratios::<Rusanov<KeepsAverages>>(&flows);
        assert_eq!(still.to_bits(), 1.0_f64.to_bits(), "a no-op has ratio 1");
    }

    /// The largest of the three shock errors of `S` over `problems`: the least and the largest over
    /// the runs.
    fn m2_shock<S: EulerScheme>(problems: &[RiemannProblem]) -> (f64, f64) {
        assert!(!problems.is_empty(), "at least one problem");
        let (mut least, mut most) = (f64::INFINITY, 0.0);
        for problem in problems {
            for cells in RESOLUTIONS.map(CellCount::new) {
                let averages = m2_averages::<S>(&problem.flow(), cells);
                let rows = EulerVariable::ALL.map(|variable| euler_row(&averages, variable));
                let worst = largest_magnitude(&shock_errors(*problem, rows));
                least = smaller(least, worst);
                most = larger(most, worst);
            }
        }
        assert!(least <= most, "the errors are ordered");
        (least, most)
    }

    /// One cell parts the controls from the non-conservative update and the wrong gas.
    fn m2_riemann_shock_position() {
        let (_, llf) = m2_shock::<EulerCell<EulerLlf>>(&ISOLATED_SHOCKS);
        let (_, hlle) = m2_shock::<EulerCell<EulerHlle>>(&ISOLATED_SHOCKS);
        let (_, hllc) = m2_shock::<EulerCell<Hllc>>(&ISOLATED_SHOCKS);
        let (_, godunov) = m2_shock::<EulerCell<EulerGodunov>>(&ISOLATED_SHOCKS);
        let most = larger(larger(llf, hlle), larger(hllc, godunov));
        assert!(m2_rounds_to(most, "0.739"), "the controls' largest error is {most}");
        assert_eq!(most.to_bits(), llf.to_bits(), "it is LLF's");
        let (update, _) = m2_shock::<Rusanov<PrimitiveUpdate>>(&ISOLATED_SHOCKS);
        assert!(m2_rounds_to(update, "1.216"), "the non-conservative update's least is {update}");
        let (gas, _) = m2_shock::<Rusanov<WrongGas>>(&[RiemannProblem::ToroOne]);
        assert!(m2_rounds_to(gas, "1.713"), "the wrong gas's least is {gas}");
        assert_eq!(EULER_SHOCK_POSITION_TOLERANCE.to_bits(), 1.0_f64.to_bits(), "one cell");
        assert!(most < EULER_SHOCK_POSITION_TOLERANCE, "the controls pass");
        assert!(EULER_SHOCK_POSITION_TOLERANCE < smaller(update, gas), "the flaws fail");
    }

    /// 0.15 parts outflow from a wall at the face that the shock leaves through, and from a wrap at
    /// either.
    fn m2_riemann_outflow() {
        let flows = Flow::past_the_ends();
        let [sod, _] = flows;
        let [most, llf] = m2_controls_most(&flows);
        assert!(m2_rounds_to(most, "0.089"), "the controls' largest ratio is {most}");
        assert_eq!(most.to_bits(), llf.to_bits(), "it is LLF's");
        let walls = [
            m2_ratios::<EulerCell<EulerLlf, ReflectingHigh>>(&[sod]).0,
            m2_ratios::<EulerCell<EulerHlle, ReflectingHigh>>(&[sod]).0,
            m2_ratios::<EulerCell<Hllc, ReflectingHigh>>(&[sod]).0,
            m2_ratios::<EulerCell<EulerGodunov, ReflectingHigh>>(&[sod]).0,
        ];
        let wall = walls.into_iter().fold(f64::INFINITY, smaller);
        assert!(m2_rounds_to(wall, "0.233"), "a wall's least ratio is {wall}");
        let wraps = [
            m2_ratios::<EulerCell<EulerLlf, PeriodicLow>>(&flows).0,
            m2_ratios::<EulerCell<EulerHlle, PeriodicLow>>(&flows).0,
            m2_ratios::<EulerCell<Hllc, PeriodicLow>>(&flows).0,
            m2_ratios::<EulerCell<EulerGodunov, PeriodicLow>>(&flows).0,
        ];
        let wrap = wraps.into_iter().fold(f64::INFINITY, smaller);
        assert!(m2_rounds_to(wrap, "0.365"), "a wrap's least ratio is {wrap}");
        let (weak, _) = m2_ratios::<EulerCell<EulerGodunov, ReflectingLow>>(&[sod]);
        assert!(m2_rounds_to(weak, "0.051"), "a wall at the other face, {weak}");
        assert_eq!(EULER_OUTFLOW_RATIO.to_bits(), 0.15_f64.to_bits(), "0.15");
        assert!(1.5 * most <= EULER_OUTFLOW_RATIO, "1.5 times the controls' ratio passes");
        assert!(1.5 * EULER_OUTFLOW_RATIO <= smaller(wall, wrap), "the flaws are 1.5 above");
    }

    // Goal: the constants of shallow water's checks against the exact Riemann solutions have the
    // values that their doc comments derive, so an edited value fails. Method: recompute the
    // conditioning κ of each problem's star depth, the error of its u* and of the places of its
    // jumps, add up the roundings that they enter and compare with the bound; and re-measure the
    // donor-cell controls and the negative ones, whose extremes each separating value must part by
    // the factors claimed.
    #[test]
    fn m3_riemann_constants_match_their_derivations() {
        m3_riemann_rounding();
        m3_riemann_moved_correctly();
        m3_riemann_shock_position();
        m3_riemann_outflow();
        let unit = SHALLOW_WATER_ANCHOR_UNIT;
        assert_eq!(unit.to_bits(), 0.000_1_f64.to_bits(), "a unit of the fourth decimal");
    }

    /// The conditioning of the exact solution of `riemann` at `time`, in units of u: κ, the
    /// relative error of h*; the error of u* over S, the largest |u| + c of its states; the sum of
    /// the errors of the places of its jumps; and S over the largest celerity.
    fn m3_star_errors(riemann: WaterRiemann, time: f64) -> [f64; 4] {
        let WaterRiemann { left, right, .. } = riemann;
        let [star_left, star_right] = WaterSolution::new(riemann).stars();
        let (depth, contact) = (star_left.depth, star_left.velocity[0]);
        let step = (right.velocity[0] - left.velocity[0]).abs();
        let (mut residual, mut slope) = (2.0 * step, 0.0);
        for state in [left, right.mirrored()] {
            let jump = WaterSide::new(state).jump(depth);
            let size = jump.change.abs();
            let wave = if depth > state.depth { 6.0 * size } else { 10.0 * state.celerity() };
            residual += wave + 2.0 * size;
            slope += jump.slope;
        }
        let states = [left, star_left, star_right, right];
        let most = |values: [f64; 4]| values.into_iter().fold(0.0, larger);
        let speed = most(states.map(|state| state.velocity[0].abs() + state.celerity()));
        let celerity = most(states.map(WaterState::celerity));
        assert!(speed > 0.0, "water has a celerity");
        let kappa = residual / (depth * slope) + 1.0;
        let normal = (residual + 0.5 * depth * slope) / speed + 2.0;
        let mut places = 0.0;
        for (state, star) in [(left, contact), (right.mirrored(), -contact)] {
            if depth > state.depth {
                // The speed of a shock that leaves water of the depth h* behind, from the jump of
                // mass: s (h* − h) = h* u* − h u.
                let mass = depth * star - state.depth * state.velocity[0];
                let relative = (state.velocity[0] - mass / (depth - state.depth)).abs();
                assert!(relative <= speed, "a shock is slower than the signals behind it");
                places += (kappa + 6.5) * relative * time + 2.0 * time * speed + 1.0;
            }
        }
        if left.velocity[1].to_bits() != right.velocity[1].to_bits() {
            places += (normal + 1.0) * time * speed + 1.0;
        }
        [kappa, normal, places, speed / celerity]
    }

    /// The terms of `SHALLOW_WATER_EXACT_AVERAGE_ROUNDING` add up as its doc comment derives.
    fn m3_riemann_rounding() {
        let runs = WaterProblem::ALL.map(WaterProblem::flow);
        for flow in runs.into_iter().chain(WaterFlow::past_the_ends()) {
            let [depth, normal, places, froude] = m3_star_errors(flow.riemann, flow.end_time);
            let fans = flow.riemann == WaterProblem::TwoRarefactions.riemann();
            let most = if fans { 83.0 } else { 16.0 };
            assert!(depth <= most, "{flow:?}: κ = {depth} is at most {most}");
            assert!(normal <= 17.0, "{flow:?}: u* errs by {normal} S");
            assert!(places <= 16.0, "{flow:?}: the places err by {places}");
            assert!(froude <= 2.7, "{flow:?}: S is {froude} times the largest celerity");
        }
        // The closed-form guess on the two rarefactions, which enters as κ does.
        let celerity = square_root(GRAVITY);
        let sum = 4.0 * celerity - 10.0;
        let guess = 2.0 * (4.0 * 2.0 * celerity + 4.0 * celerity + 10.0 + sum) / sum + 3.0;
        assert!(guess <= 43.0, "the guess errs by {guess}, below the κ of 83 used there");
        // The states: hu*, and a fan's h and hu.
        let fan = 2.0 * 4.7 * 2.7;
        for state in [83.0 + 17.0 + 1.0, fan + 13.0, fan + 7.7 + 19.0] {
            assert!(state <= 102.0, "a state errs by {state}");
        }
        let average = f64::midpoint(32.0, 110.0 / 32.0);
        let mean = 0.5 * (32.0 + 110.0 + 20.0);
        assert!(average <= 18.0, "an average errs by {average} N ε");
        assert!(mean <= 81.0, "the mean errs by {mean} ε");
        assert!(mean < SHALLOW_WATER_EXACT_AVERAGE_ROUNDING, "the bound covers both");
        assert_eq!(SHALLOW_WATER_EXACT_AVERAGE_ROUNDING.to_bits(), 128.0_f64.to_bits(), "128");
    }

    /// The averages of the scheme `S` at the end of `flow` on `cells` cells.
    fn m3_averages<S: ShallowWaterScheme>(flow: &WaterFlow, cells: CellCount) -> Box<[f64]> {
        let averages = flow
            .evolve::<S>(cells)
            .unwrap_or_else(|message| panic!("the controls stay admissible: {message}"));
        assert_eq!(averages.len(), 4 * cells.to_usize(), "four averages per cell");
        averages
    }

    /// The least and the largest ratio of the distances of `S` over the initial ones, over `flows`
    /// at every resolution.
    fn m3_ratios<S: ShallowWaterScheme>(flows: &[WaterFlow]) -> (f64, f64) {
        assert!(!flows.is_empty(), "at least one flow");
        let (mut least, mut most) = (f64::INFINITY, 0.0);
        for flow in flows {
            for cells in WATER_RESOLUTIONS.map(CellCount::new) {
                let averages = m3_averages::<S>(flow, cells);
                let rows = ShallowWaterVariable::ALL
                    .map(|variable| shallow_water_row(&averages, variable));
                let [distance, start] = flow.distances(cells, rows);
                least = smaller(least, distance / start);
                most = larger(most, distance / start);
            }
        }
        assert!(least <= most, "the ratios are ordered");
        (least, most)
    }

    /// The largest of the three donor-cell controls' largest ratios over `flows`, asserting that it
    /// is LLF's.
    fn m3_controls_most(flows: &[WaterFlow]) -> f64 {
        let (_, llf) = m3_ratios::<WaterCell<WaterLlf>>(flows);
        let (_, hlle) = m3_ratios::<WaterCell<WaterHlle>>(flows);
        let (_, godunov) = m3_ratios::<WaterCell<WaterGodunov>>(flows);
        assert!(godunov > 0.0, "a donor-cell scheme errs");
        assert!(larger(hlle, godunov) < llf, "LLF dissipates the most");
        llf
    }

    /// The ratio ½ parts the controls from the no-op, at ratio 1, by a factor of 1.8 on each side.
    fn m3_riemann_moved_correctly() {
        let flows = WaterProblem::ALL.map(WaterProblem::flow);
        let most = m3_controls_most(&flows);
        assert!(m2_rounds_to(most, "0.266"), "the controls' largest ratio is {most}");
        assert_eq!(SHALLOW_WATER_MOVED_CORRECTLY_RATIO.to_bits(), 0.5_f64.to_bits(), "½");
        assert!(1.8 * most <= SHALLOW_WATER_MOVED_CORRECTLY_RATIO, "1.8 times the ratio passes");
        let (still, _) = m3_ratios::<WaterCell<Still>>(&flows);
        assert_eq!(still.to_bits(), 1.0_f64.to_bits(), "a no-op has ratio 1");
    }

    /// The larger of the two shock errors of `S`: the least and the largest over the runs.
    fn m3_shock<S: ShallowWaterScheme>() -> (f64, f64) {
        assert!(!WATER_SHOCKS.is_empty(), "at least one problem");
        let (mut least, mut most) = (f64::INFINITY, 0.0);
        for problem in WATER_SHOCKS {
            for cells in WATER_RESOLUTIONS.map(CellCount::new) {
                let averages = m3_averages::<S>(&problem.flow(), cells);
                let rows = ShallowWaterVariable::ALL
                    .map(|variable| shallow_water_row(&averages, variable));
                let worst = largest_magnitude(&water_shock_errors(problem, rows));
                least = smaller(least, worst);
                most = larger(most, worst);
            }
        }
        assert!(least <= most, "the errors are ordered");
        (least, most)
    }

    /// ¾ of a cell parts the controls from half the gravity.
    fn m3_riemann_shock_position() {
        let (_, llf) = m3_shock::<WaterCell<WaterLlf>>();
        let (_, hlle) = m3_shock::<WaterCell<WaterHlle>>();
        let (_, godunov) = m3_shock::<WaterCell<WaterGodunov>>();
        assert!(m2_rounds_to(hlle, "0.290"), "HLLE's largest error is {hlle}");
        assert!(larger(llf, godunov) < hlle, "it is the largest");
        let (half, _) = m3_shock::<WaterCell<HalfGravity>>();
        assert!(m2_rounds_to(half, "1.963"), "half the gravity's least is {half}");
        let tolerance = SHALLOW_WATER_SHOCK_POSITION_TOLERANCE;
        assert_eq!(tolerance.to_bits(), 0.75_f64.to_bits(), "¾ of a cell");
        assert!(2.5 * hlle <= tolerance, "2.5 times the controls' error passes");
        assert!(2.5 * tolerance <= half, "the flaw is 2.5 times above");
    }

    /// The least ratio of the three controls with the wrong ends `E` over the outflow runs.
    fn m3_wall<E: Ends>() -> f64 {
        let flows = WaterFlow::past_the_ends();
        let (llf, _) = m3_ratios::<WaterCell<WaterLlf, E>>(&flows);
        let (hlle, _) = m3_ratios::<WaterCell<WaterHlle, E>>(&flows);
        let (godunov, _) = m3_ratios::<WaterCell<WaterGodunov, E>>(&flows);
        assert!(godunov < smaller(llf, hlle), "Godunov's is the least");
        godunov
    }

    /// 0.05 parts outflow from a wall at either face.
    fn m3_riemann_outflow() {
        let most = m3_controls_most(&WaterFlow::past_the_ends());
        assert!(m2_rounds_to(most, "0.013"), "the controls' largest ratio is {most}");
        let wall = smaller(m3_wall::<ReflectingLow>(), m3_wall::<ReflectingHigh>());
        assert!(m2_rounds_to(wall, "0.208"), "a wall's least ratio is {wall}");
        assert_eq!(SHALLOW_WATER_OUTFLOW_RATIO.to_bits(), 0.05_f64.to_bits(), "0.05");
        assert!(3.9 * most <= SHALLOW_WATER_OUTFLOW_RATIO, "3.9 times the controls' ratio passes");
        assert!(3.9 * SHALLOW_WATER_OUTFLOW_RATIO <= wall, "the flaws are 3.9 times above");
    }

    /// The seventh power of `value`.
    fn seventh_power(value: f64) -> f64 {
        let square = value * value;
        let power = square * square * square * value;
        assert!(power.is_finite(), "the power of {value} is finite");
        power
    }

    /// The seventh root of `value`, positive, by bisection to within 2⁻⁶⁰ of the bracket.
    fn seventh_root(value: f64) -> f64 {
        assert!(value > 0.0, "a root is taken of a positive value, not {value}");
        let (mut low, mut high) = (0.0, 1.0 + value);
        for _ in 0..60 {
            let middle = f64::midpoint(low, high);
            if seventh_power(middle) < value {
                low = middle;
            } else {
                high = middle;
            }
        }
        assert!(high > 0.0, "the root of a positive value is positive");
        high
    }

    // Goal: each measured order-2 ceiling is what ADR-20261215-2128 records: 1.5 times the largest
    // error · N² of `reference`'s own control on the smooth profile at N = 64, 128 and 256 and
    // both signs of a, rounded up to two decimals, so a change to the control or the constant
    // fails. Method: re-measure each control and recompute the rounded value bitwise.
    #[test]
    fn measured_ceilings_match_their_controls() {
        let ceilings = [
            (measured_ceiling::<Minmod, Rk2>(), ERROR_CEILING_PLM_MINMOD_SSP_RK2),
            (measured_ceiling::<Minmod, Rk3>(), ERROR_CEILING_PLM_MINMOD_SSP_RK3),
            (measured_ceiling::<VanLeer, Rk2>(), ERROR_CEILING_PLM_VAN_LEER_SSP_RK2),
            (measured_ceiling::<VanLeer, Rk3>(), ERROR_CEILING_PLM_VAN_LEER_SSP_RK3),
            (measured_ceiling::<Central, Rk2>(), ERROR_CEILING_PLM_MC_SSP_RK2),
            (measured_ceiling::<Central, Rk3>(), ERROR_CEILING_PLM_MC_SSP_RK3),
        ];
        for (measured, recorded) in ceilings {
            assert_eq!(measured.to_bits(), recorded.to_bits(), "{recorded} is {measured}");
            let fromm = FROMM_ERROR_COEFFICIENT_SSP_RK2;
            assert!(recorded > fromm, "a limiter's ceiling is above Fromm's leading error");
        }
    }

    // Goal: `reference`'s PLM control, from which the measured ceilings come, is anchored to
    // theory: with the unlimited central slope it is Fromm's scheme, whose leading error term is
    // derived. Method: its largest error · N² on N = 64, 128 and 256 lies within a factor 1.5 of
    // Fromm's derived coefficient, with SSP-RK2 and with SSP-RK3, and SSP-RK2's is the larger,
    // as its time error predicts.
    #[test]
    fn the_fromm_controls_match_their_leading_terms() {
        let coefficients = [
            (largest_scaled_error::<Fromm, Rk2>(), FROMM_ERROR_COEFFICIENT_SSP_RK2),
            (largest_scaled_error::<Fromm, Rk3>(), FROMM_ERROR_COEFFICIENT_SSP_RK3),
        ];
        for (measured, derived) in coefficients {
            assert!(measured <= ERROR_CEILING_FACTOR * derived, "{measured} under 1.5 · {derived}");
            assert!(derived <= ERROR_CEILING_FACTOR * measured, "{measured} over {derived} / 1.5");
        }
        let [(second, _), (third, _)] = coefficients;
        assert!(second > third, "SSP-RK2's time error adds to Fromm's: {second} > {third}");
    }

    /// The largest error · N² of the control PLM with `L` and `I` on the smooth profile at
    /// N = 64, 128 and 256, with both signs of a.
    fn largest_scaled_error<L: Slope, I: Stages>() -> f64 {
        let scaled: Vec<f64> = SPEEDS
            .iter()
            .flat_map(|&speed| {
                smooth_errors::<Plm<L, I>>(speed, Check::Finite, RESOLUTIONS_ORDER_TWO)
                    .expect("the control's runs are finite")
            })
            .map(|(cells, error)| error * f64::from(cells) * f64::from(cells))
            .collect();
        assert_eq!(scaled.len(), 2 * RESOLUTIONS_ORDER_TWO.len(), "two speeds, three resolutions");
        let largest = scaled
            .iter()
            .fold(0.0, |largest, &value| if value > largest { value } else { largest });
        assert!(largest > 0.0, "the control errs");
        largest
    }

    /// 1.5 times [`largest_scaled_error`], rounded up to two decimals.
    fn measured_ceiling<L: Slope, I: Stages>() -> f64 {
        let hundredths = (ERROR_CEILING_FACTOR * largest_scaled_error::<L, I>() * 100.0).ceil();
        assert!(hundredths > 0.0, "the ceiling is positive");
        hundredths / 100.0
    }

    /// The shortfall δ for minmod is 1/5, 2^1.9 is twice 2^0.9, and the residual tolerances are
    /// as derived.
    fn m0b_constants_order() {
        assert_eq!(ORDER_SHORTFALL_MINMOD.to_bits(), (1.0_f64 / 5.0).to_bits(), "δ must be 1/5");
        assert_eq!(
            ERROR_RATIO_SECOND_ORDER.to_bits(),
            (2.0 * ERROR_RATIO_FIRST_ORDER).to_bits(),
            "2^1.9 is twice 2^0.9",
        );
        // On [2, 4), one ulp of c moves c¹⁰ ≈ 2¹⁹ by more than 20 · 2¹⁹ ε / 4 and c⁵ ≈ 2⁹ by
        // more than 10 · 2⁹ ε / 4; each tolerance is half of that bound. Exact dyadic values.
        let tenth_power_bound = 20.0 * 524_288.0 * f64::EPSILON / 4.0;
        let fifth_power_bound = 10.0 * 512.0 * f64::EPSILON / 4.0;
        assert_eq!(
            ERROR_RATIO_SECOND_ORDER_RESIDUAL_TOLERANCE.to_bits(),
            (tenth_power_bound / 2.0).to_bits(),
            "the tolerance is half the one-ulp change of c¹⁰ near 2^1.9",
        );
        assert_eq!(
            ERROR_RATIO_SECOND_ORDER_RESIDUAL_TOLERANCE.to_bits(),
            (1024.0 * ERROR_RATIO_RESIDUAL_TOLERANCE).to_bits(),
            "and 2¹⁰ times the first-order tolerance",
        );
        assert_eq!(
            ERROR_RATIO_MINMOD_RESIDUAL_TOLERANCE.to_bits(),
            (fifth_power_bound / 2.0).to_bits(),
            "the tolerance is half the one-ulp change of c⁵ near 2^1.8",
        );
    }

    /// 2^1.9 and 2^1.8 are correctly rounded, pass their residual tests, and their neighbours
    /// fail both.
    fn m0b_constants_ratios() {
        // 2^1.9 is the c with (c · 2⁵²)¹⁰ = 2⁵³⁹, and 2^1.8 the c with (c · 2⁵²)⁵ = 2²⁶⁹.
        let ratios = [
            (ERROR_RATIO_SECOND_ORDER, 10, 539, ERROR_RATIO_SECOND_ORDER_RESIDUAL_TOLERANCE),
            (ERROR_RATIO_SECOND_ORDER_MINMOD, 5, 269, ERROR_RATIO_MINMOD_RESIDUAL_TOLERANCE),
        ];
        for (ratio, exponent, target, tolerance) in ratios {
            let power = Power { exponent, target };
            assert!(is_root_of_two_rounded(ratio, power), "{ratio} is correctly rounded");
            let residual = second_order_residual(ratio, exponent);
            assert!(residual.abs() <= tolerance, "{ratio} passes, residual {residual}");
            for neighbour in [ratio.next_down(), ratio.next_up()] {
                assert!(!is_root_of_two_rounded(neighbour, power), "{neighbour} is not rounded");
                let off = second_order_residual(neighbour, exponent);
                assert!(off.abs() > tolerance, "the neighbour {neighbour} fails, residual {off}");
            }
        }
    }

    /// The norm ‖u₀‴‖₁ = 96 and Fromm's coefficients 281/100 and 2, from their derivations at
    /// ν = 9/20.
    fn m0b_constants_fromm() {
        // With u₀‴ = 192 (2x − 1), ‖u₀‴‖₁ = 2 · 192 · ∫₀^½ (1 − 2x) dx = 2 · 192 · ¼.
        let norm = Fraction { numerator: 2 * 192, denominator: 4 };
        assert_eq!(norm.numerator, 96 * norm.denominator, "‖u₀‴‖₁ must be 96");
        assert_eq!(SMOOTH_THIRD_DERIVATIVE_L1_NORM.to_bits(), 96.0_f64.to_bits(), "it is 96");
        // At t = 1/4 and ν = 9/20, t ‖u₀‴‖₁ (1/12 + ν²/6) = 24 (1/12 + 81/2400) = 2 + 81/100.
        let courant = Fraction { numerator: 9, denominator: 20 };
        let squared = courant.numerator * courant.numerator;
        let time_term = Fraction {
            numerator: 24 * squared,
            denominator: 6 * courant.denominator * courant.denominator,
        };
        assert_eq!(time_term.numerator * 100, 81 * time_term.denominator, "24 ν²/6 = 81/100");
        assert_eq!(
            FROMM_ERROR_COEFFICIENT_SSP_RK2.to_bits(),
            (281.0_f64 / 100.0).to_bits(),
            "Fromm with SSP-RK2 is 24/12 + 81/100 = 281/100",
        );
        assert_eq!(FROMM_ERROR_COEFFICIENT_SSP_RK3.to_bits(), (24.0_f64 / 12.0).to_bits(), "24/12");
    }

    /// The PLM stage constants bound the roundings they count at ν = ½, and no more.
    fn m0b_constants_rounding() {
        let courant_limit = 0.5;
        // Conservation per stage: (9 + 4kν)/2 with k roundings in the increment.
        let mass_bound = |roundings: f64| 4.5 + 2.0 * roundings * courant_limit;
        let mass = CONSERVATION_CONSTANT_PLM_STAGE;
        assert_eq!(mass.to_bits(), 10.0_f64.to_bits(), "the PLM stage C_mass must be 10");
        assert!(mass_bound(4.0) <= mass, "it must allow the k = 4 counted");
        assert!(mass_bound(5.0) <= mass, "and one more");
        assert!(mass < mass_bound(6.0), "not two more");
        // The overshoot per stage: (5 + wν)/2, with w = 4k + 2(j + 1) + 2r = 16 + 12 + 8 = 36.
        let overshoot_bound = |weighted: f64, courant: f64| 2.5 + 0.5 * weighted * courant;
        let overshoot = OVERSHOOT_CONSTANT_PLM_STAGE;
        assert_eq!(overshoot.to_bits(), 12.0_f64.to_bits(), "the PLM stage margin must be 12");
        let counted = 4.0_f64 * 4.0 + 2.0 * (5.0 + 1.0) + 2.0 * 4.0;
        assert_eq!(counted.to_bits(), 36.0_f64.to_bits(), "w counts 36");
        assert!(overshoot_bound(counted, courant_limit) <= overshoot, "it must allow w = 36");
        assert!(overshoot_bound(38.0, courant_limit) <= overshoot, "and one more per flux");
        assert!(overshoot < overshoot_bound(40.0, courant_limit), "not two more");
        let at_reference = overshoot_bound(counted, COURANT_NUMBER);
        assert!(at_reference < overshoot, "{at_reference} at the reference runs' ν");
        // A PLM stage rounds at least as often as an upwind step.
        assert!(CONSERVATION_CONSTANT <= mass, "no PLM stage rounds less than upwind");
        assert!(OVERSHOOT_CONSTANT <= overshoot, "no PLM stage rounds less than upwind");
    }

    /// The Courant number is 9/20, below 1, and no reference run has a whole step count.
    fn m0_constants_courant_number() {
        assert_eq!(COURANT_NUMBER.to_bits(), (9.0_f64 / 20.0).to_bits(), "ν must be 9/20");
        for exponent in 5_u32..=12 {
            let cells = u128::from(1_u32 << exponent);
            for time in END_TIMES {
                // The count t N / ν = 20 t N / 9 = (20 · numerator · N) / (9 · denominator).
                let remainder = (20 * time.numerator * cells).rem_euclid(9 * time.denominator);
                assert_ne!(remainder, 0, "the step count at N = {cells} must not be an integer");
            }
        }
    }

    /// The shortfall is 1/10, the ceiling factor 3/2 and the residual tolerance 1280ε.
    fn m0_constants_order() {
        assert_eq!(ORDER_SHORTFALL.to_bits(), (1.0_f64 / 10.0).to_bits(), "δ must be 1/10");
        assert_eq!(ERROR_CEILING_FACTOR.to_bits(), (3.0_f64 / 2.0).to_bits(), "factor is 3/2");
        // With δ = 1/10, 2^(1 − δ) = 2^(9/10) solves c¹⁰ = 2⁹, the equation that
        // `ratio_residual` tests.
        // Where c¹⁰ ≈ 2⁹ and c < 2, one ulp moves c¹⁰ by more than 10 · 2⁹ ε / 2; exact, as
        // powers of two times small integers.
        let one_ulp_change_bound = 10.0 * 512.0 * f64::EPSILON / 2.0;
        assert_eq!(
            ERROR_RATIO_RESIDUAL_TOLERANCE.to_bits(),
            (one_ulp_change_bound / 2.0).to_bits(),
            "the tolerance is half of 10 · 2⁹ ε / 2, a bound on the one-ulp change near 2^0.9",
        );
    }

    /// The ratio ½ separates upwind from a no-op, and K = (3/2)² · 8 (1 − ν)/3 = 33/10.
    fn m0_constants_moved_correctly() {
        assert_eq!(MOVED_CORRECTLY_RATIO.to_bits(), 0.5_f64.to_bits(), "the ratio must be ½");
        // K = (3/2)² · 8 (1 − ν)/3, with ν = 9/20 (`COURANT_NUMBER`, checked bitwise above).
        let courant = Fraction { numerator: 9, denominator: 20 };
        let coefficient = Fraction {
            numerator: 3 * 3 * 8 * (courant.denominator - courant.numerator),
            denominator: 2 * 2 * courant.denominator * 3,
        };
        assert_eq!(coefficient.numerator * 10, 33 * coefficient.denominator, "K must be 33/10");
        assert_eq!(
            MOVED_CORRECTLY_CEILING_COEFFICIENT.to_bits(),
            (33.0_f64 / 10.0).to_bits(),
            "MOVED_CORRECTLY_CEILING_COEFFICIENT must be 33/10",
        );
        // Upwind at N = 32, t = 0.3: E² ≤ 8 (1 − ν)/3 · s Δx = (88/60) · (3/10) · (1/32) =
        // 264/19200, against (½ · 2w)² = (½ · 3/10)² = 9/400 for the ratio ½.
        let upwind = Fraction { numerator: 88 * 3, denominator: 60 * 10 * 32 };
        // The ratio ½ (`MOVED_CORRECTLY_RATIO`, checked bitwise above) of the initial distance
        // 2w, with w = 3/20, squared.
        let ratio = Fraction { numerator: 1, denominator: 2 };
        let width = Fraction { numerator: 3, denominator: 20 };
        let distance_allowed = Fraction {
            numerator: ratio.numerator * 2 * width.numerator,
            denominator: ratio.denominator * width.denominator,
        };
        let allowed = Fraction {
            numerator: distance_allowed.numerator * distance_allowed.numerator,
            denominator: distance_allowed.denominator * distance_allowed.denominator,
        };
        assert_eq!(allowed.numerator * 400, 9 * allowed.denominator, "(½ · 2w)² must be 9/400");
        assert!(
            upwind.numerator * allowed.denominator < allowed.numerator * upwind.denominator,
            "upwind's estimated distance at N = 32 must be below the ratio ½",
        );
    }

    /// `C_mass`, the overshoot margin and the step-count factor bound the roundings they count.
    fn m0_constants_rounding() {
        assert_eq!(CONSERVATION_CONSTANT.to_bits(), 8.0_f64.to_bits(), "C_mass must be 8");
        assert_eq!(OVERSHOOT_CONSTANT.to_bits(), 6.0_f64.to_bits(), "the margin must be 6");
        // C_mass at ν = 1, the largest admissible Courant number, with k roundings in the
        // increment: (5 + 2kν)/2 = 5/2 + kν.
        let courant_limit = 1.0;
        let mass_bound = |roundings: f64| 2.5 + roundings * courant_limit;
        assert!(mass_bound(5.0) <= CONSERVATION_CONSTANT, "C_mass must allow k = 5");
        assert!(CONSERVATION_CONSTANT < mass_bound(6.0), "C_mass must not allow k = 6");
        // The overshoot margin at the reference runs' ν, with k + j roundings in the increment
        // and the two fluxes: (1 + 2(k + j)ν)/2 = 1/2 + (k + j)ν, counted k + j = 9.
        let overshoot_bound = |roundings: f64| 0.5 + roundings * COURANT_NUMBER;
        assert!(overshoot_bound(9.0) <= OVERSHOOT_CONSTANT, "the margin must allow k + j = 9");
        assert!(overshoot_bound(12.0) <= OVERSHOOT_CONSTANT, "the margin must allow k + j = 12");
        assert!(OVERSHOOT_CONSTANT < overshoot_bound(13.0), "the margin must not allow 13");

        assert_eq!(STEP_COUNT_ROUNDING.to_bits(), (4.0 * f64::EPSILON).to_bits(), "it is 4ε");
        // Four roundings in the reference's quotient and four in the scheme's step, u = ε/2 each.
        for exponent in 5_u32..=12 {
            let cells = 1_u32 << exponent;
            for time in END_TIMES {
                // The quotient 20 t N / 9 lies `fraction` above an integer.
                let denominator = 9 * time.denominator;
                let remainder = (20 * time.numerator * u128::from(cells)).rem_euclid(denominator);
                // At least 1/9 from a whole number on either side, exactly.
                assert!(9 * remainder >= denominator, "Q lies 1/9 or more above a whole number");
                assert!(
                    9 * (denominator - remainder) >= denominator,
                    "Q lies 1/9 or more below a whole number",
                );
                let fraction = fraction_to_f64(Fraction { numerator: remainder, denominator });
                let quotient = 20.0 * fraction_to_f64(time) * f64::from(cells) / 9.0;
                assert!(
                    quotient * STEP_COUNT_ROUNDING < fraction,
                    "1 − 4ε must not lower the step count's ceiling at N = {cells}",
                );
                assert!(
                    quotient * STEP_COUNT_ROUNDING < 1.0 - fraction,
                    "1 + 4ε must not raise the step count's ceiling at N = {cells}",
                );
            }
        }
    }

    /// The exact averages' bound, 4 N ε, covers the roundings it counts, in units of u = ε/2.
    fn m0_constants_exact_averages() {
        assert_eq!(EXACT_AVERAGE_ROUNDING.to_bits(), 4.0_f64.to_bits(), "the bound must be 4");
        // The smooth profile's roundings, term by term as the doc comment counts them: the
        // midpoint, the evaluation, the h² term, the two additions and the wrap's weighting.
        let smooth = 6.2 + 5.0 + (2.3 + 1.5 + 0.4) + 2.2 + 4.0;
        for exponent in 2_u32..=12 {
            let units = f64::from(1_u32 << exponent);
            // A pulse, from its two edges (u N each), the pulse ends (u (N + 1) each), the two
            // differences, the two subtractions from 1 and the sum of the copies (u each).
            let pulse = 2.0 * units + 2.0 * (units + 1.0) + 2.0 + 2.0 + 1.0;
            let counted = 6.0 * units;
            assert!(pulse <= counted, "the pulse's roundings must fit 3N ε at N = {units}");
            assert!(smooth <= counted, "the smooth profile's must fit 3N ε at N = {units}");
            // The comparison adds the compensated mean's 3u and a conversion's u.
            let compared = counted + 3.0 + 1.0;
            assert!(
                compared <= 2.0 * EXACT_AVERAGE_ROUNDING * units,
                "the bound must cover the comparison's roundings at N = {units}",
            );
        }
        assert!(smooth <= 22.0, "the smooth count is within the 22u that the doc comment states");
    }

    /// The square of ‖u₀″‖₁, 4096/27, from its derivation (4 · 32)² · (¼ − s²)² · 4s², s² = 1/12.
    fn curvature_norm_squared() -> Fraction {
        // The roots of 6x² − 6x + 1, a factor of u₀″ = 32 (6x² − 6x + 1), are x = ½ ± s with
        // s² = (b² − 4ac) / (2a)² = (36 − 24) / 144.
        let roots = Fraction { numerator: 6 * 6 - 4 * 6, denominator: (2 * 6) * (2 * 6) };
        assert_eq!(12 * roots.numerator, roots.denominator, "s² must be 1/12");
        let s_squared = Fraction { numerator: 1, denominator: 12 };
        // At x = ½ − s, x (1 − x) = ¼ − s² = 8/48 and (1 − 2x)² = 4 s² = 4/12.
        let product = Fraction {
            numerator: s_squared.denominator - 4 * s_squared.numerator,
            denominator: 4 * s_squared.denominator,
        };
        let slope_squared =
            Fraction { numerator: 4 * s_squared.numerator, denominator: s_squared.denominator };
        let norm_squared = Fraction {
            numerator: (4 * 32)
                * (4 * 32)
                * product.numerator
                * product.numerator
                * slope_squared.numerator,
            denominator: product.denominator * product.denominator * slope_squared.denominator,
        };
        assert_eq!(
            norm_squared.numerator * 81,
            12_288 * norm_squared.denominator,
            "‖u₀″‖₁² must be (64√3/9)² = 12288/81",
        );
        norm_squared
    }

    /// Whether `value` in [8, 16) is √`square` correctly rounded. There `value` = m · 2⁻⁴⁹, and
    /// it is exactly when (2m − 1)² · den < num · 2¹⁰⁰ < (2m + 1)² · den.
    fn is_root_correctly_rounded(value: f64, square: Fraction) -> bool {
        assert!(square.numerator < 1 << 27, "num · 2¹⁰⁰ must fit in u128");
        assert!(square.denominator < 1 << 19, "(2m + 1)² · den must fit in u128");
        let bits = value.to_bits();
        assert_eq!(bits >> 52, 1023 + 3, "the value must be positive and in [8, 16)");
        let fraction_mask = (1_u64 << 52) - 1;
        let significand = u128::from((bits & fraction_mask) | (1_u64 << 52));
        let lower = (2 * significand - 1) * (2 * significand - 1) * square.denominator;
        let upper = (2 * significand + 1) * (2 * significand + 1) * square.denominator;
        let target = square.numerator << 100;
        lower < target && target < upper
    }

    /// The residual c¹⁰ − 2⁹, with c¹⁰ as ((c²)²)² · c². The subtraction is exact near 2⁹.
    fn ratio_residual(ratio: f64) -> f64 {
        assert!(ratio > 1.0, "the error ratio of order 0.9 must be above 1");
        assert!(ratio < 2.0, "the error ratio of order 0.9 must be below 2");
        let square = ratio * ratio;
        let fourth = square * square;
        let eighth = fourth * fourth;
        let tenth = eighth * square;
        assert!(tenth.is_finite(), "c¹⁰ must be finite");
        tenth - 512.0
    }

    /// A power of two that a ratio c is a root of: (c · 2⁵²)^`exponent` = 2^`target`.
    #[derive(Clone, Copy)]
    struct Power {
        /// The exponent of c.
        exponent: u32,
        /// The exponent of two that (c · 2⁵²)^`exponent` equals.
        target: u32,
    }

    /// The residual of an order-2 ratio c: c¹⁰ − 2¹⁹ as ((c²)²)² · c², or c⁵ − 2⁹ as
    /// (c²)² · c. The subtraction is exact near the root.
    fn second_order_residual(ratio: f64, exponent: u32) -> f64 {
        assert!(ratio > 2.0, "an order-2 ratio is above 2");
        assert!(ratio < 4.0, "an order-2 ratio is below 4");
        let square = ratio * ratio;
        let fourth = square * square;
        let residual = match exponent {
            10 => fourth * fourth * square - 524_288.0,
            5 => fourth * ratio - 512.0,
            other => unreachable!("no order-2 ratio solves a power {other}"),
        };
        assert!(residual.is_finite(), "the residual is finite");
        residual
    }

    /// Whether `value` in [2, 4) is the root c of (c · 2⁵²)^e = 2^target, e and target from
    /// `power`, correctly rounded. There `value` = m · 2⁻⁵¹, and it is exactly when
    /// (2m − 1)^e < 2^target < (2m + 1)^e, compared in 576-bit integers.
    fn is_root_of_two_rounded(value: f64, power: Power) -> bool {
        let Power { exponent, target } = power;
        let bits = value.to_bits();
        assert_eq!(bits >> 52, 1024, "the value must be positive and in [2, 4)");
        assert!(target < 576, "2^target must fit in 576 bits");
        let significand = (bits & ((1_u64 << 52) - 1)) | (1_u64 << 52);
        let mut wide_target: Wide = [0; 9];
        let limb = usize::try_from(target.div_euclid(64)).expect("a limb index fits in usize");
        wide_target[limb] = 1 << target.rem_euclid(64);
        let lower = wide_power(2 * significand - 1, exponent);
        let upper = wide_power(2 * significand + 1, exponent);
        let below = lower.iter().rev().cmp(wide_target.iter().rev()) == Ordering::Less;
        let above = upper.iter().rev().cmp(wide_target.iter().rev()) == Ordering::Greater;
        below && above
    }

    /// Whether `value` in [1, 2) is 2^0.9 correctly rounded. There `value` = m · 2⁻⁵², and it
    /// is exactly when (2m − 1)¹⁰ < 2⁵³⁹ < (2m + 1)¹⁰, compared in 576-bit integers.
    fn is_ratio_correctly_rounded(value: f64) -> bool {
        let bits = value.to_bits();
        assert_eq!(bits >> 52, 1023, "the value must be positive and in [1, 2)");
        let significand = (bits & ((1_u64 << 52) - 1)) | (1_u64 << 52);
        let mut target: Wide = [0; 9];
        // 2⁵³⁹ is bit 539 − 8 · 64 = 27 of the top limb.
        target[8] = 1 << 27;
        let lower = wide_power_ten(2 * significand - 1);
        let upper = wide_power_ten(2 * significand + 1);
        let below = lower.iter().rev().cmp(target.iter().rev()) == Ordering::Less;
        let above = upper.iter().rev().cmp(target.iter().rev()) == Ordering::Greater;
        below && above
    }

    /// `base`¹⁰ as a 576-bit integer; `base` < 2⁵⁴, so the power stays below 2⁵⁴⁰.
    fn wide_power_ten(base: u64) -> Wide {
        assert!(base < 1 << 54, "base¹⁰ must fit in 576 bits");
        assert!(base > 0, "the base of the power must be positive");
        wide_power(base, 10)
    }

    /// `base`^`exponent` as a 576-bit integer; `base` < 2⁵⁴ and `exponent` ≤ 10, so the power
    /// stays below 2⁵⁴⁰.
    fn wide_power(base: u64, exponent: u32) -> Wide {
        assert!(base < 1 << 54, "base^exponent must fit in 576 bits");
        assert!(exponent <= 10, "base^exponent must fit in 576 bits");
        let mut power: Wide = [0; 9];
        power[0] = 1;
        for _ in 0..exponent {
            power = wide_times(power, base);
        }
        power
    }

    /// `value` · `factor`, which must fit in 576 bits.
    fn wide_times(value: Wide, factor: u64) -> Wide {
        let mut product: Wide = [0; 9];
        let mut carry = 0_u128;
        for (limb_product, limb) in product.iter_mut().zip(value) {
            let wide = u128::from(limb) * u128::from(factor) + carry;
            *limb_product = u64::try_from(wide & u128::from(u64::MAX)).expect("masked to u64");
            carry = wide >> 64;
        }
        assert_eq!(carry, 0, "the product must fit in 576 bits");
        product
    }

    /// `fraction` as an `f64`, with the one rounding of the division.
    fn fraction_to_f64(fraction: Fraction) -> f64 {
        assert!(fraction.denominator > 0, "a fraction must have a positive denominator");
        let numerator = u32::try_from(fraction.numerator).expect("the numerator fits in u32");
        let denominator = u32::try_from(fraction.denominator).expect("the denominator fits in u32");
        f64::from(numerator) / f64::from(denominator)
    }

    // Goal: each constant that M1 derives has the value its doc comment derives, so an edited
    // value fails. Method: the order-1 coefficient TV_ξ(β(u₀) ln(1 + t u₀′)) and Fromm's two
    // coefficients recomputed with arithmetic only, a series for the logarithm and each
    // extremum refined, within half a unit of the ninth decimal; the donor-cell controls within
    // [`ERROR_CEILING_FACTOR`] of the order-1 term and twice the dissipation above it; the
    // rounding and quadrature bounds redone from their terms; the set ratios bitwise.
    #[test]
    fn m1_constants_match_their_derivations() {
        const { assert!(LOGARITHM_TERMS >= 24, "the series reaches 9⁻²⁴") };
        assert!(GRID.is_power_of_two(), "the grid's points are exact");
        m1_constants_order_one();
        m1_constants_fromm();
        m1_constants_donor_cell();
        m1_constants_rounding();
        m1_constants_ratios();
    }

    // Goal: each measured Burgers ceiling is what ADR-20261215-2128 records: 1.5 times the
    // largest error · N² of `reference`'s own control with the row's limiter, Riemann solver and
    // integrator on the smooth profile and its negation at N = 64, 128 and 256, rounded up to two
    // decimals, so a change to the control or the constant fails; and the controls are anchored:
    // with Fromm's slope each is within a factor 1.5 of Fromm's derived error. Method: re-measure
    // each control, recompute the rounded value bitwise, and compare it with the constant that
    // `crate::burgers` reads for the row.
    #[test]
    fn the_burgers_measured_ceilings_match_their_controls() {
        burgers_ceilings::<Minmod, Rk2>();
        burgers_ceilings::<Minmod, Rk3>();
        burgers_ceilings::<VanLeer, Rk2>();
        burgers_ceilings::<VanLeer, Rk3>();
        burgers_ceilings::<Central, Rk2>();
        burgers_ceilings::<Central, Rk3>();
        let coefficients = [
            (
                burgers_scaled_error::<PlmBurgers<Fromm, Rk2, Godunov>>(),
                BURGERS_FROMM_ERROR_COEFFICIENT_SSP_RK2,
            ),
            (
                burgers_scaled_error::<PlmBurgers<Fromm, Rk3, Godunov>>(),
                BURGERS_FROMM_ERROR_COEFFICIENT_SSP_RK3,
            ),
        ];
        for (measured, derived) in coefficients {
            assert!(measured <= ERROR_CEILING_FACTOR * derived, "{measured} under 1.5 · {derived}");
            assert!(derived <= ERROR_CEILING_FACTOR * measured, "{measured} over {derived} / 1.5");
        }
        let [(second, _), (third, _)] = coefficients;
        assert!(second > third, "SSP-RK2's time error adds to Fromm's: {second} > {third}");
    }

    /// Re-measures the three ceilings of PLM with `L` and `I`, one per Riemann solver.
    fn burgers_ceilings<L: Slope, I: Stages>() {
        let limiter = L::LIMITER.expect("a row's limiter");
        let ceilings = [
            (burgers_measured_ceiling::<PlmBurgers<L, I, Llf>>(), Llf::SOLVER),
            (burgers_measured_ceiling::<PlmBurgers<L, I, Hlle>>(), Hlle::SOLVER),
            (burgers_measured_ceiling::<PlmBurgers<L, I, Godunov>>(), Godunov::SOLVER),
        ];
        for ((measured, largest), solver) in ceilings {
            let recorded = measured_coefficient(limiter, solver, I::INTEGRATOR);
            assert_eq!(
                measured.to_bits(),
                recorded.to_bits(),
                "{limiter:?}, {solver:?}, {:?}: {recorded} is {measured}, from {largest}",
                I::INTEGRATOR,
            );
            let fromm = BURGERS_FROMM_ERROR_COEFFICIENT_SSP_RK2;
            assert!(recorded > fromm, "a limiter's ceiling is above Fromm's leading error");
        }
    }

    /// The largest error · N² of the Burgers control `S` on the smooth profile and its negation
    /// at N = 64, 128 and 256.
    fn burgers_scaled_error<S: BurgersScheme>() -> f64 {
        let scaled: Vec<f64> = [Sign::Positive, Sign::Negative]
            .iter()
            .flat_map(|&sign| {
                burgers_smooth_errors::<S>(sign, 2).expect("the control's runs are finite")
            })
            .map(|(cells, error)| error * f64::from(cells) * f64::from(cells))
            .collect();
        assert_eq!(scaled.len(), 6, "two signs, three resolutions");
        let largest = scaled
            .iter()
            .fold(0.0, |largest, &value| if value > largest { value } else { largest });
        assert!(largest > 0.0, "the control errs");
        largest
    }

    /// 1.5 times [`burgers_scaled_error`], rounded up to two decimals, and the error it came from.
    fn burgers_measured_ceiling<S: BurgersScheme>() -> (f64, f64) {
        let largest = burgers_scaled_error::<S>();
        let hundredths = (ERROR_CEILING_FACTOR * largest * 100.0).ceil();
        assert!(hundredths > 0.0, "the ceiling is positive");
        assert!(hundredths >= ERROR_CEILING_FACTOR * largest * 100.0, "rounded up");
        (hundredths / 100.0, largest)
    }

    /// The terms of the series of the logarithm, ln x = 2 Σ z^(2k+1)/(2k + 1), z = (x − 1)/(x + 1).
    const LOGARITHM_TERMS: u32 = 24;

    /// The golden-section steps that refine an extremum: 0.618⁸⁰ of the grid's 2⁻¹¹ is below
    /// 10⁻¹⁹, past where rounding stops the bracket from narrowing.
    const GOLDEN_STEPS: u32 = 80;

    /// The grid on which [`periodic_total_variation`] finds the extrema: 2¹² points.
    const GRID: u32 = 4096;

    /// The logarithm ln x for x in [½, 2], from the series in z = (x − 1)/(x + 1), |z| ≤ ⅓, whose
    /// terms fall by z² ≤ 1/9 each: 24 terms reach 9⁻²⁴ < 10⁻²², far below ε.
    fn logarithm(value: f64) -> f64 {
        assert!((0.5..=2.0).contains(&value), "the series converges fast on [½, 2], not {value}");
        let ratio = (value - 1.0) / (value + 1.0);
        let square = ratio * ratio;
        let mut power = ratio;
        let mut sum = 0.0;
        for term in 0..LOGARITHM_TERMS {
            sum += power / f64::from(2 * term + 1);
            power *= square;
        }
        assert!(power.abs() <= f64::EPSILON * ratio.abs(), "the series has converged");
        2.0 * sum
    }

    /// The smooth Burgers profile, c = 1 and b = ½, and its first two derivatives at y in [0, 1).
    fn burgers_profile(position: f64) -> (f64, f64, f64) {
        let within = position.rem_euclid(1.0);
        let product = within * (1.0 - within);
        let value = 1.0 + 8.0 * (product * product);
        let slope = 16.0 * product * (1.0 - 2.0 * within);
        let curvature = 16.0 * ((6.0 * within - 6.0) * within + 1.0);
        assert!(value >= 1.0, "u₀ ≥ c = 1");
        assert!(slope.abs() <= 1.54, "|u₀′| ≤ 8√3/9 < 1.54");
        (value, slope, curvature)
    }

    /// The order-1 integrand G(ξ) = β(u₀) ln(1 + t u₀′), β(u) = ½(|u| − ν u²/U), U = 3/2.
    fn order_one_integrand(position: f64) -> f64 {
        let (value, slope, _) = burgers_profile(position);
        let jacobian = 1.0 + 0.25 * slope;
        assert!(jacobian > 0.6, "the profile has not broken");
        let dissipation = 0.5 * (value - BURGERS_COURANT_NUMBER * (value * value) / 1.5);
        assert!(dissipation > 0.0, "upwind dissipates at ν < 1");
        dissipation * logarithm(jacobian)
    }

    /// Fromm's spatial integrand H(ξ) = u₀ u₀″ t (2 + t u₀′) / (2 J²) at t = ¼.
    fn fromm_space(position: f64) -> f64 {
        let (value, slope, curvature) = burgers_profile(position);
        let jacobian = 1.0 + 0.25 * slope;
        assert!(jacobian > 0.6, "the profile has not broken");
        value * curvature * 0.25 * (2.0 + 0.25 * slope) / (2.0 * (jacobian * jacobian))
    }

    /// SSP-RK2's integrand K(ξ) = t ((1/4) u₀² u₀′² / J + (1/12) u₀³ u₀″ (2 + t u₀′) / J²).
    fn fromm_time(position: f64) -> f64 {
        let (value, slope, curvature) = burgers_profile(position);
        let jacobian = 1.0 + 0.25 * slope;
        assert!(jacobian > 0.6, "the profile has not broken");
        let first = (value * value) * (slope * slope) / (4.0 * jacobian);
        let second = (value * value * value) * curvature * (2.0 + 0.25 * slope)
            / (12.0 * (jacobian * jacobian));
        0.25 * (first + second)
    }

    /// Which extremum [`refine`] looks for.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Extremum {
        /// The largest value.
        Maximum,
        /// The least value.
        Minimum,
    }

    /// A bracket [`start`, `end`] of an extremum.
    #[derive(Clone, Copy, Debug)]
    struct Bracket {
        /// The left end.
        start: f64,
        /// The right end, above the left.
        end: f64,
    }

    /// The `extremum` of `function` in the `bracket` by golden-section search.
    fn refine(bracket: Bracket, extremum: Extremum, function: &dyn Fn(f64) -> f64) -> f64 {
        let Bracket { start, end } = bracket;
        assert!(start < end, "the bracket is not empty");
        let better = |first: f64, second: f64| match extremum {
            Extremum::Maximum => function(first) > function(second),
            Extremum::Minimum => function(first) < function(second),
        };
        let golden = 0.618_033_988_749_894_8;
        let (mut low, mut high) = (start, end);
        for _ in 0..GOLDEN_STEPS {
            let lower = high - golden * (high - low);
            let upper = low + golden * (high - low);
            if better(lower, upper) {
                high = upper;
            } else {
                low = lower;
            }
        }
        assert!(high - low <= 1.0e-12, "the bracket [{low}, {high}] has narrowed");
        function(low.midpoint(high))
    }

    /// The total variation over a period of the periodic `function`: the sum of the rises and
    /// falls between its local extrema in order, each found on a grid of [`GRID`] points and
    /// refined by [`refine`].
    fn periodic_total_variation(function: &dyn Fn(f64) -> f64) -> f64 {
        let spacing = 1.0 / f64::from(GRID);
        let mut extrema = Vec::new();
        for point in 0..GRID {
            let position = f64::from(point) * spacing;
            let (before, here) = (function(position - spacing), function(position));
            let after = function(position + spacing);
            let bracket = Bracket { start: position - spacing, end: position + spacing };
            let found = if here > before && here >= after {
                Some(Extremum::Maximum)
            } else if here < before && here <= after {
                Some(Extremum::Minimum)
            } else {
                None
            };
            if let Some(extremum) = found {
                extrema.push(refine(bracket, extremum, function));
            }
        }
        assert!(extrema.len() >= 2, "a periodic function that varies has a maximum and a minimum");
        let first = *extrema.first().expect("at least two extrema");
        let total: f64 = extrema
            .windows(2)
            .map(|pair| {
                let &[earlier, later] = pair else {
                    unreachable!("a window of two holds two extrema");
                };
                (later - earlier).abs()
            })
            .chain([(first - *extrema.last().expect("at least two extrema")).abs()])
            .sum();
        assert!(total > 0.0, "the function varies");
        total
    }

    /// `value` is `computed` rounded to nine decimals: within half a unit of the ninth.
    ///
    /// # Symmetric
    ///
    /// The test is |`value` − `computed`| ≤ ½ · 10⁻⁹, which does not depend on the order of the
    /// two.
    fn rounded_to_nine_decimals(value: f64, computed: f64) -> bool {
        assert!(value.is_finite(), "the constant is finite");
        assert!(computed.is_finite(), "the derivation is finite");
        (value - computed).abs() <= 0.5e-9
    }

    /// The order-1 coefficient is `TV_ξ(G)` rounded to nine decimals, and G has one maximum and one
    /// minimum, so TV is 2 (max − min).
    fn m1_constants_order_one() {
        let total = periodic_total_variation(&order_one_integrand);
        assert!(
            rounded_to_nine_decimals(BURGERS_ORDER_ONE_ERROR_COEFFICIENT, total),
            "BURGERS_ORDER_ONE_ERROR_COEFFICIENT must be TV(G) = {total} to nine decimals",
        );
        let largest =
            refine(Bracket { start: 0.2, end: 0.25 }, Extremum::Maximum, &order_one_integrand);
        let least =
            refine(Bracket { start: 0.75, end: 0.8 }, Extremum::Minimum, &order_one_integrand);
        let twice = 2.0 * (largest - least);
        assert!((twice - total).abs() <= 1.0e-12, "TV(G) = 2 (max − min): {twice} and {total}");
        let ln_two = logarithm(2.0);
        assert!((ln_two - LN_2).abs() <= f64::EPSILON, "ln 2, {ln_two}");
        assert!((logarithm(0.5) + ln_two).abs() <= f64::EPSILON, "ln ½ = −ln 2");
    }

    /// Fromm's coefficients are `TV_ξ(H)/12` and `TV_ξ(H/12 + (ν²/U²) K)` rounded to nine
    /// decimals.
    fn m1_constants_fromm() {
        let third = periodic_total_variation(&fromm_space) / 12.0;
        assert!(
            rounded_to_nine_decimals(BURGERS_FROMM_ERROR_COEFFICIENT_SSP_RK3, third),
            "BURGERS_FROMM_ERROR_COEFFICIENT_SSP_RK3 must be TV(H)/12 = {third} to nine decimals",
        );
        let weight = BURGERS_COURANT_NUMBER * BURGERS_COURANT_NUMBER / (1.5 * 1.5);
        let combined = |position: f64| fromm_space(position) / 12.0 + weight * fromm_time(position);
        let second = periodic_total_variation(&combined);
        assert!(
            rounded_to_nine_decimals(BURGERS_FROMM_ERROR_COEFFICIENT_SSP_RK2, second),
            "BURGERS_FROMM_ERROR_COEFFICIENT_SSP_RK2 must be {second} to nine decimals",
        );
        assert_eq!(
            fromm_space(0.0).to_bits(),
            4.0_f64.to_bits(),
            "H(0) = c · 32 b · ¼ · 2 / 2 = 4"
        );
    }

    /// The donor-cell control's errors on the smooth runs, over
    /// `BURGERS_ORDER_ONE_ERROR_COEFFICIENT` · Δx, for both signs at each N.
    fn donor_cell_ratios<S: BurgersScheme>() -> Vec<f64> {
        let mut ratios = Vec::new();
        for sign in [Sign::Positive, Sign::Negative] {
            let errors =
                burgers_smooth_errors::<S>(sign, 1).expect("the control's runs are finite");
            for (cells, error) in errors {
                ratios.push(error * f64::from(cells) / BURGERS_ORDER_ONE_ERROR_COEFFICIENT);
            }
        }
        assert_eq!(ratios.len(), 6, "two signs, three resolutions");
        assert!(ratios.iter().all(|ratio| *ratio > 0.0), "donor cell errs");
        ratios
    }

    /// Each donor-cell control is within [`ERROR_CEILING_FACTOR`] of the derived order-1 error
    /// either way, and twice the dissipation is above that factor at every N.
    fn m1_constants_donor_cell() {
        let rows = [
            donor_cell_ratios::<DonorCell<Llf>>(),
            donor_cell_ratios::<DonorCell<Hlle>>(),
            donor_cell_ratios::<DonorCell<Godunov>>(),
        ];
        for ratio in rows.iter().flatten() {
            assert!(*ratio <= ERROR_CEILING_FACTOR, "under the ceiling: {ratio}");
            assert!(
                ratio * ERROR_CEILING_FACTOR >= 1.0,
                "within 1.5 of the derived error: {ratio}"
            );
        }
        for ratio in donor_cell_ratios::<DonorCell<DoubleDissipation>>() {
            assert!(ratio > ERROR_CEILING_FACTOR, "twice the dissipation is over: {ratio}");
            assert!(ratio <= 2.0, "and at most twice the error: {ratio}");
        }
    }

    /// The terms of `BURGERS_EXACT_AVERAGE_ROUNDING` and `BURGERS_QUADRATURE_COEFFICIENT` add up
    /// as their doc comments derive, in units of u for the first.
    fn m1_constants_rounding() {
        let total = |terms: &[f64]| -> f64 { terms.iter().sum() };
        let product = |factors: &[u64]| -> u64 { factors.iter().product() };
        // The bound |u₀′| ≤ 8√3/9 < 1.54: (8√3/9)² = 64/27 < 1.54² = 2.3716, in integers.
        assert!(product(&[64, 10_000]) < product(&[27, 23_716]), "8√3/9 < 1.54");
        let slope_bound = total(&[1.54]);
        assert!(1.0 - 0.25 * slope_bound >= 0.615, "J ≥ 0.615");
        assert!(total(&[4.5, slope_bound]) <= 6.1, "u₀ errs by at most 6.1u");
        assert!(total(&[0.25 * 6.1, 1.0]) / 0.615 < 4.3, "the sign change lies within 4.3u");
        let foot = total(&[4.3, 4.0, 1.0]);
        assert!(1.5 * total(&[1.0, 0.25 * slope_bound]) < 2.08, "W′ = u₀ J < 2.08");
        assert!(foot * 2.08 <= 19.4, "the foot moves W by at most 19.4u");
        assert!(total(&[40.0 * (8.0 / 15.0) * 0.5]) <= 10.7, "the bump's bracket, 10.7u");
        let evaluation = total(&[1.6, 1.5, 10.7, 1.3, 3.0, 2.6, 1.5]);
        assert!(evaluation <= 22.2 + 1.0e-12, "W errs by at most 22.2u");
        let edge = total(&[19.4, evaluation]);
        let average = total(&[2.0 * edge, 0.4]) / 2.0;
        assert!(average <= 41.8 + 1.0e-12, "an average errs by 41.8 N ε");
        let mass = total(&[2.0 * edge, 1.5, 3.0]) / 2.0;
        assert!(mass <= 44.0, "the mean errs by 44 ε");
        assert!(average < BURGERS_EXACT_AVERAGE_ROUNDING, "the bound covers the averages");
        assert!(mass < BURGERS_EXACT_AVERAGE_ROUNDING, "the bound covers the mass");
        assert_eq!(BURGERS_EXACT_AVERAGE_ROUNDING.to_bits(), 64.0_f64.to_bits(), "64");
        // J ≥ 3/5: (8√3/9)/4 < 2/5, that is 64 · 3 / 81 < (8/5)², in integers.
        assert!(product(&[64, 3, 25]) < product(&[64, 81]), "J ≥ 3/5 for b = ½");
        // 192/J⁵ + 10 t · 16 · 96/J⁶ + 15 t² · 16³/J⁷ at J = 3/5, rounded up term by term.
        let fourth = total(&[192.0 * 3125.0 / 243.0]);
        let mixed = total(&[10.0 * 0.25 * 16.0 * 96.0 * 15_625.0 / 729.0]);
        let cubed = total(&[15.0 * 0.0625 * 4096.0 * 78_125.0 / 2187.0]);
        assert!(fourth <= 2470.0, "|u₀⁗|/J⁵ ≤ 2470");
        assert!(mixed <= 82_305.0, "10 t |u₀″ u₀‴|/J⁶ ≤ 82 305");
        assert!(cubed <= 137_175.0, "15 t² |u₀″|³/J⁷ ≤ 137 175");
        let fourth_derivative = total(&[2470.0, 82_305.0, 137_175.0]);
        assert!(fourth_derivative < 222_000.0, "|u_xxxx| < 222 000");
        let simpson = fourth_derivative / 180.0;
        assert!(simpson <= BURGERS_QUADRATURE_COEFFICIENT, "K covers Simpson's term");
        assert_eq!(BURGERS_QUADRATURE_COEFFICIENT.to_bits(), 1250.0_f64.to_bits(), "1250");
    }

    /// The set ratios of the Burgers checks.
    fn m1_constants_ratios() {
        assert_eq!(BURGERS_MOVED_CORRECTLY_RATIO.to_bits(), 0.5_f64.to_bits(), "½");
        assert_eq!(BURGERS_SHOCK_POSITION_TOLERANCE.to_bits(), 0.5_f64.to_bits(), "half a cell");
        assert_eq!(BURGERS_TRANSONIC_RATIO.to_bits(), 0.25_f64.to_bits(), "¼");
        const { assert!(BURGERS_MOVED_CORRECTLY_RATIO < 1.0, "a no-op, at ratio 1, fails") };
        const { assert!(BURGERS_TRANSONIC_RATIO < 0.4, "Roe on problem 3, at 0.4 or more, fails") };
    }

    // Goal: each constant that the smooth Euler waves add has the value its doc comment derives, so
    // an edited value fails. Method: the order-1 coefficients 5/2 · t · TV(β(ρ₀) ρ₀′) and Fromm's
    // two recomputed with arithmetic only, within half a unit of the ninth decimal; the donor-cell
    // controls within [`ERROR_CEILING_FACTOR`] of the order-1 terms either way, and twice the
    // dissipation above it; the rounding and quadrature bounds redone from their terms.
    #[test]
    fn m2_constants_match_their_derivations() {
        m2_smooth_order_one();
        m2_smooth_fromm();
        m2_smooth_rounding();
        m2_smooth_foot();
        m2_smooth_quadrature();
        m2_smooth_donor_cell::<EulerLlf>(EULER_ENTROPY_ERROR_COEFFICIENT_LLF);
        m2_smooth_donor_cell::<EulerHlle>(EULER_ENTROPY_ERROR_COEFFICIENT_HLLE);
        m2_smooth_donor_cell::<Hllc>(EULER_ENTROPY_ERROR_COEFFICIENT_HLLC);
    }

    /// The largest |u| + c of the entropy wave, 1 + √(7/5), at its least density, 1.
    fn m2_entropy_speed() -> f64 {
        let speed = 1.0 + square_root(1.4);
        assert!((speed - 2.183).abs() < 5.0e-4, "s is 2.183, not {speed}");
        speed
    }

    /// The value β(ρ₀) ρ₀′ at `position` for the solver's dissipation D on a contact, β = ½ (D −
    /// ν/s).
    fn m2_order_one_integrand(solver: RiemannSolver, position: f64) -> f64 {
        let within = position.rem_euclid(1.0);
        let product = within * (1.0 - within);
        let density = 1.0 + 8.0 * (product * product);
        assert!((1.0..=1.5).contains(&density), "ρ₀ = {density} lies in [1, 3/2]");
        let sound = square_root(1.4 / density);
        let dissipation = match solver {
            RiemannSolver::Llf => 1.0 + sound,
            RiemannSolver::Hlle => larger(sound, 1.0),
            RiemannSolver::Hllc => 1.0,
        };
        let diffusion = 0.5 * (dissipation - COURANT_NUMBER / m2_entropy_speed());
        assert!(diffusion > 0.0, "the scheme dissipates");
        diffusion * (16.0 * product * (1.0 - 2.0 * within))
    }

    /// Each order-1 coefficient is 5/2 · ¼ · TV(β(ρ₀) ρ₀′) rounded to nine decimals, and HLLC's has
    /// its closed form.
    fn m2_smooth_order_one() {
        let recorded = [
            (RiemannSolver::Llf, EULER_ENTROPY_ERROR_COEFFICIENT_LLF),
            (RiemannSolver::Hlle, EULER_ENTROPY_ERROR_COEFFICIENT_HLLE),
            (RiemannSolver::Hllc, EULER_ENTROPY_ERROR_COEFFICIENT_HLLC),
        ];
        for (solver, coefficient) in recorded {
            let integrand = |position: f64| m2_order_one_integrand(solver, position);
            let computed = 2.5 * 0.25 * periodic_total_variation(&integrand);
            assert!(
                rounded_to_nine_decimals(coefficient, computed),
                "{solver:?}: {coefficient} must be {computed} to nine decimals",
            );
        }
        let upwind = 0.5 * (1.0 - COURANT_NUMBER / m2_entropy_speed());
        let closed = 2.5 * 0.25 * upwind * (0.5 * SMOOTH_CURVATURE_L1_NORM);
        assert!(
            rounded_to_nine_decimals(EULER_ENTROPY_ERROR_COEFFICIENT_HLLC, closed),
            "HLLC's is {closed} in closed form",
        );
    }

    /// Fromm's coefficients on the entropy wave are 5/2 + 5 (ν/s)² to nine decimals, and 5/2.
    fn m2_smooth_fromm() {
        let courant = COURANT_NUMBER / m2_entropy_speed();
        assert!(courant < COURANT_NUMBER, "the wave is slower than the sound it carries");
        let size = 2.5 * 0.25 * (0.5 * SMOOTH_THIRD_DERIVATIVE_L1_NORM);
        let second = size * (1.0 / 12.0 + courant * courant / 6.0);
        assert!(
            rounded_to_nine_decimals(EULER_ENTROPY_FROMM_ERROR_COEFFICIENT_SSP_RK2, second),
            "with SSP-RK2 it is {second}",
        );
        let third = EULER_ENTROPY_FROMM_ERROR_COEFFICIENT_SSP_RK3;
        assert_eq!(third.to_bits(), (size / 12.0).to_bits(), "with SSP-RK3 it is 30/12");
    }

    /// The terms of `EULER_SMOOTH_AVERAGE_ROUNDING` add up as its doc comment derives, in units of
    /// u.
    fn m2_smooth_rounding() {
        // The bounds: |φ′| ≤ 16√3/9 < 3.08, since 256/27 < 9.4864, and J at t b = 3/32.
        let (stretch, slope) = (3.0 / 32.0, 3.08_f64);
        assert!(256.0 < 27.0 * (slope * slope), "|φ′| < {slope}");
        let (least, most) = (1.0 - stretch * slope, 1.0 + stretch * slope);
        assert!(least >= 0.711, "J ≥ 0.711");
        assert!(most <= 1.29, "J ≤ 1.29");
        // The energy E of the shear wave at its crest is 5/2 + ½ · 3/2 · (1 + 1/16 + 1/64), and of
        // the simple wave, c⁷/(γ (γ − 1)) + 25/2 · c⁵ (c − 1)² at c = 17/16.
        let shear = 2.5 + 0.75 * (1.0 + 0.0625 + 0.015_625);
        let crest = 1.0625_f64;
        let fifth = crest * crest * crest * crest * crest;
        let simple = fifth * crest * crest / (1.4 * 0.4) + 12.5 * fifth * (0.0625 * 0.0625);
        assert!(shear <= 3.32, "the shear wave's E is at most {shear}");
        assert!(simple <= 2.8, "the simple wave's E is at most {simple}");
        let size = larger(shear, simple * most);
        assert!(size <= 3.62, "|U J| is at most {size}");
        let foot = (0.25 * 4.1 + 1.0) / least + 4.0 + 1.0;
        assert!(foot <= 8.0, "a foot errs by {foot}");
        let edges = 2.0 * foot * size;
        assert!(edges <= 58.0, "the two feet move the integral by {edges}");
        // The slope of E on the simple wave, 12.5 c⁶ + 62.5 c⁴ (c − 1)² + 25 c⁵ (c − 1) in c, by
        // |c′| = |φ′|/16, and that of J, 3/32 · |φ″| ≤ 3/32 · 32.
        let by_sound = 12.5 * fifth * crest
            + 62.5 * (crest * crest * crest * crest) * (0.0625 * 0.0625)
            + 25.0 * fifth * 0.0625;
        let steepest = by_sound * slope / 16.0;
        assert!(steepest <= 4.0, "the slope of E is at most {steepest}");
        let ends = 9.0 * (4.0 * 1.29 + 2.8 * 3.0);
        assert!(ends <= 123.0, "the ends of a piece move the mean by {ends}");
        let kinetic = 12.5 * fifth * (0.0625 * 0.0625) / simple;
        let coefficients = m2_coefficient_roundings(kinetic) * 3.62;
        assert!(coefficients <= 312.0, "the coefficients move the average by {coefficients}");
        let rest = 123.0 + 312.0;
        let average = f64::midpoint(58.0, rest / 4.0);
        let mean = f64::midpoint(58.0, rest);
        assert!(average <= 84.0, "an average errs by {average} N ε");
        assert!(mean <= 247.0, "the mean errs by {mean} ε");
        assert!(mean < EULER_SMOOTH_AVERAGE_ROUNDING, "the bound covers both");
        assert_eq!(EULER_SMOOTH_AVERAGE_ROUNDING.to_bits(), 256.0_f64.to_bits(), "256");
    }

    /// The terms of `EULER_SIMPLE_WAVE_FOOT_ROUNDING` add up as its doc comment derives, in units
    /// of u.
    fn m2_smooth_foot() {
        // Both y and 1 − y err by 1, and y (1 − y) ≤ ¼ rounds; its square is φ/16 ≤ 1/16.
        let parabola = 1.0 + 1.0 + 0.25;
        let bump = 2.0 * 0.25 * parabola + 0.0625;
        assert!(bump <= 1.2, "φ/16 errs by {bump}");
        let speed = 6.0 * (bump + 1.0) + 5.0 / 16.0 + 1.0;
        assert!(speed <= 14.6, "u + c errs by {speed}");
        for form in [4.1, speed] {
            let evaluated = 0.25 * form + 1.0;
            assert!(evaluated <= 5.0, "evaluating ξ + t s errs by {evaluated}");
        }
        let residual = 8.0 * 1.29 + 5.0;
        assert!(residual <= 2.0 * EULER_SIMPLE_WAVE_FOOT_ROUNDING, "a foot misses by {residual}");
        assert_eq!(EULER_SIMPLE_WAVE_FOOT_ROUNDING.to_bits(), 8.0_f64.to_bits(), "8");
    }

    /// The relative error in units of u that the products, the quotients and the mean give the
    /// simple wave's E, of which `kinetic` is the part of the kinetic energy: at most 86.
    fn m2_coefficient_roundings(kinetic: f64) -> f64 {
        assert!(kinetic <= 0.026, "the kinetic energy is at most {kinetic} of E");
        // A product adds the errors of its factors, and one per term.
        let product = |one: f64, other: f64, terms: f64| one + other + terms;
        let parabola = product(0.0, 1.0, 2.0);
        let profile = product(parabola, parabola, 3.0);
        let sound = profile / 7.0 + 1.0;
        let square = product(sound, sound, 5.0);
        let fifth = product(product(square, square, 9.0), sound, 5.0);
        let seventh = product(fifth, square, 9.0);
        // The constant 7/5 errs by u, so by 5/7 of itself, and γ − 1 by 5/2: with 1/γ and its
        // product, and with the quotient by γ − 1.
        let gas = 5.0 / 7.0 + 2.0 + 5.0 / 2.0 + 1.0;
        assert!(gas <= 6.3, "γ adds {gas}");
        let slope = product(parabola, 1.0, 2.0);
        let jacobian = slope * 1.5 + 1.5 + 2.0;
        assert!(jacobian <= 13.0, "J errs by {jacobian}");
        let internal = product(seventh + gas, 0.0, 4.0);
        let velocity = profile + 1.0;
        let momentum = product(product(fifth, 0.0, 4.0), velocity, 5.0);
        let motion = product(momentum, velocity, 5.0) + 2.0;
        assert!(motion - internal <= 7.3, "the kinetic energy errs by {motion}, not {internal}");
        let energy = internal + kinetic * 7.3 + jacobian + 8.0;
        assert!(energy <= 86.0, "E errs by {energy} of itself");
        energy
    }

    /// The first four derivatives in θ of Σ `coefficients[j]` (θ/16)ʲ at θ = 1.
    fn m2_crest_derivatives(coefficients: &[f64]) -> [f64; 4] {
        assert!(coefficients.iter().all(|value| *value >= 0.0), "no coefficient is negative");
        let mut derivatives = [0.0; 4];
        for (order, total) in (1_u32..=4).zip(&mut derivatives) {
            let powers = coefficients.iter().zip(0_u32..).filter(|(_, power)| *power >= order);
            for (coefficient, power) in powers {
                let falling: f64 = (0..order).map(|step| f64::from(power - step)).product();
                let sixteenths: f64 = (0..power).map(|_| 0.0625).product();
                *total += coefficient * falling * sixteenths;
            }
        }
        assert!(derivatives.iter().all(|value| *value > 0.0), "each derivative is positive");
        derivatives
    }

    /// `EULER_SIMPLE_WAVE_QUADRATURE_COEFFICIENT` covers Simpson's term of ρ, ρu and E, and
    /// rounds the largest up by less than 1 %.
    fn m2_smooth_quadrature() {
        let (stretch, slope) = (3.0 / 32.0, 3.0793_f64);
        assert!(256.0 < 27.0 * (slope * slope), "|φ′| ≤ 16√3/9 < 3.0793");
        let jacobian = 1.0 - stretch * slope;
        let square = jacobian * jacobian;
        let (fourth, fifth) = (square * square, square * square * jacobian);
        let theta = [
            slope / jacobian,
            32.0 / (square * jacobian),
            192.0 / fourth + 3.0 * stretch * 1024.0 / fifth,
            384.0 / fifth
                + 10.0 * stretch * 32.0 * 192.0 / (fifth * jacobian)
                + 15.0 * (stretch * stretch) * 32_768.0 / (fifth * square),
        ];
        for (bound, printed) in theta.into_iter().zip([4.33, 89.0, 2332.0, 93_500.0]) {
            assert!(bound <= printed, "a derivative of θ, {bound}, is at most {printed}");
        }
        // The coefficients in powers of c − 1 are those of c⁵, 5 c⁵ (c − 1), and c⁷/0.56 + 25/2 c⁵
        // (c − 1)².
        let density = [1.0, 5.0, 10.0, 10.0, 5.0, 1.0];
        let momentum = [0.0, 5.0, 25.0, 50.0, 50.0, 25.0, 5.0];
        let seventh = [1.0, 7.0, 21.0, 35.0, 35.0, 21.0, 7.0, 1.0];
        let kinetic = [0.0, 0.0, 12.5, 62.5, 125.0, 125.0, 62.5, 12.5];
        let energy: Vec<f64> =
            seventh.iter().zip(kinetic).map(|(own, motion)| own / 0.56 + motion).collect();
        let [first, second, third, last] = theta;
        let bounds = [&density[..], &momentum[..], &energy[..]].map(|coefficients| {
            let [one, two, three, four] = m2_crest_derivatives(coefficients);
            one * last
                + two * (4.0 * first * third + 3.0 * (second * second))
                + 6.0 * three * (first * first) * second
                + four * (first * first) * (first * first)
        });
        let most = bounds.into_iter().fold(0.0, larger) / 180.0;
        let recorded = EULER_SIMPLE_WAVE_QUADRATURE_COEFFICIENT;
        assert_eq!(recorded.to_bits(), 900.0_f64.to_bits(), "900");
        assert!(most <= recorded, "K covers Simpson's term, {most}");
        assert!(1.01 * most >= recorded, "and no more than 1 % beyond it");
    }

    /// The donor-cell control with the flux `F` is within [`ERROR_CEILING_FACTOR`] of the derived
    /// `coefficient` either way on the entropy wave, and twice its dissipation above that factor,
    /// at every N.
    fn m2_smooth_donor_cell<F: EulerSolver>(coefficient: f64) {
        let ratios = |errors: Result<[(u32, f64); 3], String>| {
            let found = errors.unwrap_or_else(|message| panic!("the runs are finite: {message}"));
            found.map(|(cells, error)| error * f64::from(cells) / coefficient)
        };
        let solver = F::SOLVER;
        for ratio in ratios(euler_smooth_errors::<EulerCell<F>>(SmoothWave::Entropy)) {
            assert!(ratio <= ERROR_CEILING_FACTOR, "{solver:?} is under the ceiling: {ratio}");
            assert!(ratio * ERROR_CEILING_FACTOR >= 1.0, "{solver:?} is within 1.5: {ratio}");
        }
        let doubled = euler_smooth_errors::<EulerCell<EulerDoubled<F>>>(SmoothWave::Entropy);
        for ratio in ratios(doubled) {
            assert!(ratio > ERROR_CEILING_FACTOR, "{solver:?}, twice β is over: {ratio}");
            assert!(ratio <= 2.0, "{solver:?}, and at most twice the error: {ratio}");
        }
    }

    // Goal: each measured Euler ceiling is what ADR-20261215-2128 records: 1.5 times the largest
    // error · N² of `reference`'s own control with the row's limiter, Riemann solver and integrator
    // on each smooth wave at N = 64, 128 and 256, rounded up to two decimals, so a change to a
    // control or a constant fails; and the controls are anchored: with Fromm's slope and each flux
    // the entropy wave's error is within a factor 1.5 of Fromm's derived one. Method: re-measure
    // each control, and compare the rounded value bitwise with the one row of the table.
    #[test]
    fn the_euler_measured_ceilings_match_their_controls() {
        let mut differing = Vec::new();
        euler_ceilings::<Minmod, Rk2>(&mut differing);
        euler_ceilings::<Minmod, Rk3>(&mut differing);
        euler_ceilings::<VanLeer, Rk2>(&mut differing);
        euler_ceilings::<VanLeer, Rk3>(&mut differing);
        euler_ceilings::<Central, Rk2>(&mut differing);
        euler_ceilings::<Central, Rk3>(&mut differing);
        assert!(differing.is_empty(), "the recorded ceilings differ:\n{}", differing.join("\n"));
        euler_fromm::<EulerLlf>();
        euler_fromm::<EulerHlle>();
        euler_fromm::<Hllc>();
    }

    /// The largest error · N² of the Euler control `S` on `wave` at N = 64, 128 and 256.
    fn euler_scaled_error<S: EulerScheme>(wave: SmoothWave) -> f64 {
        let errors = euler_smooth_errors::<S>(wave)
            .unwrap_or_else(|message| panic!("the control's runs are finite: {message}"));
        assert!(errors.is_sorted_by(|(_, coarse), (_, fine)| coarse > fine), "the error falls");
        let largest = errors
            .map(|(cells, error)| error * f64::from(cells) * f64::from(cells))
            .into_iter()
            .fold(0.0, larger);
        assert!(largest > 0.0, "the control errs");
        largest
    }

    /// Re-measures the ceilings of PLM with `L` and `I` with each Riemann solver, and adds a line
    /// to `differing` for each that is not the recorded one.
    fn euler_ceilings<L: Slope, I: Stages>(differing: &mut Vec<String>) {
        euler_row_ceilings::<L, I, EulerLlf>(differing);
        euler_row_ceilings::<L, I, EulerHlle>(differing);
        euler_row_ceilings::<L, I, Hllc>(differing);
        assert!(differing.len() <= 54, "18 rows on three waves");
    }

    /// Re-measures the ceilings of PLM with `L`, `I` and `F` on the three waves.
    fn euler_row_ceilings<L: Slope, I: Stages, F: EulerSolver>(differing: &mut Vec<String>) {
        let limiter = L::LIMITER.expect("a row's limiter");
        let (solver, integrator) = (F::SOLVER, I::INTEGRATOR);
        let mut rows = ERROR_CEILINGS_EULER_PLM.iter().filter(|row| {
            row.limiter == limiter && row.solver == solver && row.integrator == integrator
        });
        let row = rows.next().expect("every control has a row");
        assert!(rows.next().is_none(), "{limiter:?}, {solver:?}, {integrator:?} has one row");
        let EulerCeilings { entropy, shear, simple, .. } = *row;
        for (wave, recorded) in SmoothWave::ALL.into_iter().zip([entropy, shear, simple]) {
            let largest = euler_scaled_error::<EulerPlm<L, I, F>>(wave);
            let ceiling = (ERROR_CEILING_FACTOR * largest * 100.0).ceil() / 100.0;
            assert!(ceiling >= ERROR_CEILING_FACTOR * largest, "rounded up");
            let fromm = EULER_ENTROPY_FROMM_ERROR_COEFFICIENT_SSP_RK2;
            assert!(ceiling > fromm, "a limiter's ceiling is above Fromm's leading error");
            if ceiling.to_bits() != recorded.to_bits() {
                differing.push(format!(
                    "{limiter:?} {solver:?} {integrator:?} {wave:?} {largest:.6} {ceiling:.2}"
                ));
            }
        }
    }

    /// The control with Fromm's slope and the flux `F` is within [`ERROR_CEILING_FACTOR`] of
    /// Fromm's derived errors on the entropy wave either way, and SSP-RK2's error is the larger.
    fn euler_fromm<F: EulerSolver>() {
        let second = euler_scaled_error::<EulerPlm<Fromm, Rk2, F>>(SmoothWave::Entropy);
        let third = euler_scaled_error::<EulerPlm<Fromm, Rk3, F>>(SmoothWave::Entropy);
        for (measured, derived) in [
            (second, EULER_ENTROPY_FROMM_ERROR_COEFFICIENT_SSP_RK2),
            (third, EULER_ENTROPY_FROMM_ERROR_COEFFICIENT_SSP_RK3),
        ] {
            assert!(measured <= ERROR_CEILING_FACTOR * derived, "{measured} under 1.5 · {derived}");
            assert!(derived <= ERROR_CEILING_FACTOR * measured, "{measured} over {derived} / 1.5");
        }
        assert!(second > third, "SSP-RK2's time error adds to Fromm's: {second} > {third}");
    }

    /// Asserts that every one of `ratios`, a control's errors over the leading ones derived for
    /// them, is within [`ERROR_CEILING_FACTOR`] of 1 either way.
    fn holds_to_the_derived(ratios: &[f64], name: &str) {
        assert!(!ratios.is_empty(), "{name} has runs");
        for ratio in ratios {
            assert!(*ratio <= ERROR_CEILING_FACTOR, "{name} is under the factor: {ratio}");
            assert!(ratio * ERROR_CEILING_FACTOR >= 1.0, "{name} is not too accurate: {ratio}");
        }
    }

    // Goal: the order-1 ceilings of the shear wave are derived, so an edited value, and a control
    // that has not the error derived for its flux, fail. Method: each coefficient is t β ‖v₀″‖₁ / g
    // rounded to nine decimals, with β from the flux's bounds on the wave's fan; the donor-cell
    // control with each flux is within [`ERROR_CEILING_FACTOR`] of it either way at N = 64, 128 and
    // 256, and with twice β above that factor.
    #[test]
    fn the_shallow_water_order_one_ceilings_match_their_derivation() {
        let (normal, celerity) = (0.5_f64, 1.0_f64);
        let speed = normal + celerity;
        let (lower, upper) = (normal - celerity, speed);
        let hlle = ((upper + lower) * normal - 2.0 * upper * lower) / (upper - lower);
        assert_eq!(hlle.to_bits(), larger(normal, celerity).to_bits(), "HLLE has D = max(u, c)");
        for (dissipation, coefficient) in [
            (speed, SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_LLF),
            (hlle, SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_HLLE),
        ] {
            let diffusion = 0.5 * (dissipation - COURANT_NUMBER * (normal * normal) / speed);
            let derived = 0.25 * diffusion * SMOOTH_CURVATURE_L1_NORM / GRAVITY;
            assert!(
                rounded_to_nine_decimals(coefficient, derived),
                "{coefficient} must be {derived} to nine decimals",
            );
        }
        water_donor_cell::<WaterLlf>(SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_LLF);
        water_donor_cell::<WaterHlle>(SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_HLLE);
    }

    /// The donor-cell control with the flux `F` is held to the derived `coefficient` on the shear
    /// wave, and twice its dissipation is above [`ERROR_CEILING_FACTOR`] times it at every N.
    fn water_donor_cell<F: WaterFlux>(coefficient: f64) {
        assert!(coefficient > 0.0, "donor cell errs");
        let ratios = |errors: Result<[(u32, f64); 3], String>| {
            let found = errors.unwrap_or_else(|message| panic!("the runs are finite: {message}"));
            found.map(|(cells, error)| error * f64::from(cells) / coefficient)
        };
        let own = ratios(water_smooth_errors::<WaterCell<F>>(WaterWave::Shear));
        holds_to_the_derived(&own, &format!("donor cell with {:?}", F::SOLVER));
        let doubled = water_smooth_errors::<WaterCell<WaterDoubled<F>>>(WaterWave::Shear);
        for ratio in ratios(doubled) {
            assert!(ratio > ERROR_CEILING_FACTOR, "{:?}, twice β is over: {ratio}", F::SOLVER);
            assert!(ratio <= 2.0, "{:?}, and at most twice the error: {ratio}", F::SOLVER);
        }
    }

    // Goal: the PLM controls, from which the measured ceilings come, are anchored to theory
    // (ADR-20261215-2128, rule 3): with Fromm's slope their leading error on the shear wave is
    // derived. Method: the two coefficients recomputed to nine decimals; and the error · N² of the
    // control with Fromm's slope, each flux and each integrator, at each of N = 64, 128 and 256,
    // within a factor 1.5 of its coefficient either way, SSP-RK2's the larger, as its time error
    // predicts.
    #[test]
    fn the_shallow_water_fromm_controls_match_their_leading_terms() {
        let courant = COURANT_NUMBER * 0.5 / 1.5;
        let size = 0.25 * 0.5 * SMOOTH_THIRD_DERIVATIVE_L1_NORM / GRAVITY;
        for (recorded, derived) in [
            (
                SHALLOW_WATER_SHEAR_FROMM_ERROR_COEFFICIENT_SSP_RK2,
                size * (1.0 / 12.0 + courant * courant / 6.0),
            ),
            (SHALLOW_WATER_SHEAR_FROMM_ERROR_COEFFICIENT_SSP_RK3, size / 12.0),
        ] {
            let rounded = rounded_to_nine_decimals(recorded, derived);
            assert!(rounded, "{recorded} must be {derived} to nine decimals");
        }
        water_fromm::<WaterLlf>();
        water_fromm::<WaterHlle>();
    }

    /// The controls with Fromm's slope and the flux `F` are held to Fromm's derived errors on the
    /// shear wave.
    fn water_fromm<F: WaterFlux>() {
        let second = water_scaled_errors::<WaterPlm<Fromm, Rk2, F>>(WaterWave::Shear);
        let third = water_scaled_errors::<WaterPlm<Fromm, Rk3, F>>(WaterWave::Shear);
        let ratios = |scaled: [f64; 3], derived: f64| scaled.map(|error| error / derived);
        let name = |order: u32| format!("Fromm with {:?} and SSP-RK{order}", F::SOLVER);
        let two = ratios(second, SHALLOW_WATER_SHEAR_FROMM_ERROR_COEFFICIENT_SSP_RK2);
        let three = ratios(third, SHALLOW_WATER_SHEAR_FROMM_ERROR_COEFFICIENT_SSP_RK3);
        holds_to_the_derived(&two, &name(2));
        holds_to_the_derived(&three, &name(3));
        for (larger_one, smaller_one) in second.into_iter().zip(third) {
            assert!(larger_one > smaller_one, "SSP-RK2's time error adds to Fromm's");
        }
    }

    /// The error · N² of the shallow water control `S` on `wave` at N = 64, 128 and 256.
    fn water_scaled_errors<S: ShallowWaterScheme>(wave: WaterWave) -> [f64; 3] {
        let errors = water_smooth_errors::<S>(wave)
            .unwrap_or_else(|message| panic!("the control's runs are finite: {message}"));
        assert!(errors.is_sorted_by(|(_, coarse), (_, fine)| coarse > fine), "the error falls");
        let scaled = errors.map(|(cells, error)| error * f64::from(cells) * f64::from(cells));
        assert!(scaled.iter().all(|error| *error > 0.0), "the control errs");
        scaled
    }

    // Goal: each measured shallow water ceiling with LLF or HLLE is what ADR-20261215-2128 records
    // (`the_hydrostatic_hllc_ceilings_match_their_controls` holds HLLC's): 1.5 times the
    // largest error · N² of `reference`'s own control with the row's limiter, Riemann solver and
    // integrator on each smooth wave over a flat bed at N = 64, 128 and 256, rounded up to three
    // decimals, so a change to a control or a constant fails. Method: re-measure each control, and
    // compare the rounded value bitwise with the one row of the table.
    #[test]
    fn the_shallow_water_measured_ceilings_match_their_controls() {
        let mut differing = Vec::new();
        water_ceilings::<Minmod, Rk2>(&mut differing);
        water_ceilings::<Minmod, Rk3>(&mut differing);
        water_ceilings::<VanLeer, Rk2>(&mut differing);
        water_ceilings::<VanLeer, Rk3>(&mut differing);
        water_ceilings::<Central, Rk2>(&mut differing);
        water_ceilings::<Central, Rk3>(&mut differing);
        assert!(differing.is_empty(), "the recorded ceilings differ:\n{}", differing.join("\n"));
    }

    /// Re-measures the ceilings of PLM with `L` and `I` with LLF and HLLE, and adds a line to
    /// `differing` for each that is not the recorded one.
    fn water_ceilings<L: Slope, I: Stages>(differing: &mut Vec<String>) {
        water_row_ceilings::<L, I, WaterLlf>(differing);
        water_row_ceilings::<L, I, WaterHlle>(differing);
        assert!(differing.len() <= 24, "12 rows on two waves");
    }

    /// Re-measures the ceilings of PLM with `L`, `I` and `F` on the two waves.
    fn water_row_ceilings<L: Slope, I: Stages, F: WaterFlux>(differing: &mut Vec<String>) {
        let limiter = L::LIMITER.expect("a row's limiter");
        let (solver, integrator) = (F::SOLVER, I::INTEGRATOR);
        let mut rows = ERROR_CEILINGS_SHALLOW_WATER_PLM.iter().filter(|row| {
            row.limiter == limiter && row.solver == solver && row.integrator == integrator
        });
        let row = rows.next().expect("every control has a row");
        assert!(rows.next().is_none(), "{limiter:?}, {solver:?}, {integrator:?} has one row");
        let ShallowWaterCeilings { shear, simple, .. } = *row;
        for (wave, recorded) in WaterWave::OVER_A_FLAT_BED.into_iter().zip([shear, simple]) {
            let scaled = water_scaled_errors::<WaterPlm<L, I, F>>(wave);
            let largest = scaled.into_iter().fold(0.0, larger);
            let ceiling = (ERROR_CEILING_FACTOR * largest * 1000.0).ceil() / 1000.0;
            assert!(ceiling >= ERROR_CEILING_FACTOR * largest, "rounded up");
            let fromm = SHALLOW_WATER_SHEAR_FROMM_ERROR_COEFFICIENT_SSP_RK2;
            assert!(ceiling > fromm, "a limiter's ceiling is above Fromm's leading error");
            if ceiling.to_bits() != recorded.to_bits() {
                differing.push(format!(
                    "{limiter:?} {solver:?} {integrator:?} {wave:?} {largest:.6} {ceiling:.3}"
                ));
            }
        }
    }

    // Goal: the ceilings of the rows with hydrostatic HLLC are what their doc comments say: that of
    // order 1 derived, and those of order 2 1.5 times the largest error · N² of `reference`'s own
    // control on each smooth solution at N = 64, 128 and 256, rounded up to three decimals
    // (ADR-20261215-2128). Method: the derived coefficient is t β ‖v₀″‖₁ / g with D = |u|, and
    // donor cell with HLLC is held to it, as the other fluxes are; the control with Fromm's slope
    // and HLLC is held to the derived errors on the shear wave and on the oblique wave, which
    // anchors the measured ones; and those are re-measured and compared bitwise with the table. The
    // vortex's are compared by `the_vortex_ceilings_match_their_controls`, and on every grid by
    // `every_hydrostatic_hllc_control_passes_the_checks_on_the_vortex` of `crate::multi_axis`. The
    // controls share nothing and each is deterministic, so a thread for
    // each limiter and integrator changes the test's time alone.
    #[test]
    fn the_hydrostatic_hllc_ceilings_match_their_controls() {
        let (normal, speed) = (0.5_f64, 1.5_f64);
        let diffusion = 0.5 * (normal - COURANT_NUMBER * (normal * normal) / speed);
        let derived = 0.25 * diffusion * SMOOTH_CURVATURE_L1_NORM / GRAVITY;
        let recorded = SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_HLLC;
        assert!(rounded_to_nine_decimals(recorded, derived), "{recorded} must be {derived}");
        let of_hlle = SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_HLLE;
        assert!(ERROR_CEILING_FACTOR * recorded < of_hlle, "so HLLE fails HLLC's ceiling");
        water_donor_cell::<WaterHllc>(recorded);
        water_fromm::<WaterHllc>();
        let coefficients = [
            OBLIQUE_FROMM_ERROR_COEFFICIENT_SHALLOW_WATER_SSP_RK2,
            OBLIQUE_FROMM_ERROR_COEFFICIENT_SHALLOW_WATER_SSP_RK3,
        ];
        oblique_fromm::<ShallowWater, 4>(WaterChoice::Row(WaterSolver::Hllc), coefficients);
        let differing: Vec<String> = thread::scope(|scope| {
            let running = [
                scope.spawn(hllc_differs::<Minmod, Rk2>),
                scope.spawn(hllc_differs::<Minmod, Rk3>),
                scope.spawn(hllc_differs::<VanLeer, Rk2>),
                scope.spawn(hllc_differs::<VanLeer, Rk3>),
                scope.spawn(hllc_differs::<Central, Rk2>),
                scope.spawn(hllc_differs::<Central, Rk3>),
            ];
            running
                .into_iter()
                .flat_map(|row| row.join().unwrap_or_else(|failure| resume_unwind(failure)))
                .collect()
        });
        assert!(differing.is_empty(), "the recorded ceilings differ:\n{}", differing.join("\n"));
    }

    /// Re-measures the ceilings of PLM with `L`, `I` and HLLC on the four smooth solutions, and
    /// returns a line for each that is not the recorded one.
    fn hllc_differs<L: Slope, I: Stages>() -> Vec<String> {
        let mut differing = Vec::new();
        water_row_ceilings::<L, I, WaterHllc>(&mut differing);
        bed_row_ceilings::<L, I, WaterHllc>(&mut differing);
        assert!(I::INTEGRATOR.stages() >= 2, "a row of order 2");
        assert!(differing.len() <= 4, "one row on four solutions");
        differing
    }

    // Goal: the bounds that the tests of the smooth shallow water waves' averages compare with have
    // the values that their doc comments derive, so an edited value or count fails. Method: redo
    // the counts from their terms, in units of u, and the quadrature's from the derivatives of θ
    // and of the polynomials in it.
    #[test]
    fn the_shallow_water_smooth_bounds_match_their_derivations() {
        m3_smooth_rounding();
        m3_smooth_moments();
        m3_smooth_foot();
        m3_smooth_quadrature();
    }

    /// The terms of `SHALLOW_WATER_SMOOTH_AVERAGE_ROUNDING` add up as its doc comment derives.
    fn m3_smooth_rounding() {
        let (stretch, slope) = (3.0 / 32.0, 3.08_f64);
        assert!(256.0 < 27.0 * (slope * slope), "|φ′| ≤ 16√3/9 < {slope}");
        let most = 1.0 + stretch * slope;
        assert!(most <= 1.29, "J ≤ 1.29");
        let crest = 1.125_f64;
        let depth = crest * crest / GRAVITY;
        assert!(larger(depth, GRAVITY.recip()) <= 0.13, "h is at most {depth}");
        assert!(depth * 0.25 <= GRAVITY.recip(), "hu is below hv's largest");
        let size = depth * most;
        assert!(size <= 0.167, "|U J| is at most {size}");
        let feet = 2.0 * 8.0 * 0.167;
        assert!(feet <= 2.7, "the two feet move the integral by {feet}");
        let place = 1.0 + 0.5 + 0.125 + 1.0;
        assert!(place <= 3.0, "a node lies {place} off");
        let steepest = 2.0 * crest * (slope / 8.0) / GRAVITY * 1.29 + 0.13 * stretch * 32.0;
        assert!(steepest <= 0.51, "the slope of U J is at most {steepest}");
        // y (1 − y), φ, c, h, u, hu, hv and J.
        let parabola = 0.25 + 0.125;
        let profile = 16.0 * (2.0 * 0.25 * parabola + 0.03125);
        assert!(profile <= 3.5, "φ errs by {profile}");
        let celerity = profile / 8.0 + 1.0;
        let water = (2.0 * crest * celerity + 1.0) / GRAVITY + 0.125;
        assert!(water <= 0.6, "h errs by {water}");
        let normal = profile / 4.0;
        let along = 0.13 * normal + 0.25 * water + 0.032;
        assert!(along <= 0.3, "hu errs by {along}");
        let across = 3.5 / GRAVITY + 0.2;
        assert!(across <= 0.6, "hv errs by {across}");
        let jacobian = 3.0 * (parabola + 0.25 + 0.2) + 1.0;
        assert!(jacobian <= 3.5, "J errs by {jacobian}");
        let value = 0.6 * 1.29 + 0.13 * 3.5 + 0.17;
        assert!(value <= 1.5, "U J errs by {value}");
        let rest = 3.0 * 0.51 + value + (18.0 + 5.0) * 0.167;
        assert!(rest <= 7.0, "all but the feet move an average by {rest}");
        let (average, mean) = (f64::midpoint(2.7, rest / 4.0), f64::midpoint(2.7, rest));
        assert!(average <= 2.3, "an average errs by {average} N ε");
        assert!(mean <= 4.9, "the mean errs by {mean} ε");
        assert!(1.5 * mean <= SHALLOW_WATER_SMOOTH_AVERAGE_ROUNDING, "the bound covers both");
        assert_eq!(SHALLOW_WATER_SMOOTH_AVERAGE_ROUNDING.to_bits(), 8.0_f64.to_bits(), "8");
    }

    /// The rounding of the quadrature rule's means of x²ᵏ is within
    /// `SHALLOW_WATER_SMOOTH_AVERAGE_ROUNDING` as its doc comment derives.
    fn m3_smooth_moments() {
        for half in 0..8_u32 {
            let term = if half == 0 { 1 } else { 3 * half + (half - 1) + 2 };
            assert_eq!(term, 4 * half + 1, "the errors of a term, of itself");
            let mean = f64::from(term + 2 + 1) / f64::from(2 * half + 1);
            assert!(mean <= 4.0, "the mean of x^{} errs by {mean}", 2 * half);
            assert!(0.5 * mean <= SHALLOW_WATER_SMOOTH_AVERAGE_ROUNDING, "the bound covers it");
        }
    }

    /// The terms of `SHALLOW_WATER_SIMPLE_WAVE_FOOT_ROUNDING` add up as its doc comment derives.
    fn m3_smooth_foot() {
        // Both y and 1 − y err by 1, and y (1 − y) ≤ ¼ rounds; c − 1 is twice its square.
        let parabola = 1.0 + 1.0 + 0.25;
        let square = 2.0 * 0.25 * parabola + 0.0625;
        assert!(square <= 1.2, "φ/16 errs by {square}");
        let speed = 3.0 * (2.0 * square + 1.0) + 1.0;
        assert!(speed <= 11.4, "u + c errs by {speed}");
        for form in [4.1, speed] {
            let evaluated = 0.25 * form + 1.0;
            assert!(evaluated <= 5.0, "evaluating ξ + t s errs by {evaluated}");
        }
        let residual = 8.0 * 1.29 + 5.0;
        let bound = SHALLOW_WATER_SIMPLE_WAVE_FOOT_ROUNDING;
        assert!(residual <= 2.0 * bound, "a foot misses by {residual}");
        assert_eq!(bound.to_bits(), 8.0_f64.to_bits(), "8");
    }

    /// `SHALLOW_WATER_SIMPLE_WAVE_QUADRATURE_COEFFICIENT` covers Simpson's term of h and hu, and
    /// rounds the larger up by less than 1 %.
    fn m3_smooth_quadrature() {
        // The bounds of the derivatives of θ that `m2_smooth_quadrature` recomputes, for the same
        // characteristics.
        let [first, second, third, last] = [4.33, 89.0, 2332.0, 93_500.0_f64];
        // The derivatives at θ = 1 of g h = (1 + θ/8)² and of g hu = θ/4 + θ²/16 + θ³/256.
        let depth = [0.25 + 2.0 / 64.0, 2.0 / 64.0, 0.0];
        let momentum = [0.25 + 0.125 + 3.0 / 256.0, 0.125 + 6.0 / 256.0, 6.0 / 256.0];
        let bounds = [depth, momentum].map(|[one, two, three]| {
            let mixed = 4.0 * first * third + 3.0 * (second * second);
            (one * last + two * mixed + 6.0 * three * (first * first) * second) / GRAVITY
        });
        let [of_depth, of_momentum] = bounds;
        assert!(of_depth <= 2889.0, "∂⁴h/∂x⁴ is at most {of_depth}");
        assert!(of_momentum <= 4686.0, "∂⁴(hu)/∂x⁴ is at most {of_momentum}");
        assert!(of_depth < of_momentum, "the larger is hu's");
        let most = of_momentum / 180.0;
        let recorded = SHALLOW_WATER_SIMPLE_WAVE_QUADRATURE_COEFFICIENT;
        assert_eq!(recorded.to_bits(), 26.1_f64.to_bits(), "26.1");
        assert!(most <= recorded, "K covers Simpson's term, {most}");
        assert!(1.01 * most >= recorded, "and no more than 1 % beyond it");
    }

    // Goal: each measured shallow water ceiling with LLF or HLLE over a bed that is not flat is
    // what ADR-20261215-2128 records (`the_hydrostatic_hllc_ceilings_match_their_controls`
    // holds HLLC's): 1.5 times the largest error · N² of `reference`'s own control with
    // the row's limiter, Riemann solver and integrator on the steady flow and on the wave on a
    // slope at N = 64, 128 and 256, rounded up to three decimals, so a change to a control or a
    // constant fails. No leading error is derived for either, so the controls' anchor is
    // Fromm's on the shear wave, which covers the code that they share with it, but not the
    // source. Method: re-measure each control, and compare the rounded value bitwise with the
    // one row of the table.
    #[test]
    fn the_measured_ceilings_over_a_bed_match_their_controls() {
        let mut differing = Vec::new();
        bed_ceilings::<Minmod, Rk2>(&mut differing);
        bed_ceilings::<Minmod, Rk3>(&mut differing);
        bed_ceilings::<VanLeer, Rk2>(&mut differing);
        bed_ceilings::<VanLeer, Rk3>(&mut differing);
        bed_ceilings::<Central, Rk2>(&mut differing);
        bed_ceilings::<Central, Rk3>(&mut differing);
        assert!(differing.is_empty(), "the recorded ceilings differ:\n{}", differing.join("\n"));
    }

    /// Re-measures the ceilings over a bed of PLM with `L` and `I` with LLF and HLLE, and adds a
    /// line to `differing` for each that is not the recorded one.
    fn bed_ceilings<L: Slope, I: Stages>(differing: &mut Vec<String>) {
        assert!(I::INTEGRATOR.stages() >= 2, "a row of order 2");
        bed_row_ceilings::<L, I, WaterLlf>(differing);
        bed_row_ceilings::<L, I, WaterHlle>(differing);
        assert!(differing.len() <= 24, "12 rows on two solutions");
    }

    /// Re-measures the ceilings of PLM with `L`, `I` and `F` on the two solutions over a bed.
    fn bed_row_ceilings<L: Slope, I: Stages, F: WaterFlux>(differing: &mut Vec<String>) {
        let limiter = L::LIMITER.expect("a row's limiter");
        let (solver, integrator) = (F::SOLVER, I::INTEGRATOR);
        let mut rows = ERROR_CEILINGS_SHALLOW_WATER_PLM.iter().filter(|row| {
            row.limiter == limiter && row.solver == solver && row.integrator == integrator
        });
        let row = rows.next().expect("every control has a row");
        assert!(rows.next().is_none(), "{limiter:?}, {solver:?}, {integrator:?} has one row");
        let ShallowWaterCeilings { steady, slope, .. } = *row;
        for (wave, recorded) in WaterWave::OVER_A_BED.into_iter().zip([steady, slope]) {
            let scaled = water_scaled_errors::<WaterPlm<L, I, F>>(wave);
            let largest = scaled.into_iter().fold(0.0, larger);
            let ceiling = (ERROR_CEILING_FACTOR * largest * 1000.0).ceil() / 1000.0;
            assert!(ceiling >= ERROR_CEILING_FACTOR * largest, "rounded up");
            if ceiling.to_bits() != recorded.to_bits() {
                differing.push(format!(
                    "{limiter:?} {solver:?} {integrator:?} {wave:?} {largest:.6} {ceiling:.3}"
                ));
            }
        }
    }

    // Goal: the bounds that the self-tests of the solutions over a bed compare with have the values
    // that their doc comments derive, so an edited value or count fails. Method: redo the counts
    // from their terms, in units of u, and the quadratures' errors from the derivatives of φ and
    // from the bounds in the complex plane; the window's share is the plan's tenth.
    #[test]
    fn the_shallow_water_bed_bounds_match_their_derivations() {
        m3_steady_rounding();
        m3_steady_quadrature();
        m3_slope_balance();
        assert_eq!(SHALLOW_WATER_WINDOW_SHARE.to_bits(), 0.1_f64.to_bits(), "a tenth");
        // hu of the wave on a slope: the simple wave's bound at N = 64, 1.25 times.
        let average = f64::midpoint(1.25 * (2.7 + 7.0 / 64.0), 2.0 * 0.1 / 64.0);
        assert!(average <= 1.8, "an average on the slope errs by {average} N ε");
        assert!(4.0 * average <= SHALLOW_WATER_SMOOTH_AVERAGE_ROUNDING, "the bound covers it");
    }

    /// The terms of `SHALLOW_WATER_STEADY_BERNOULLI_ROUNDING` add up as its doc comment derives.
    fn m3_steady_rounding() {
        let least = 0.75_f64;
        let depth = 0.5 / least + 1.0;
        assert!(depth <= 1.7, "h errs by a share of {depth}");
        let normal = 0.3 / least * (1.0 + depth + 1.0);
        assert!(normal <= 1.5, "u errs by {normal}");
        let kinetic = 0.4 * normal + 0.08;
        assert!(kinetic <= 0.7, "u²/2 errs by {kinetic}");
        let inverse = (2.0 * 0.5 / least + 2.0) / (least * least);
        let bed = 0.045 * inverse + 2.0 * 0.25;
        assert!(bed <= 0.8, "g b errs by {bed}");
        let total = kinetic + (depth + 1.0) + bed + 3.0;
        assert!(total <= 7.3, "the relation errs by {total}");
        let bound = SHALLOW_WATER_STEADY_BERNOULLI_ROUNDING;
        assert!(total <= 2.0 * bound, "the bound covers it");
        assert_eq!(bound.to_bits(), 4.0_f64.to_bits(), "4");
        let missing = 0.045 * (inverse_square(least) - 1.0);
        assert!(missing >= 0.0349, "without the kinetic term the relation misses by {missing}");
    }

    /// 1/m² for the share `share` = m of the steady flow's depth.
    fn inverse_square(share: f64) -> f64 {
        assert!(share >= 0.38, "within the bounds of the steady flow's quadratures, not {share}");
        let inverse = (share * share).recip();
        assert!(inverse.is_finite(), "m is not 0");
        inverse
    }

    /// `SHALLOW_WATER_STEADY_QUADRATURE_COEFFICIENT` covers Simpson's term of the steady flow and
    /// rounds it up by less than 1 %, and the error of the averages' own rule is the one that
    /// `crate::shallow_water::bed` derives, far below their rounding.
    fn m3_steady_quadrature() {
        let least = 0.75_f64;
        let square = inverse_square(least);
        let [first, second, third, last] = [3.08, 32.0, 192.0, 384.0_f64];
        let [one, two, three, four] = [
            0.5 * square / least,
            0.375 * square * square,
            0.375 * square * square / least,
            0.46875 * square * square * square,
        ];
        let mixed = 4.0 * first * third + 3.0 * (second * second);
        let chain = four * (first * first) * (first * first)
            + 6.0 * three * (first * first) * second
            + two * mixed
            + one * last;
        assert!(chain <= 10_015.0, "∂⁴m⁻²/∂x⁴ is at most {chain}");
        let most = (0.045 * chain + 0.25 * last) / GRAVITY / 180.0;
        let recorded = SHALLOW_WATER_STEADY_QUADRATURE_COEFFICIENT;
        assert_eq!(recorded.to_bits(), 0.31_f64.to_bits(), "0.31");
        assert!(most <= recorded, "K covers Simpson's term, {most}");
        assert!(1.01 * most >= recorded, "and no more than 1 % beyond it");
        let reach = 0.625_f64 * 0.625;
        let largest = inverse_square(1.0 - 4.0 * (reach * reach));
        assert!(largest <= 6.6, "|m⁻²| is at most {largest} within ⅛ of a cell's middle");
        let missed = 2.0 * largest * sixteenth_power(0.0625) / (1.0 - 0.0625);
        assert!(missed <= 8.0e-19, "the rule misses the average of m⁻² by {missed}");
        let bed = 0.045 / GRAVITY * missed;
        assert!(bed <= 4.0e-21, "and that of b by {bed}");
        assert!(bed <= 1.0e-3 * f64::EPSILON, "far below the rounding of a run");
    }

    /// The sixteenth power of `value`.
    fn sixteenth_power(value: f64) -> f64 {
        assert!((0.0..1.0).contains(&value), "the share {value} of a radius");
        let power = (0..4).fold(value, |power, _| power * power);
        assert!(power < value, "a share's powers fall");
        power
    }

    /// The terms of `SHALLOW_WATER_SLOPE_BALANCE_ROUNDING` add up as its doc comment derives.
    fn m3_slope_balance() {
        // The slope of φ, the bump of the speed times t ≤ ⅛, and the least J.
        let (steep, stretch) = (3.08_f64, 3.0 / 64.0);
        let least = 1.0 - stretch * steep;
        assert!(least >= 0.855, "J is at least {least}");
        let foot = 8.0 + 2.2 / least + 0.2;
        assert!(foot <= 10.8, "a foot errs by {foot}");
        let profile = steep * foot + 3.5;
        assert!(profile <= 36.8, "φ errs by {profile}");
        let celerity = profile / 8.0 + 1.0;
        assert!(celerity <= 5.61, "c errs by {celerity}");
        let depth = (2.25 * celerity + 1.3) / GRAVITY;
        assert!(depth <= 1.5, "h errs by {depth}");
        let normal = 2.0 * celerity + 0.3 + 1.0;
        assert!(normal <= 12.6, "u errs by {normal}");
        let along = 0.13 * normal + 0.5 * depth + 0.1;
        assert!(along <= 2.6, "hu errs by {along}");
        let flux = 0.5 * along + 0.065 * normal + 1.27 * depth + 0.3;
        assert!(flux <= 4.4, "hu² + ½gh² errs by {flux}");
        let sums = 18.0 * 0.13;
        let sampled = 2.0 * (along + sums) + (flux + sums);
        assert!(sampled <= 16.8, "the means err by {sampled}");
        // The foot is analytic: the least left side on the circle of radius ⅛ round it.
        let radius = 0.125_f64;
        let powers = [radius, radius * radius, radius * radius * radius];
        let bent = powers[1] * (16.0 + 32.0 * radius + 16.0 * powers[1]);
        let margin = radius * least - stretch * bent;
        assert!(margin > 0.092, "the left side is at least {margin}");
        let profile_most = 1.0 + steep * radius + bent;
        let (place, moment) = (1.0 / 12.0, 1.0 / 24.0_f64);
        let later = moment * ((1.0 + 0.375 * profile_most) + 0.25 + moment);
        assert!(place < 0.0834, "x moves it by {place}");
        assert!(later < 0.0805, "t moves it by {later}");
        let crest = 1.0 + profile_most / 8.0;
        let deepest = crest * crest / GRAVITY;
        let fastest = 2.0 * (crest - 1.0) + 2.0 * (0.125 + moment);
        let size = deepest * fastest * fastest + 0.5 * GRAVITY * (deepest * deepest);
        assert!(size <= 0.21, "the flux is at most {size}");
        assert!(larger(deepest, deepest * fastest) <= size, "h and hu are below it");
        let missed = 2.0 * 0.21 * sixteenth_power(3.0 / 32.0) / (1.0 - 3.0 / 32.0);
        assert!(missed <= 2.0e-17, "the rule misses a mean by {missed}");
        let total = sampled + 0.6 + 3.0 * (2.0 * missed / f64::EPSILON);
        assert!(total <= 18.0, "the residual is at most {total}");
        let bound = SHALLOW_WATER_SLOPE_BALANCE_ROUNDING;
        assert!(total <= 2.0 * bound, "the bound covers it");
        assert_eq!(bound.to_bits(), 10.0_f64.to_bits(), "10");
    }

    // Goal: each vortex ceiling is what ADR-20261215-2128 records: 1.5 times the largest error · N²
    // of `reference`'s own unsplit control with the row's limiter, Riemann solver and integrator,
    // rounded up to two decimals for Euler and three for shallow water, so a change to a control or
    // a constant fails. Method: re-measure each control and compare bitwise, on the grids that
    // hold its largest: minmod's on all three, as it is at N = 128, and van Leer's and MC's at
    // N = 32 and 64, as it is at N = 32.
    // `every_vortex_control_passes_every_check_of_its_properties` of `crate::multi_axis`, and for
    // HLLC in shallow water `every_hydrostatic_hllc_control_passes_the_checks_on_the_vortex`,
    // compare those over all three too. Each system has a thread, which changes the test's
    // time alone.
    #[test]
    fn the_vortex_ceilings_match_their_controls() {
        let differing: Vec<String> = thread::scope(|scope| {
            let of_gas = scope.spawn(|| {
                let rows = ERROR_CEILINGS_EULER_PLM.iter();
                rows.filter_map(gas_vortex_differs).collect::<Vec<_>>()
            });
            let rows = ERROR_CEILINGS_SHALLOW_WATER_PLM.iter();
            let water: Vec<_> = rows.filter_map(water_vortex_differs).collect();
            let gas = of_gas.join().unwrap_or_else(|failure| resume_unwind(failure));
            gas.into_iter().chain(water).collect()
        });
        assert!(differing.is_empty(), "the recorded ceilings differ:\n{}", differing.join("\n"));
    }

    /// The row of `system` with `limiter`, `integrator` and the Riemann solver that ends in
    /// `solver`.
    fn plm_row(
        system: System,
        limiter: Limiter,
        integrator: SspRungeKutta,
        solver: &str,
    ) -> &'static Row {
        let method = Method::Plm { limiter, integrator };
        let mut rows = rows_with(solver).iter().filter(|row| {
            let ours = row.properties.system == system && row.properties.method == method;
            ours && row.combination.riemann_solver.ends_with(solver)
        });
        let row = rows.next().expect("every ceiling is a row's");
        assert_eq!(row.properties.formal_order, 2, "{method} is of order 2");
        assert!(rows.next().is_none(), "{method} with {solver} has one row");
        row
    }

    /// What the control of the Euler row of `ceilings` measures on the vortex, if it is not the
    /// recorded ceiling.
    fn gas_vortex_differs(ceilings: &EulerCeilings) -> Option<String> {
        let EulerCeilings { limiter, solver, integrator, vortex, .. } = *ceilings;
        let name = match solver {
            RiemannSolver::Llf => "LLF",
            RiemannSolver::Hlle => "HLLE",
            RiemannSolver::Hllc => "HLLC",
        };
        assert!(vortex > 0.0, "a ceiling is positive");
        let row = plm_row(System::Euler, limiter, integrator, name);
        let plm = Some(Reconstruction { limiter: Some(limiter), integrator });
        let recipe = Recipe { plm, flux: GasChoice::Row(solver), sweep: Sweep::Together };
        let measured = measured_vortex_ceiling::<Euler, 5>(row, recipe, 100.0);
        (measured.to_bits() != vortex.to_bits()).then(|| {
            format!("Euler {limiter:?} {solver:?} {integrator:?}: {vortex}, not {measured}")
        })
    }

    /// What [`gas_vortex_differs`] says, for the shallow water row of `ceilings`.
    fn water_vortex_differs(ceilings: &ShallowWaterCeilings) -> Option<String> {
        let ShallowWaterCeilings { limiter, solver, integrator, vortex, .. } = *ceilings;
        let name = match solver {
            WaterSolver::Llf => "LLF",
            WaterSolver::Hlle => "HLLE",
            WaterSolver::Hllc => "hydrostatic HLLC",
        };
        assert!(vortex > 0.0, "a ceiling is positive");
        let row = plm_row(System::ShallowWater, limiter, integrator, name);
        let plm = Some(Reconstruction { limiter: Some(limiter), integrator });
        let recipe = Recipe { plm, flux: WaterChoice::Row(solver), sweep: Sweep::Together };
        let measured = measured_vortex_ceiling::<ShallowWater, 4>(row, recipe, 1000.0);
        (measured.to_bits() != vortex.to_bits()).then(|| {
            format!("shallow water {limiter:?} {solver:?} {integrator:?}: {vortex}, not {measured}")
        })
    }

    /// The ceiling that the errors on the vortex of the PLM control `recipe` of `row` give, rounded
    /// up to a multiple of 1/`scale`, from the grids that hold its largest error · N²: N = 128 is
    /// left out but for minmod, as every other limiter's is at N = 32.
    fn measured_vortex_ceiling<M, const VARIABLES: usize>(
        row: &Row,
        recipe: Recipe<M::Flux>,
        scale: f64,
    ) -> f64
    where
        M: Fluid<VARIABLES> + Whirl<VARIABLES>,
    {
        let limiter = recipe.plm.and_then(|plm| plm.limiter);
        let measured = if limiter == Some(Limiter::Minmod) {
            let errors = vortex_errors::<M, VARIABLES, 3>(row, recipe, BOX_RESOLUTIONS);
            vortex_ceiling(&errors, scale)
        } else {
            vortex_ceiling(&vortex_errors::<M, VARIABLES, 2>(row, recipe, [32, 64]), scale)
        };
        assert!(limiter.is_some(), "a row of order 2 has a limiter");
        assert!(measured.is_finite(), "the errors are finite");
        measured
    }

    // Goal: the unsplit controls, from which the vortex's ceilings come, are anchored to theory
    // (ADR-20261215-2128, rule 3): with Fromm's slope their leading error on the oblique wave is
    // derived. Method: the four coefficients recomputed to nine decimals; and the error · N² of the
    // control with Fromm's slope, each flux and each integrator, at N = 32 and 64, within a factor
    // 1.5 of its coefficient either way, SSP-RK2's the larger, as its time error predicts.
    #[test]
    fn the_oblique_fromm_controls_match_their_leading_terms() {
        let courant = MULTI_AXIS_COURANT_SHARE * 0.25;
        // The sum of the two velocities, the largest |u| + c, and the amplitude over all variables.
        let gas = [1.5, 2.0, 0.125 * (1.0 + 1.0 + 0.5 + 0.5 * 1.25)];
        let water = [1.0, 1.625, 0.125 * 2.0 / GRAVITY];
        let derived = [gas, water].map(|[speed, fastest, amplitude]| {
            let number = speed * courant / fastest;
            let size = 0.125 * speed * SMOOTH_THIRD_DERIVATIVE_L1_NORM * amplitude;
            [size * (1.0 / 12.0 + number * number / 6.0), size / 12.0]
        });
        let recorded = [
            [
                OBLIQUE_FROMM_ERROR_COEFFICIENT_EULER_SSP_RK2,
                OBLIQUE_FROMM_ERROR_COEFFICIENT_EULER_SSP_RK3,
            ],
            [
                OBLIQUE_FROMM_ERROR_COEFFICIENT_SHALLOW_WATER_SSP_RK2,
                OBLIQUE_FROMM_ERROR_COEFFICIENT_SHALLOW_WATER_SSP_RK3,
            ],
        ];
        for (value, exact) in recorded.iter().flatten().zip(derived.iter().flatten()) {
            let rounded = rounded_to_nine_decimals(*value, *exact);
            assert!(rounded, "{value} must be {exact} to nine decimals");
        }
        for solver in [RiemannSolver::Llf, RiemannSolver::Hlle, RiemannSolver::Hllc] {
            oblique_fromm::<Euler, 5>(GasChoice::Row(solver), recorded[0]);
        }
        for solver in [WaterSolver::Llf, WaterSolver::Hlle] {
            oblique_fromm::<ShallowWater, 4>(WaterChoice::Row(solver), recorded[1]);
        }
    }

    /// The controls of `M` with Fromm's slope and the flux `flux` are held on the oblique wave to
    /// Fromm's derived coefficients, that with SSP-RK2 and that with SSP-RK3.
    fn oblique_fromm<M, const VARIABLES: usize>(flux: M::Flux, coefficients: [f64; 2])
    where
        M: Fluid<VARIABLES> + Oblique,
    {
        let [with_two, with_three] = coefficients;
        assert!(with_two > with_three, "SSP-RK2's time error adds to Fromm's");
        assert!(with_three > 0.0, "Fromm's scheme errs");
        let scaled = [SspRungeKutta::Two, SspRungeKutta::Three].map(|integrator| {
            let plm = Some(Reconstruction { limiter: None, integrator });
            let recipe = Recipe { plm, flux, sweep: Sweep::Together };
            [32, 64].map(|count| {
                let error = oblique_error::<M, VARIABLES>(recipe, CellCount::new(count));
                error * f64::from(count) * f64::from(count)
            })
        });
        for (errors, coefficient) in scaled.iter().zip(coefficients) {
            let ratios = errors.map(|error| error / coefficient);
            holds_to_the_derived(&ratios, &format!("Fromm with {flux:?}"));
        }
        let [second, third] = scaled;
        for (larger_one, smaller_one) in second.into_iter().zip(third) {
            assert!(larger_one > smaller_one, "SSP-RK2's time error adds to Fromm's");
        }
    }

    /// The largest gradient of the flux (E + p)u of Euler's vortex, and its largest value, each
    /// bounded from the largest values of its factors.
    ///
    /// With B = 1 − 4r², ω = 4 and each maximum over r at the root of the derivative:
    ///
    /// - the turning speed 4rB³ is the largest at B = 6/7;
    /// - |∇ρ| = 12rB² is, at B = 4/5;
    /// - |∇p| = 16ρrB⁶ is at most 24rB⁶, the largest at B = 12/13;
    /// - |∇u| and |∇v| are at most 4B³ + 96r²B², the largest at B = 4/5.
    fn vortex_energy_flux_bounds() -> [f64; 2] {
        let at_bump = |bump: f64| 0.5 * square_root(1.0 - bump);
        let cube = |value: f64| value * value * value;
        let turning = 4.0 * at_bump(6.0 / 7.0) * cube(6.0 / 7.0);
        let of_density = 12.0 * at_bump(0.8) * 0.64;
        let of_pressure = 24.0 * at_bump(12.0 / 13.0) * cube(12.0 / 13.0) * cube(12.0 / 13.0);
        let of_velocity = 4.0 * cube(0.8) + 96.0 * at_bump(0.8) * at_bump(0.8) * 0.64;
        let (along, across) = (1.0 + turning, 0.5 + turning);
        let speed = square_root(1.25) + turning;
        // (E + p)u = 7/2 pu + ½ρu(u² + v²), with ρ ≤ 3/2 and p ≤ 1.
        let internal = 3.5 * (of_pressure * along + of_velocity);
        let denser = 0.5 * of_density * along * speed * speed;
        let turned = speed * speed * of_velocity + 2.0 * along * (along + across) * of_velocity;
        let steepest = internal + denser + 0.75 * turned;
        let highest = (3.5 + 0.75 * speed * speed) * along;
        assert!(turning < 0.5, "the vortex turns slower than its drift along y");
        assert!(steepest > highest, "the flux changes over less than the vortex's width");
        [steepest, highest]
    }

    // Goal: the bounds of the averages of the vortex and of the oblique waves have the values that
    // their doc comments derive, so an edited value or count fails. Method: redo the counts from
    // their terms, in units of u, and the quadrature's from the size of the fluxes at complex
    // places.
    #[test]
    fn the_vortex_and_oblique_bounds_match_their_derivations() {
        assert_eq!(VORTEX_QUADRATURE_SHARE.to_bits(), 1.0e-3_f64.to_bits(), "a thousandth");
        assert_eq!(VORTEX_PLANE_SHARE.to_bits(), 1.0e-3_f64.to_bits(), "a thousandth");
        // |B| within ¼ of a place inside the circle, along x, and in time at the drift (1, ½).
        let along_x = 1.0 + 4.0 * (0.25 + 0.25 + 0.0625);
        let in_time = 1.0 + 4.0 * (0.25 + 0.25 * square_root(1.25) + 1.25 * 0.0625);
        let bump = larger(along_x, in_time);
        assert!(bump <= 3.5, "|B| is at most {bump}");
        let cube = 3.5 * 3.5 * 3.5_f64;
        let seventh = cube * cube * 3.5;
        let pressure = 1.0 + 2.0 * (seventh / 7.0 + seventh * cube / 20.0);
        let (density, velocity) = (1.0 + 0.5 * cube, 1.0 + 4.0 * 0.75 * cube);
        let energy = 2.5 * pressure + density * velocity * velocity;
        let largest = (energy + pressure) * velocity;
        assert!(largest <= 1.0e8, "no variable and no flux passes {largest:e}");
        let missed = 2.0e8 * sixteenth_power(1.0 / 32.0) / (1.0 - 1.0 / 32.0);
        assert!(12.0 * missed <= 3.0e-15, "the rule misses two directions of six means");
        let [steepest, highest] = vortex_energy_flux_bounds();
        assert!(steepest <= 71.0, "the gradient of (E + p)u is at most {steepest}");
        assert!(highest <= 8.8, "(E + p)u is at most {highest}");
        let rounding = 6.0 * (2.0 * 4.0 * 71.0 + (20.0 + 4.0 + 2.0) * 8.8);
        assert!(rounding <= 6.0 * 800.0, "the means round by {rounding} u");
        let total = 0.5 * rounding + 3.0e-15 / f64::EPSILON;
        let bound = VORTEX_BALANCE_ROUNDING / f64::EPSILON;
        assert!(total <= bound, "the bound covers {total}");
        assert!(bound <= 2.0 * 2400.0, "and is the next power of 2");
        assert_eq!(bound.to_bits(), 4096.0_f64.to_bits(), "4096");
        // The roundings of B₆ and of B₇ by Horner's rule, each partial value with its largest size.
        let plane_roundings = sum_compensated([3.0, 2.0, 2.5, 0.5, 2.5, 0.5, 0.5, 0.1]);
        let space_roundings = sum_compensated([3.5, 2.5, 3.5, 1.0, 3.5, 1.2, 1.2, 0.2, 0.2]);
        assert!(plane_roundings <= 12.0, "B₆ errs by {plane_roundings} u");
        assert!(space_roundings <= 17.0, "B₇ errs by {space_roundings} u");
        let plane = 4.0 * (8.0 / 15.0 * plane_roundings + 0.1);
        let space = 8.0 * (8.0 / 105.0 * space_roundings + 0.1);
        let most = 0.5 * larger(plane, space) + 1.0;
        assert!(most <= OBLIQUE_AVERAGE_ROUNDING, "the averages err by {most} N^d ε");
        assert_eq!(OBLIQUE_AVERAGE_ROUNDING.to_bits(), 16.0_f64.to_bits(), "16");
    }
}
