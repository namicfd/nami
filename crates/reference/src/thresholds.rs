//! Every test tolerance, as a documented constant (ADR-0007, ADR-0042).
//!
//! Tolerances live here and nowhere else. Each constant's doc comment derives its value from
//! theory or cites its source, and never takes it from the output of the code under test.
//! ADR-20261215-2128 allows two exceptions: the order-2 error ceilings `ERROR_CEILING_PLM_*`,
//! which have no derivation and are measured from `reference`'s own independent PLM control,
//! and minmod's order shortfall [`ORDER_SHORTFALL_MINMOD`], which is set from minmod's
//! measured ratios. The tests below pin each value, recompute the derivations that have one
//! and re-measure the measured ones. The values serve the reference runs of milestones M0
//! (ADR-0035) and M0b, and M0's plan's "How the references plug in": linear advection on
//! [0, 1) with N cells, Δx = 1/N, speed |a| = 1 of either sign, the smooth profile
//! u₀(x) = 16 x² (1 − x)² and square pulses. The `*_BURGERS*` margins and
//! [`STEP_RULE_ROUNDING`] serve M1's runs of Burgers' equation ∂u/∂t + ∂(½u²)/∂x = 0 on the
//! same grid, whose time step ν Δx / max |ū| follows the state (the M1 plan, Checks). The
//! conservation and overshoot margins bound the range of each of the three Burgers fluxes, LLF,
//! HLLE and the exact solver, and the overshoot margins count the roundings of each and keep the
//! largest, so none of them depends on the flux a row uses.
//!
//! Notation: ε is `f64::EPSILON` (2⁻⁵²) and u = ε/2 is the unit round-off, the largest relative
//! error of one rounding. ν is the Courant number, t the end time. FVM is R. J. `LeVeque`'s
//! *Finite Volume Methods for Hyperbolic Problems* (Cambridge University Press, 2002).
//!
//! `reference` uses arithmetic only, with neither `libm` nor `kernels::math`, so the irrational
//! values the checks need are constants here too, each correctly rounded and tested with
//! integer or plain floating-point arithmetic.

/// The Courant number ν of the reference runs: Δt = ν Δx / |a|.
///
/// ν = 0.45 = 9/20 is below 1, where upwind with forward Euler is stable and monotone
/// (FVM §4.4), and is not 1, where upwind is an exact shift whose observed order and error
/// collapse to zero. With |a| = 1 the step count t |a| / (ν Δx) = 20 t N / 9 is 5N/9 at
/// t = 1/4 and 2N/3 at t = 3/10, never an integer for N a power of two. So a scheme that never
/// shortens its last step overshoots the end time and fails, where ν = ½ would give the whole
/// step count N/2 at t = 1/4 and let it pass there.
pub const COURANT_NUMBER: f64 = 0.45;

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
/// It has two more uses. It is the margin of the measured order-2 ceilings
/// `ERROR_CEILING_PLM_*` over their control's largest error, and the tolerance on either side
/// within which the self-tests hold the Fromm control to [`FROMM_ERROR_COEFFICIENT_SSP_RK2`]
/// and [`FROMM_ERROR_COEFFICIENT_SSP_RK3`].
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
/// Derived like [`OVERSHOOT_CONSTANT`], at the reference runs' [`COURANT_NUMBER`]. In exact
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
/// check needs, is the row's own claim (the M1 plan, Courant limits). The computed average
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
/// Derived like [`OVERSHOOT_CONSTANT_PLM_STAGE`], for a row whose stage, in exact arithmetic, is
/// a convex combination of each average and its neighbours at the row's Courant number, as its
/// TVD claim says. Each row derives that limit for its flux (the M1 plan, Courant limits), and
/// it may come out below M0b's ½ for PLM. The count is taken at ν = ½ and grows with ν, so it
/// holds at any limit up to ½. What one stage adds, in units of u M:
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
/// flux (½ + 10). That is 17.5 at ν = ½ (16 at [`COURANT_NUMBER`]). 18 allows one rounding more
/// in each flux (w = 62: 18), not two (w = 64: 18.5).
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

