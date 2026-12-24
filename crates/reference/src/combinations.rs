//! The table of the combinations that the configuration can select (ADR-0042, point 1).
//!
//! Every selectable combination is verified. Each has one row here that names it and declares
//! its [`Properties`], and the checks follow from those (`crate::checks`). The implementer names
//! the combination; `reference`, which a code owner reviews, decides what it claims. A lookup of
//! a combination with no row fails with an `ERROR` line, so a new combination cannot be wired in
//! without a row.

use core::fmt;

use crate::contract::{Boundary, Limiter, Method, Properties, SspRungeKutta, System};

/// The name of a combination: one choice of each component, as the implementer names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Combination<'name> {
    /// The equation system, such as `advection`.
    pub system: &'name str,
    /// The reconstruction of face states from cell averages, such as `donor cell`.
    pub reconstruction: &'name str,
    /// The Riemann solver, which turns two face states into one flux, such as `LLF`.
    pub riemann_solver: &'name str,
    /// The time integrator, such as `forward Euler`.
    pub integrator: &'name str,
    /// The coordinates of the mesh, such as `Cartesian`.
    pub coordinates: &'name str,
    /// The boundary conditions of the run, such as `periodic`.
    pub boundaries: &'name str,
}

impl fmt::Display for Combination<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { system, reconstruction, riemann_solver, integrator, coordinates, boundaries } =
            self;
        write!(
            f,
            "{system} / {reconstruction} / {riemann_solver} / {integrator} / {coordinates} / \
             {boundaries}",
        )
    }
}

/// One row of the table: a supported combination and what it claims.
#[derive(Clone, Copy, Debug)]
pub struct Row {
    /// The combination the row is for.
    pub combination: Combination<'static>,
    /// What the combination claims, from which its checks follow.
    pub properties: Properties,
    /// The Courant number ν up to which the row's doc comment proves every claim of the row, in
    /// (0, 1]: the largest the solver may step the combination at. ν is Δt |a| / Δx
    /// for linear advection and Δt max |ū| / Δx for Burgers' equation, with max |ū| over the
    /// state each step starts from.
    pub courant_limit: f64,
}

/// The supported combinations, one row each. M0's row comes first, then M0b's, then M1's.
///
/// M0 has one (`M0_ROW`). M0b (`docs/exec-plans/active/m0b-higher-order/plan.md`, open
/// question 2, option (b)) adds thirteen: donor cell with HLLE under forward Euler
/// (`DONOR_CELL_HLLE_ROW`), and PLM with each of the minmod, van Leer and MC limiters, with
/// LLF or HLLE, under SSP-RK2 or SSP-RK3 (`plm`). It has no PLM row under forward Euler, which
/// is second order in space and first order in time, and no donor-cell row under an SSP
/// Runge–Kutta integrator, which is first order in space with a multi-stage integrator. M1
/// (`docs/exec-plans/active/m1-burgers/plan.md`, decision 1) adds twenty-one for Burgers'
/// equation, paired as M0b's are, with the exact Riemann solver beside LLF and HLLE: donor cell
/// under forward Euler with each of the three (`burgers_donor_cell`), and PLM with each
/// limiter and each of the three under SSP-RK2 or SSP-RK3 (`burgers_plm`).
pub const TABLE: [Row; 35] = [
    M0_ROW,
    DONOR_CELL_HLLE_ROW,
    plm(Limiter::Minmod, "LLF", SspRungeKutta::Two),
    plm(Limiter::Minmod, "LLF", SspRungeKutta::Three),
    plm(Limiter::Minmod, "HLLE", SspRungeKutta::Two),
    plm(Limiter::Minmod, "HLLE", SspRungeKutta::Three),
    plm(Limiter::VanLeer, "LLF", SspRungeKutta::Two),
    plm(Limiter::VanLeer, "LLF", SspRungeKutta::Three),
    plm(Limiter::VanLeer, "HLLE", SspRungeKutta::Two),
    plm(Limiter::VanLeer, "HLLE", SspRungeKutta::Three),
    plm(Limiter::MonotonizedCentral, "LLF", SspRungeKutta::Two),
    plm(Limiter::MonotonizedCentral, "LLF", SspRungeKutta::Three),
    plm(Limiter::MonotonizedCentral, "HLLE", SspRungeKutta::Two),
    plm(Limiter::MonotonizedCentral, "HLLE", SspRungeKutta::Three),
    BURGERS_DONOR_CELL_LLF_ROW,
    BURGERS_DONOR_CELL_HLLE_ROW,
    BURGERS_DONOR_CELL_EXACT_ROW,
    burgers_plm(Limiter::Minmod, "LLF", SspRungeKutta::Two),
    burgers_plm(Limiter::Minmod, "LLF", SspRungeKutta::Three),
    burgers_plm(Limiter::Minmod, "HLLE", SspRungeKutta::Two),
    burgers_plm(Limiter::Minmod, "HLLE", SspRungeKutta::Three),
    burgers_plm(Limiter::Minmod, "exact", SspRungeKutta::Two),
    burgers_plm(Limiter::Minmod, "exact", SspRungeKutta::Three),
    burgers_plm(Limiter::VanLeer, "LLF", SspRungeKutta::Two),
    burgers_plm(Limiter::VanLeer, "LLF", SspRungeKutta::Three),
    burgers_plm(Limiter::VanLeer, "HLLE", SspRungeKutta::Two),
    burgers_plm(Limiter::VanLeer, "HLLE", SspRungeKutta::Three),
    burgers_plm(Limiter::VanLeer, "exact", SspRungeKutta::Two),
    burgers_plm(Limiter::VanLeer, "exact", SspRungeKutta::Three),
    burgers_plm(Limiter::MonotonizedCentral, "LLF", SspRungeKutta::Two),
    burgers_plm(Limiter::MonotonizedCentral, "LLF", SspRungeKutta::Three),
    burgers_plm(Limiter::MonotonizedCentral, "HLLE", SspRungeKutta::Two),
    burgers_plm(Limiter::MonotonizedCentral, "HLLE", SspRungeKutta::Three),
    burgers_plm(Limiter::MonotonizedCentral, "exact", SspRungeKutta::Two),
    burgers_plm(Limiter::MonotonizedCentral, "exact", SspRungeKutta::Three),
];

/// M0's row (`docs/exec-plans/active/m0-advection/plan.md`, `reference-suite`): linear advection
/// with donor-cell reconstruction, the LLF flux and forward Euler on a Cartesian mesh with
/// periodic boundaries.
///
/// It is first order: donor cell with the upwind flux is upwind, whose modified equation has
/// the leading error term `D u_xx` with D = |a| Δx (1 − ν)/2, O(Δx) (FVM §8.6). It is monotone
/// for ν ≤ 1: each new average is the convex combination (1 − ν) ūᵢ + ν ūᵢ₋₁ for a > 0
/// (FVM §4.4). So it is TVD too (Harten 1983): in Harten's incremental form its coefficients are
/// ν and 0, in [0, 1]. Its method, donor cell with forward Euler, gives it the derived error
/// ceiling of order 1, 1.5 t D ‖u₀″‖₁. Its Courant limit is 1.
const M0_ROW: Row = Row {
    combination: Combination {
        system: "advection",
        reconstruction: "donor cell",
        riemann_solver: "LLF",
        integrator: "forward Euler",
        coordinates: "Cartesian",
        boundaries: "periodic",
    },
    properties: Properties {
        system: System::Advection,
        formal_order: 1,
        monotone: true,
        tvd: true,
        method: Method::DonorCellForwardEuler,
        boundaries: &[Boundary::Periodic],
    },
    courant_limit: 1.0,
};

/// Donor cell with the HLLE flux and forward Euler, on a Cartesian mesh with periodic
/// boundaries.
///
/// HLLE (Einfeldt 1988; Toro §10.3) uses b⁺ = max(upper, 0) and b⁻ = min(lower, 0) of the
/// wave-speed bounds. For linear advection both bounds are a·n, so one of b⁺ and b⁻ is 0 and
/// b⁺ b⁻ = 0. The flux `(b⁺ f(U_L) − b⁻ f(U_R) + b⁺ b⁻ (U_R − U_L)) / (b⁺ − b⁻)` is then the
/// flux of the left state for a·n > 0 and of the right state for a·n < 0: the upwind flux, as
/// LLF's is. So in exact arithmetic the scheme is M0's upwind scheme, and its claims are
/// [`M0_ROW`]'s, derived there: first order, monotone and TVD for ν ≤ 1. Its method is donor
/// cell with forward Euler, so its margins and its error ceiling are M0's too. The margins
/// cover HLLE's roundings: for a > 0, b⁺ = a and b⁻ = 0 are exact, the terms with b⁻ are an
/// exact 0, and what is left rounds three times (`f(U_L) = a u_L`, its product with b⁺, and
/// the quotient by b⁺ − b⁻ = a), so it errs by at most 3u |a| M, with M = max |ū|. That is below
/// the j = 5 roundings of the LLF flux that `crate::thresholds::OVERSHOOT_CONSTANT` counts, and a <
/// 0 is the mirror case.
const DONOR_CELL_HLLE_ROW: Row =
    Row { combination: Combination { riemann_solver: "HLLE", ..M0_ROW.combination }, ..M0_ROW };

/// The row of PLM with `limiter` and the `riemann_solver` flux, advanced by `integrator`, on a
/// Cartesian mesh with periodic boundaries. The reconstruction is named `PLM minmod`,
/// `PLM van Leer` or `PLM MC`, and the integrator `SSP-RK2` or `SSP-RK3`.
///
/// - **Formal order 2.** Away from the extrema of smooth data each limiter's slope is u′ Δx +
///   O(Δx²), and PLM with such a slope is second order in space (van Leer 1979; FVM §6.8–6.12).
///   SSP-RK2 and SSP-RK3 are second and third order in time (Shu and Osher 1988), and the step is
///   Δt = ν Δx / |a|, so the scheme is second order. MC and van Leer clip the slope only near the
///   extrema, and their rows may fall short of 2 by δ = 0.1 on the finest pair. Minmod's slope is
///   one of the one-sided differences over the whole profile, and its observed order approaches 2
///   slowly, so its rows may fall short by δ = 0.2 (ADR-20261215-2128, rule 6).
/// - **Not monotone.** A monotone scheme is at most first order (Harten, Hyman and Lax 1976).
/// - **TVD for ν ≤ ½.** Each limiter lies in Sweby's TVD region, 0 ≤ φ(r) ≤ 2 and 0 ≤ φ(r)/r ≤ 2
///   (Sweby 1984), so the incremental coefficient of Harten's lemma of one forward-Euler step lies
///   in [0, 2ν], and the step is TVD for ν ≤ ½ (Harten 1983). SSP-RK2 and SSP-RK3 are convex
///   combinations of forward-Euler steps, with SSP coefficient 1, so they keep that bound at the
///   same ν (Gottlieb and Shu 1998). The references run at ν = `crate::thresholds::COURANT_NUMBER`
///   = 0.45, below ½, the row's Courant limit.
/// - **The flux does not enter.** For linear advection LLF and HLLE are both the upwind flux in
///   exact arithmetic ([`DONOR_CELL_HLLE_ROW`]), so a limiter and an integrator claim the same with
///   either.
///
/// Its method is PLM with `limiter` and `integrator`, which picks its margins, its order
/// shortfall and its error ceiling of order 2, one per limiter and integrator, measured as
/// ADR-20261215-2128 allows (`crate::thresholds::ERROR_CEILING_PLM_MINMOD_SSP_RK2` and its
/// neighbours).
const fn plm(limiter: Limiter, riemann_solver: &'static str, integrator: SspRungeKutta) -> Row {
    assert!(
        matches!(riemann_solver.as_bytes(), b"LLF" | b"HLLE"),
        "a PLM row's Riemann solver is LLF or HLLE, the two that are upwind for advection",
    );
    let method = Method::Plm { limiter, integrator };
    let properties =
        Properties { formal_order: 2, monotone: false, tvd: true, method, ..M0_ROW.properties };
    assert!(
        !properties.monotone || properties.formal_order == 1,
        "a monotone scheme is at most first order (Harten, Hyman and Lax 1976)",
    );
    let combination = Combination { riemann_solver, ..M0_ROW.combination };
    Row { combination: plm_combination(combination, method), properties, courant_limit: 0.5 }
}