const _: () = assert!(COURANT_NUMBER < 1.0, "upwind at ν = 1 is an exact shift (COURANT_NUMBER)");
const _: () = assert!(ORDER_SHORTFALL < 1.0, "a first-order scheme must still have to converge");
const _: () = assert!(ERROR_RATIO_FIRST_ORDER < 2.0, "2^(1 − δ) must be below first order's 2");
const _: () = assert!(ERROR_CEILING_FACTOR > 1.0, "the leading error term must pass the ceiling");
const _: () = assert!(ERROR_CEILING_FACTOR < 2.0, "twice the diffusion must fail the ceiling");
const _: () = assert!(MOVED_CORRECTLY_RATIO < 1.0, "a no-op scheme, at ratio 1, must fail");
const _: () = assert!(ERROR_RATIO_FIRST_ORDER > 1.0, "2^(1 − δ) must be above zeroth order's 1");

#[cfg(test)]
mod tests {
    use std::cmp::Ordering;

    use super::{
        CONSERVATION_CONSTANT, CONSERVATION_CONSTANT_BURGERS,
        CONSERVATION_CONSTANT_BURGERS_PLM_STAGE, CONSERVATION_CONSTANT_PLM_STAGE, COURANT_NUMBER,
        ERROR_CEILING_FACTOR, ERROR_CEILING_PLM_MC_SSP_RK2, ERROR_CEILING_PLM_MC_SSP_RK3,
        ERROR_CEILING_PLM_MINMOD_SSP_RK2, ERROR_CEILING_PLM_MINMOD_SSP_RK3,
        ERROR_CEILING_PLM_VAN_LEER_SSP_RK2, ERROR_CEILING_PLM_VAN_LEER_SSP_RK3,
        ERROR_RATIO_FIRST_ORDER, ERROR_RATIO_MINMOD_RESIDUAL_TOLERANCE,
        ERROR_RATIO_RESIDUAL_TOLERANCE, ERROR_RATIO_SECOND_ORDER, ERROR_RATIO_SECOND_ORDER_MINMOD,
        ERROR_RATIO_SECOND_ORDER_RESIDUAL_TOLERANCE, EXACT_AVERAGE_ROUNDING,
        FROMM_ERROR_COEFFICIENT_SSP_RK2, FROMM_ERROR_COEFFICIENT_SSP_RK3,
        MOVED_CORRECTLY_CEILING_COEFFICIENT, MOVED_CORRECTLY_RATIO, ORDER_SHORTFALL,
        ORDER_SHORTFALL_MINMOD, OVERSHOOT_CONSTANT, OVERSHOOT_CONSTANT_BURGERS,
        OVERSHOOT_CONSTANT_BURGERS_PLM_STAGE, OVERSHOOT_CONSTANT_PLM_STAGE,
        SMOOTH_CURVATURE_L1_NORM, SMOOTH_THIRD_DERIVATIVE_L1_NORM, STEP_COUNT_ROUNDING,
        STEP_RULE_ROUNDING,
    };
    use crate::advection::{RESOLUTIONS_ORDER_TWO, smooth_errors};
    use crate::checks::contracts::STEP_LIMIT;
    use crate::checks::plm::{Central, Fromm, Minmod, Plm, Rk2, Rk3, Slope, Stages, VanLeer};
    use crate::checks::{Check, SPEEDS};

    /// Every threshold with its name, for the checks that apply to all of them. Every `pub const`
    /// of this file belongs in this list.
    const THRESHOLDS: [(&str, f64); 33] = [
        ("COURANT_NUMBER", COURANT_NUMBER),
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
        // One donor-cell step at the reference runs' ν: (1 + 2(k + j)ν)/2.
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
        assert!(stage_bound(60.0, COURANT_NUMBER) < stage, "at the reference runs' ν");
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
        let (step, end_time) = (COURANT_NUMBER / (128.0 * 2.0), 0.25);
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
}