/// The donor-cell `combination` with PLM's `method` in its place: the reconstruction named
/// `PLM minmod`, `PLM van Leer` or `PLM MC`, and the integrator `SSP-RK2` or `SSP-RK3`.
const fn plm_combination(
    combination: Combination<'static>,
    method: Method,
) -> Combination<'static> {
    assert!(
        matches!(combination.reconstruction.as_bytes(), b"donor cell"),
        "PLM takes the place of a first-order row's donor cell",
    );
    assert!(
        matches!(combination.integrator.as_bytes(), b"forward Euler"),
        "and an SSP integrator that of its forward Euler",
    );
    let Method::Plm { limiter, integrator: ssp } = method else {
        panic!("a PLM row's method is PLM");
    };
    let reconstruction = match limiter {
        Limiter::Minmod => "PLM minmod",
        Limiter::VanLeer => "PLM van Leer",
        Limiter::MonotonizedCentral => "PLM MC",
    };
    let integrator = match ssp {
        SspRungeKutta::Two => "SSP-RK2",
        SspRungeKutta::Three => "SSP-RK3",
    };
    Combination { reconstruction, integrator, ..combination }
}

/// The row of Burgers' equation ∂u/∂t + ∂(½u²)/∂x = 0 with donor cell, the `riemann_solver`
/// flux and forward Euler, on a Cartesian mesh with periodic boundaries, whose claims hold for
/// ν ≤ `courant_limit`, which each row derives for its flux.
///
/// A step is ūᵢ′ = H(ūᵢ₋₁, ūᵢ, ūᵢ₊₁) = ūᵢ − λ (F(ūᵢ, ūᵢ₊₁) − F(ūᵢ₋₁, ūᵢ)) with f(u) = ½u²,
/// λ = Δt / Δx = ν / M and M the max |ū| of the step's state, so every argument of F lies in
/// [−M, M]. Each of the three fluxes is consistent, F(u, u) = f(u), Lipschitz, non-decreasing in
/// its first argument and non-increasing in its second, and invariant under the mirror image
/// F(a, b) = F(−b, −a), which maps a solution u(x, t) to −u(1 − x, t).
///
/// - **Formal order 1.** Where the data have one sign, as on the smooth profile, HLLE and the exact
///   flux are the upwind flux and LLF's speed is |u| + O(Δx), so the scheme is upwind to leading
///   order, whose modified equation has the error term Δx ∂x(β(u) `u_x`), O(Δx), with β(u) = ½(|u|
///   − ν u²/M) (FVM §8.6; `crate::thresholds::BURGERS_ORDER_ONE_ERROR_COEFFICIENT` derives its L1
///   norm).
/// - **Monotone for ν ≤ `courant_limit`,** and so TVD (Harten 1983), within the range of its
///   initial data, and satisfying a discrete entropy inequality (Crandall and Majda 1980). H is
///   non-decreasing in ūᵢ₋₁ and ūᵢ₊₁ by the monotonicity of F, and in ūᵢ exactly when 1 − λ
///   (∂₁F(ūᵢ, ūᵢ₊₁) − ∂₂F(ūᵢ₋₁, ūᵢ)) ≥ 0, with difference quotients across F's kinks. So the scheme
///   is monotone for ν ≤ M / S, with S the supremum of ∂₁F(u, b) − ∂₂F(a, u) over a, u and b in
///   [−M, M]; above it H decreases in ūᵢ at the states that attain S.
///
/// Its method is donor cell with forward Euler, which picks the Burgers margins and the derived
/// error ceiling of order 1. The Burgers runs step at
/// ν = `crate::thresholds::BURGERS_COURANT_NUMBER` = 3/10, below every row's limit.
const fn burgers_donor_cell(riemann_solver: &'static str, courant_limit: f64) -> Row {
    assert!(
        matches!(riemann_solver.as_bytes(), b"LLF" | b"HLLE" | b"exact"),
        "a Burgers row's Riemann solver is LLF, HLLE or exact",
    );
    assert!(courant_limit > 0.0, "a scheme steps forward at some ν");
    assert!(courant_limit <= 1.0, "no donor-cell row is monotone above ν = 1");
    Row {
        combination: burgers_combination(riemann_solver),
        properties: Properties { system: System::Burgers, ..M0_ROW.properties },
        courant_limit,
    }
}

/// The name of Burgers' equation with donor cell, the `riemann_solver` flux and forward Euler.
const fn burgers_combination(riemann_solver: &'static str) -> Combination<'static> {
    Combination { system: "Burgers", riemann_solver, ..M0_ROW.combination }
}

/// Burgers' equation with donor cell, LLF and forward Euler ([`burgers_donor_cell`]): monotone
/// for ν ≤ ⅓.
///
/// LLF's flux is F(a, b) = ½ (f(a) + f(b)) − ½ s (b − a) with s = max(|a|, |b|). Where |a| > |b|
/// and a > 0, ∂₁F = (3a − b)/2, and where |b| > |a| and b < 0, −∂₂F = (3|b| + a)/2. Elsewhere each
/// is at most ½ (|a| + |b|) ≤ M. At a middle state u > 0 both neighbours below u in size give
/// ∂₁F(u, b) − ∂₂F(a, u) = (3u − b)/2 + ½ (u − a), which tends to 3u as a and b tend to −u, and
/// the other cases give at most 2M. u < 0 is the mirror image. So S = 3M, near u = M with both
/// neighbours near −M, and the row is monotone for ν ≤ ⅓, a bound that the scheme reaches: at
/// ν > ⅓ a cell near M between two neighbours near −M has ∂H/∂ūᵢ near 1 − 3ν < 0.
const BURGERS_DONOR_CELL_LLF_ROW: Row = burgers_donor_cell("LLF", 1.0 / 3.0);

/// Burgers' equation with donor cell, HLLE and forward Euler ([`burgers_donor_cell`]):
/// monotone for ν ≤ ½.
///
/// HLLE's flux, with b⁻ = min(0, a, b) and b⁺ = max(0, a, b), is
/// (b⁺ f(a) − b⁻ f(b) + b⁺ b⁻ (b − a)) / (b⁺ − b⁻): f(a) where a, b ≥ 0, f(b) where a, b ≤ 0,
/// ½ ab at a transonic rarefaction a < 0 < b, and ½ (a² − ab + b²) at a shock b < 0 < a. So ∂₁F
/// is a, 0, ½ b and a + ½ |b| in those four cases, and −∂₂F is 0, |b|, ½ |a| and ½ a + |b|. At a
/// middle state u > 0, ∂₁F(u, b) ≤ u + ½ |b| and −∂₂F(a, u) ≤ ½ |a|, which sum to at most 2M,
/// at u = M with both neighbours at −M. u < 0 is the mirror image. So S = 2M, and the row is
/// monotone for ν ≤ ½, which those states reach: there ∂H/∂ūᵢ = 1 − 2ν.
const BURGERS_DONOR_CELL_HLLE_ROW: Row = burgers_donor_cell("HLLE", 0.5);

/// Burgers' equation with donor cell, the exact Riemann solver and forward Euler
/// ([`burgers_donor_cell`]): Godunov's method, monotone for ν ≤ 1.
///
/// For the convex f with its minimum at 0, the flux of the exact Riemann solution at the face
/// is F(a, b) = max(f(max(a, 0)), f(min(b, 0))) (Godunov's method, FVM §12.1). ∂₁F is max(a, 0)
/// or 0, and −∂₂F is max(−b, 0) or 0, so at a middle state u, ∂₁F(u, b) − ∂₂F(a, u) ≤
/// max(u, 0) + max(−u, 0) = |u| ≤ M. So S = M, and the row is monotone for ν ≤ 1, which a cell
/// at M among positive neighbours reaches: there ∂H/∂ūᵢ = 1 − ν.
const BURGERS_DONOR_CELL_EXACT_ROW: Row = burgers_donor_cell("exact", 1.0);

/// The row of Burgers' equation with PLM with `limiter`, the `riemann_solver` flux (`LLF`,
/// `HLLE` or `exact`) and `integrator`, on a Cartesian mesh with periodic boundaries, named as
/// [`plm`] names advection's. Its Courant limit is ⅓ with LLF and ½ with HLLE or the exact
/// solver, derived below with the notation of [`burgers_donor_cell`].
///
/// A forward-Euler stage is ūᵢ′ = ūᵢ − λ (F(pⱼ₊₁, qⱼ₊₁) − F(pⱼ, qⱼ)), with face j cell i's left
/// face, face j + 1 its right one, pⱼ the left and qⱼ the right state at face j, so that
/// qⱼ = ūᵢ − ½ σᵢ and pⱼ₊₁ = ūᵢ + ½ σᵢ are cell i's own. With Δ⁻ = ūᵢ − ūᵢ₋₁ and
/// Δ⁺ = ūᵢ₊₁ − ūᵢ, each limiter's slope σᵢ is 0 unless Δ⁻ and Δ⁺ have one sign, has their sign,
/// and has (S1) |σᵢ| ≤ 2 min(|Δ⁻|, |Δ⁺|), Sweby's region (Sweby 1984), and (S2)
/// |σᵢ| ≤ ½ |Δ⁻ + Δ⁺|: minmod's min(|Δ⁻|, |Δ⁺|), van Leer's harmonic mean and MC's
/// min(2 |Δ⁻|, 2 |Δ⁺|, ½ |Δ⁻ + Δ⁺|) all do. By (S1) each face state lies between its cell's
/// average and the neighbour's across the face, so in [−M, M], and by (S2) |σᵢ| ≤ M.
///
/// - **Formal order 2,** as [`plm`] derives for advection: away from the extrema of smooth data the
///   slopes are u′ Δx + O(Δx²), the face states differ by O(Δx²), and each flux is consistent and
///   Lipschitz; SSP-RK2 and SSP-RK3 are second and third order in time. The order shortfalls are
///   [`plm`]'s, per limiter, and the measured ceilings are per limiter, solver and integrator
///   (`crate::thresholds::ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK2` and its neighbours).
/// - **Not monotone,** being above first order (Harten, Hyman and Lax 1976).
/// - **TVD for ν ≤ M / (2L),** with L a bound on the flux's difference quotients. Splitting the
///   flux difference at F(pⱼ₊₁, qⱼ) gives Harten's incremental form ūᵢ′ = ūᵢ + Cⱼ₊₁ Δ⁺ − Dⱼ Δ⁻,
///   with Cⱼ₊₁ = −λ ℓ₂ ρ⁺ and Dⱼ = λ ℓ₁ ρ⁻. Here ℓ₁ ≥ 0 is the difference quotient of F(·, qⱼ)
///   between pⱼ and pⱼ₊₁, ℓ₂ ≤ 0 that of F(pⱼ₊₁, ·) between qⱼ and qⱼ₊₁, ρ⁻ = (pⱼ₊₁ − pⱼ)/Δ⁻ and ρ⁺
///   = (qⱼ₊₁ − qⱼ)/Δ⁺. By (S1) both ρ lie in [0, 2], and at each face the ρ⁺ of the cell on its
///   left and the ρ⁻ of the cell on its right sum to 2. So the two coefficients of a face sum to at
///   most 2λL, and Harten's lemma (Harten 1983) makes the stage TVD for 2λL ≤ 1.
///   - The exact flux's derivatives are at most M in size: L = M, TVD for ν ≤ ½.
///   - HLLE's and LLF's exceed M only in ∂₁F(a, q) at a > 0 > q (HLLE: a + ½ |q|) and at a > |q|
///     (LLF: a + ½ (a − q)), and in ∂₂F at the mirror image, so take ℓ₁. Where Δ⁻ > 0, a lies in
///     [pⱼ, pⱼ₊₁] and q = qⱼ, so a − q ≤ pⱼ₊₁ − qⱼ = σᵢ ≤ M: ℓ₁ ≤ M for HLLE, since a + ½ |q| ≤ a −
///     q, and ℓ₁ ≤ M + ½ M = 3/2 M for LLF. Where Δ⁻ < 0, σᵢ ≤ 0 puts pⱼ₊₁ ≤ qⱼ: ∂₁F ≤ M for a ≤
///     qⱼ, and over [qⱼ, pⱼ], where pⱼ > qⱼ, its average (F(pⱼ, qⱼ) − f(qⱼ)) / (pⱼ − qⱼ) is ¼ (pⱼ +
///     qⱼ) + ½ max(|pⱼ|, |qⱼ|) ≤ M for LLF and ½ pⱼ ≤ M for HLLE at qⱼ < 0 < pⱼ (elsewhere HLLE's
///     ∂₁F is at most M), so ℓ₁ ≤ M.
///   - So L = M for HLLE, TVD for ν ≤ ½, and L = 3/2 M for LLF, TVD for ν ≤ ⅓. LLF's ⅓ is what this
///     bound proves; it is not shown to be sharp.
/// - **Within the range of the step's averages for ν ≤ ½,** with each flux: the maximum principle,
///   which the TVD claim also selects (`crate::checks::select`). Since ūᵢ = ½ (qⱼ + pⱼ₊₁), the
///   stage is the mean of H₂(qⱼ, pⱼ₊₁, qⱼ₊₁) and H₂(pⱼ, qⱼ, pⱼ₊₁), with H₂(a, u, c) = u − 2λ (F(u,
///   c) − F(a, u)), whose two terms in F(qⱼ, pⱼ₊₁) cancel. H₂ is non-decreasing in a and c, and no
///   face state exceeds the largest average m, so each term is at most H₂(m, u, m) for its own u ≤
///   m, which is at most m:
///   - LLF: u + 2λ s (m − u) ≤ m with s = max(|u|, |m|), for 2λs ≤ 1;
///   - HLLE: u + λ (m − u) |m + u| ≤ m where u and m have one sign, and u + λ (m − u)² ≤ m at u < 0
///     < m, for λ (|u| + |m|) ≤ 1;
///   - exact: as HLLE where u and m have one sign, and u + λ max(u², m²) ≤ m at u < 0 ≤ m, for λ
///     max(|u|, m) ≤ 1;
///
///   all of which hold for 2λM ≤ 1, ν ≤ ½. The least average is the mirror image.
///
/// Each stage starts from states within [−M, M], so λ = ν / M keeps every bound, and SSP-RK2
/// and SSP-RK3 are convex combinations of forward-Euler stages, with SSP coefficient 1, so a step
/// keeps both claims at the same ν (Gottlieb and Shu 1998). The row's Courant limit is the lesser
/// of the two limits: ⅓ for LLF and ½ for HLLE and the exact solver. The Burgers runs step at
/// ν = `crate::thresholds::BURGERS_COURANT_NUMBER` = 3/10, below both.
const fn burgers_plm(
    limiter: Limiter,
    riemann_solver: &'static str,
    integrator: SspRungeKutta,
) -> Row {
    assert!(
        matches!(riemann_solver.as_bytes(), b"LLF" | b"HLLE" | b"exact"),
        "a Burgers PLM row's Riemann solver is LLF, HLLE or exact",
    );
    let courant_limit = if matches!(riemann_solver.as_bytes(), b"LLF") { 1.0 / 3.0 } else { 0.5 };
    let method = Method::Plm { limiter, integrator };
    let properties = Properties {
        system: System::Burgers,
        formal_order: 2,
        monotone: false,
        method,
        ..M0_ROW.properties
    };
    assert!(properties.tvd, "every Burgers PLM row is TVD for ν ≤ its limit");
    assert!(
        !properties.monotone || properties.formal_order == 1,
        "a monotone scheme is at most first order (Harten, Hyman and Lax 1976)",
    );
    let combination = plm_combination(burgers_combination(riemann_solver), method);
    Row { combination, properties, courant_limit }
}

/// A combination that has no row in [`TABLE`]. Its `Display` is the `ERROR` line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MissingRow<'name> {
    /// The combination that was looked up.
    pub combination: Combination<'name>,
}

impl fmt::Display for MissingRow<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "ERROR combinations: `{}` has no row in the table of combinations; reference decides \
             what a combination claims, so add its row to crates/reference/src/combinations.rs \
             for a code owner to review (ADR-0042, point 1)",
            self.combination,
        )
    }
}

/// The properties that the row of `combination` declares, or the missing row.
///
/// # Errors
///
/// [`MissingRow`] if [`TABLE`] has no row for `combination`, compared field by field.
pub fn lookup<'name>(combination: &Combination<'name>) -> Result<Properties, MissingRow<'name>> {
    assert!(!combination.system.is_empty(), "a combination names its system");
    let mut found: Option<Properties> = None;
    for row in &TABLE {
        if row.combination == *combination {
            assert!(found.is_none(), "the table has at most one row for {combination}");
            found = Some(row.properties);
        }
    }
    found.ok_or(MissingRow { combination: *combination })
}

#[cfg(test)]
mod tests {
    use super::{Combination, Row, TABLE, lookup};
    use crate::checks::{Check, select};
    use crate::contract::{Boundary, Limiter, Method, SspRungeKutta, System};
    use crate::thresholds::{BURGERS_COURANT_NUMBER, COURANT_NUMBER};

    /// The M0 combination, as the plan names it.
    const M0_COMBINATION: Combination<'static> = Combination {
        system: "advection",
        reconstruction: "donor cell",
        riemann_solver: "LLF",
        integrator: "forward Euler",
        coordinates: "Cartesian",
        boundaries: "periodic",
    };

    /// The names of M0b's limited reconstructions, each with its limiter, as the plan fixes them.
    const PLM_LIMITERS: [(&str, Limiter); 3] = [
        ("PLM minmod", Limiter::Minmod),
        ("PLM van Leer", Limiter::VanLeer),
        ("PLM MC", Limiter::MonotonizedCentral),
    ];

    /// The names of M0b's integrators, each with its SSP Runge–Kutta method.
    const SSP_INTEGRATORS: [(&str, SspRungeKutta); 2] =
        [("SSP-RK2", SspRungeKutta::Two), ("SSP-RK3", SspRungeKutta::Three)];

    /// The Riemann solvers of M0 and M0b.
    const RIEMANN_SOLVERS: [&str; 2] = ["LLF", "HLLE"];

    /// M1's combination of donor cell, LLF and forward Euler for Burgers' equation, as the plan
    /// names it: M0's with the system `Burgers`.
    const BURGERS_COMBINATION: Combination<'static> =
        Combination { system: "Burgers", ..M0_COMBINATION };

    /// M1's Riemann solvers for Burgers' equation, each with the Courant limit of its donor-cell
    /// row, as the rows derive them.
    const BURGERS_DONOR_CELL_LIMITS: [(&str, f64); 3] =
        [("LLF", 1.0 / 3.0), ("HLLE", 0.5), ("exact", 1.0)];

    /// M1's Riemann solvers for Burgers' equation, each with the Courant limit of its PLM rows,
    /// as the rows derive them.
    const BURGERS_PLM_LIMITS: [(&str, f64); 3] =
        [("LLF", 1.0 / 3.0), ("HLLE", 0.5), ("exact", 0.5)];

    /// The one row of `combination`, whose properties [`lookup`] returns.
    fn row_of(combination: &Combination<'_>) -> Row {
        let mut rows = TABLE.iter().filter(|row| row.combination == *combination);
        let row = *rows.next().expect("the combination has a row");
        assert!(rows.next().is_none(), "{combination} has one row");
        let properties = lookup(combination).expect("a combination with a row is found");
        assert_eq!(properties, row.properties, "{combination}: lookup returns its row's claims");
        row
    }

    // Goal: a combination the table does not know fails with a greppable `ERROR` line that
    // names it, so an implementer cannot wire in a combination whose claims reference has not
    // decided. Method: look up PLM minmod under forward Euler (a component with a row, in a
    // combination that open question 2 leaves out), and the M0 combination with each other
    // field changed alone: the integrator to SSP-RK2, which M0b gives no donor-cell row, and
    // the Riemann solver to HLLC, which no row names.
    #[test]
    fn a_combination_without_a_row_fails() {
        let plm = Combination { reconstruction: "PLM minmod", ..M0_COMBINATION };
        let missing = lookup(&plm).expect_err("PLM under forward Euler has no row");
        let line = missing.to_string();
        assert!(line.starts_with("ERROR "), "the failure is an ERROR line: {line}");
        assert!(
            line.contains("advection / PLM minmod / LLF / forward Euler"),
            "the line names the combination: {line}",
        );
        assert!(!line.contains('\n'), "the failure is one line: {line}");
        let variants = [
            Combination { system: "Euler", ..M0_COMBINATION },
            Combination { riemann_solver: "HLLC", ..M0_COMBINATION },
            Combination { integrator: "SSP-RK2", ..M0_COMBINATION },
            Combination { coordinates: "cylindrical", ..M0_COMBINATION },
            Combination { boundaries: "reflecting", ..M0_COMBINATION },
        ];
        for variant in variants {
            assert!(lookup(&variant).is_err(), "{variant} has no row");
        }
    }

    // Goal: the M0 row claims what the plan says: formal order 1, monotone, TVD, periodic
    // boundaries, so the checks it selects are the ones the plan derives. Method: look the M0
    // combination up and compare its properties; it is the table's first row, which the tests
    // of `crate::checks` and `crate::advection` take as M0's.
    #[test]
    fn the_m0_row_declares_order_one_monotone_periodic() {
        assert_eq!(TABLE[0].combination, M0_COMBINATION, "M0's row comes first");
        let properties = lookup(&M0_COMBINATION).expect("the M0 combination has a row");
        assert_eq!(properties.formal_order, 1, "donor cell with LLF is first order");
        assert!(properties.monotone, "upwind is monotone for ν ≤ 1");
        assert!(properties.tvd, "upwind is TVD for ν ≤ 1, as a monotone scheme");
        assert_eq!(properties.method, Method::DonorCellForwardEuler, "donor cell, forward Euler");
        assert_eq!(properties.boundaries, [Boundary::Periodic], "M0 has periodic boundaries only");
    }

    // Goal: each PLM row claims what the plan derives: formal order 2, not monotone, TVD,
    // periodic, with the method of its own limiter and integrator, which picks its ceiling; and
    // `select` accepts the claim and runs both TVD checks on it. Method: look up every PLM
    // reconstruction with every Riemann solver and SSP integrator, by the names the plan fixes.
    #[test]
    fn the_plm_rows_declare_order_two_and_tvd() {
        let mut rows = 0_u32;
        for (reconstruction, limiter) in PLM_LIMITERS {
            for riemann_solver in RIEMANN_SOLVERS {
                rows += assert_plm_rows(reconstruction, limiter, riemann_solver);
            }
        }
        assert_eq!(rows, 12, "three limiters, two Riemann solvers and two integrators");
    }

    /// Asserts the claims of the rows of `reconstruction` with `limiter` and `riemann_solver`,
    /// under each SSP integrator, and returns how many rows it checked.
    fn assert_plm_rows(reconstruction: &str, limiter: Limiter, riemann_solver: &str) -> u32 {
        let mut rows = 0_u32;
        for (integrator, ssp) in SSP_INTEGRATORS {
            let combination =
                Combination { reconstruction, riemann_solver, integrator, ..M0_COMBINATION };
            let properties = lookup(&combination).expect("every PLM combination has a row");
            assert_eq!(properties.formal_order, 2, "{combination} is second order");
            assert!(!properties.monotone, "{combination} is above first order");
            assert!(properties.tvd, "{combination} is TVD for ν ≤ ½");
            let method = Method::Plm { limiter, integrator: ssp };
            assert_eq!(properties.method, method, "{combination} names its own method");
            assert_eq!(properties.boundaries, [Boundary::Periodic], "{combination}");
            let checks = select(&properties);
            assert!(checks.contains(&Check::TotalVariation { method }), "{combination}");
            assert!(checks.contains(&Check::MaximumPrinciple { method }), "{combination}");
            rows += 1;
        }
        rows
    }

    // Goal: donor cell with HLLE and forward Euler claims what M0's row claims, since HLLE is
    // the upwind flux for linear advection: order 1, monotone, TVD, periodic. Method: look it up
    // and compare its properties with M0's, field by field.
    #[test]
    fn the_hlle_forward_euler_row_declares_order_one_monotone() {
        let hlle = Combination { riemann_solver: "HLLE", ..M0_COMBINATION };
        let properties = lookup(&hlle).expect("donor cell with HLLE has a row");
        assert_eq!(properties.formal_order, 1, "donor cell with HLLE is first order");
        assert!(properties.monotone, "it is upwind, monotone for ν ≤ 1");
        assert!(properties.tvd, "a monotone scheme is TVD");
        assert_eq!(properties.method, Method::DonorCellForwardEuler, "donor cell, forward Euler");
        assert_eq!(properties.boundaries, [Boundary::Periodic], "periodic boundaries only");
        let m0_properties = lookup(&M0_COMBINATION).expect("the M0 combination has a row");
        assert_eq!(properties, m0_properties, "HLLE claims what LLF claims for linear advection");
    }

    // Goal: every component that M0b adds appears in a row under the name the plan fixes, and
    // the table's advection rows are the fourteen combinations of open question 2's option (b)
    // and no others. Method: count the advection rows that use each name, check that every one
    // is distinct, and that none pairs a PLM reconstruction with forward Euler or donor cell
    // with an SSP integrator.
    #[test]
    fn every_m0b_component_has_a_row() {
        let advection = || TABLE.iter().filter(|row| row.combination.system == "advection");
        assert_eq!(advection().count(), 14, "M0's row, donor cell with HLLE and twelve PLM rows");
        let uses = |name: &str| {
            advection()
                .filter(|row| {
                    let Combination { reconstruction, riemann_solver, integrator, .. } =
                        row.combination;
                    [reconstruction, riemann_solver, integrator].contains(&name)
                })
                .count()
        };
        for (name, _) in PLM_LIMITERS {
            assert_eq!(uses(name), 4, "{name}: two Riemann solvers times two integrators");
        }
        assert_eq!(uses("HLLE"), 7, "HLLE: six PLM rows and donor cell");
        for (name, _) in SSP_INTEGRATORS {
            assert_eq!(uses(name), 6, "{name}: three limiters times two Riemann solvers");
        }
        for (position, row) in advection().enumerate() {
            let combination = row.combination;
            let distinct = advection().take(position).all(|other| other.combination != combination);
            assert!(distinct, "{combination} has one row");
            let donor_cell = combination.reconstruction == "donor cell";
            let forward_euler = combination.integrator == "forward Euler";
            assert_eq!(donor_cell, forward_euler, "{combination}: option (b) pairs them");
            // The name holds by `advection`'s filter, which picks the rows by it; the claimed
            // system, which the filter does not read, is what the second assertion checks.
            assert_eq!(combination.system, "advection", "{combination}: M0b advects only");
            assert_eq!(row.properties.system, System::Advection, "{combination}: and claims so");
        }
    }

    // Goal: each Burgers donor-cell row claims what its doc comment derives: Burgers' equation,
    // formal order 1, monotone and TVD, periodic, donor cell with forward Euler, and the Courant
    // limit of its flux, ⅓ for LLF, ½ for HLLE and 1 for the exact solver; and `select` accepts
    // the claims and runs the entropy check and both TVD checks on them. Method: look up donor
    // cell under forward Euler with each Riemann solver, by the names the plan fixes.
    #[test]
    fn the_burgers_donor_cell_rows_declare_order_one() {
        for (riemann_solver, limit) in BURGERS_DONOR_CELL_LIMITS {
            let combination = Combination { riemann_solver, ..BURGERS_COMBINATION };
            let row = row_of(&combination);
            let properties = row.properties;
            assert_eq!(properties.system, System::Burgers, "{combination} is Burgers' equation");
            assert_eq!(properties.formal_order, 1, "{combination} is first order");
            assert!(properties.monotone, "{combination} is monotone for ν ≤ {limit}");
            assert!(properties.tvd, "{combination} is TVD, as a monotone scheme");
            let method = Method::DonorCellForwardEuler;
            assert_eq!(properties.method, method, "{combination}: donor cell, forward Euler");
            assert_eq!(properties.boundaries, [Boundary::Periodic], "{combination}");
            let declared = row.courant_limit;
            assert_eq!(declared.to_bits(), limit.to_bits(), "{combination}: ν ≤ {limit}");
            let checks = select(&properties);
            assert!(checks.contains(&Check::EntropyDecay { method }), "{combination}");
            assert!(checks.contains(&Check::TotalVariation { method }), "{combination}");
            assert!(checks.contains(&Check::MaximumPrinciple { method }), "{combination}");
        }
    }

    // Goal: each Burgers PLM row claims what its doc comment derives: Burgers' equation, formal
    // order 2, not monotone, TVD, periodic, the method of its own limiter and integrator, and the
    // Courant limit of its flux, ⅓ for LLF and ½ for HLLE and the exact solver; and `select`
    // runs both TVD checks on it and no entropy check. Method: look up every PLM reconstruction
    // with every Burgers Riemann solver and SSP integrator, by the names the plan fixes.
    #[test]
    fn the_burgers_plm_rows_declare_order_two_and_tvd() {
        let mut rows = 0_u32;
        for (reconstruction, limiter) in PLM_LIMITERS {
            for (riemann_solver, limit) in BURGERS_PLM_LIMITS {
                rows += assert_burgers_plm_rows(reconstruction, limiter, riemann_solver, limit);
            }
        }
        assert_eq!(rows, 18, "three limiters, three Riemann solvers and two integrators");
    }

    /// Asserts the claims of the Burgers rows of `reconstruction` with `limiter` and
    /// `riemann_solver`, whose Courant limit is `limit`, under each SSP integrator, and returns
    /// how many rows it checked.
    fn assert_burgers_plm_rows(
        reconstruction: &str,
        limiter: Limiter,
        riemann_solver: &str,
        limit: f64,
    ) -> u32 {
        let mut rows = 0_u32;
        for (integrator, ssp) in SSP_INTEGRATORS {
            let combination =
                Combination { reconstruction, riemann_solver, integrator, ..BURGERS_COMBINATION };
            let row = row_of(&combination);
            let properties = row.properties;
            assert_eq!(properties.system, System::Burgers, "{combination} is Burgers' equation");
            assert_eq!(properties.formal_order, 2, "{combination} is second order");
            assert!(!properties.monotone, "{combination} is above first order");
            assert!(properties.tvd, "{combination} is TVD for ν ≤ {limit}");
            let method = Method::Plm { limiter, integrator: ssp };
            assert_eq!(properties.method, method, "{combination} names its own method");
            assert_eq!(properties.boundaries, [Boundary::Periodic], "{combination}");
            let declared = row.courant_limit;
            assert_eq!(declared.to_bits(), limit.to_bits(), "{combination}: ν ≤ {limit}");
            let checks = select(&properties);
            assert!(checks.contains(&Check::TotalVariation { method }), "{combination}");
            assert!(checks.contains(&Check::MaximumPrinciple { method }), "{combination}");
            assert!(!checks.contains(&Check::EntropyDecay { method }), "{combination}");
            rows += 1;
        }
        rows
    }

    // Goal: every component of M1's Burgers rows appears in a row under the name the plan
    // fixes, and the table's Burgers rows are decision 1's twenty-one combinations and no
    // others: donor cell under forward Euler and PLM with each limiter under SSP-RK2 or SSP-RK3,
    // each with LLF, HLLE and the exact solver. Method: count the Burgers rows that use each
    // name, check that every row of the table is distinct, and that no Burgers row pairs donor
    // cell with an SSP integrator or PLM with forward Euler.
    #[test]
    fn every_m1_component_has_a_row() {
        let burgers = || TABLE.iter().filter(|row| row.combination.system == "Burgers");
        assert_eq!(burgers().count(), 21, "three donor-cell rows and eighteen PLM rows");
        assert_eq!(TABLE.len(), 35, "M0b's fourteen advection rows and M1's twenty-one");
        let uses = |name: &str| {
            burgers()
                .filter(|row| {
                    let Combination { reconstruction, riemann_solver, integrator, .. } =
                        row.combination;
                    [reconstruction, riemann_solver, integrator].contains(&name)
                })
                .count()
        };
        assert_eq!(uses("donor cell"), 3, "donor cell: one row per Riemann solver");
        assert_eq!(uses("forward Euler"), 3, "forward Euler: the donor-cell rows");
        for (name, _) in PLM_LIMITERS {
            assert_eq!(uses(name), 6, "{name}: three Riemann solvers times two integrators");
        }
        for (name, _) in BURGERS_DONOR_CELL_LIMITS {
            assert_eq!(uses(name), 7, "{name}: six PLM rows and donor cell");
        }
        for (name, _) in SSP_INTEGRATORS {
            assert_eq!(uses(name), 9, "{name}: three limiters times three Riemann solvers");
        }
        for (position, row) in TABLE.iter().enumerate() {
            let combination = row.combination;
            let distinct =
                TABLE.iter().take(position).all(|other| other.combination != combination);
            assert!(distinct, "{combination} has one row");
        }
        for row in burgers() {
            let combination = row.combination;
            let donor_cell = combination.reconstruction == "donor cell";
            let forward_euler = combination.integrator == "forward Euler";
            assert_eq!(donor_cell, forward_euler, "{combination}: donor cell, forward Euler");
            assert_eq!(row.properties.system, System::Burgers, "{combination}: Burgers' row");
            assert_eq!(combination.coordinates, "Cartesian", "{combination}: Cartesian");
            assert_eq!(combination.boundaries, "periodic", "{combination}: periodic");
        }
    }

    // Goal: every row's Courant limit lies in (0, 1], and the reference runs of its system step
    // below it, so the checks test each claim where the row makes it: advection at
    // `COURANT_NUMBER`, below M0b's limits, 1 for donor cell and ½ for PLM, and Burgers'
    // equation at `BURGERS_COURANT_NUMBER`, below every Burgers row's. Method: compare each
    // row's limit with the runs' ν of its system, and each advection row's with its method's.
    #[test]
    fn every_row_keeps_its_claims_at_the_runs_courant_number() {
        for row in &TABLE {
            let combination = row.combination;
            let limit = row.courant_limit;
            assert!(limit > 0.0, "{combination} steps forward at ν = {limit}");
            assert!(limit <= 1.0, "{combination}: no row claims beyond ν = 1");
            let runs = match row.properties.system {
                System::Advection | System::Euler => COURANT_NUMBER,
                System::Burgers => BURGERS_COURANT_NUMBER,
            };
            assert!(runs < limit, "{combination}: the runs' ν = {runs} is below {limit}");
            if row.properties.system == System::Advection {
                let expected: f64 = match row.properties.method {
                    Method::DonorCellForwardEuler => 1.0,
                    Method::Plm { .. } => 0.5,
                };
                assert_eq!(limit.to_bits(), expected.to_bits(), "{combination}: M0b's limit");
            }
        }
    }
}
