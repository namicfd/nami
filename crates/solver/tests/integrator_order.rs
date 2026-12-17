//! The order of accuracy of every time integrator in `kernels::integrator::TABLES`.
//!
//! The test lives in `solver`, not beside the tables in `kernels`, so that its order threshold
//! comes from `reference::thresholds`, the one file of test thresholds (ADR-0007, point 4):
//! `kernels` may depend on nothing but `base` and `libm`, its tests included (ADR-0038,
//! `xtask/tests/crate_graph.rs`), and `solver` dev-depends on `reference`.

use core::f64::consts::E;

use kernels::integrator::{Stage, TABLES, Table, combine_registers};
use reference::thresholds::{ERROR_RATIO_FIRST_ORDER, ERROR_RATIO_SECOND_ORDER};

/// The least error that the order test accepts, 10⁻⁹, so that round-off cannot spoil a ratio.
///
/// Every value a step of these tables computes has magnitude at most 1: 0 < u ≤ 1, and the
/// weights are non-negative. A stage rounds at most 11 times, each by at most 2⁻⁵³ ≈ 1.1·10⁻¹⁶,
/// and both problems damp earlier errors, so 128 steps of at most three stages add at most
/// 128 · 3 · 11 · 2⁻⁵³ ≈ 4.7·10⁻¹³. The exact values are off by under 10⁻¹⁶. Above 10⁻⁹ that
/// is under 5·10⁻⁴ of each error, which moves an observed order by under 0.002, far inside the
/// shortfall δ = 0.1.
const ROUND_OFF_THRESHOLD: f64 = 1.0e-9;

/// The step counts of the order test: Δt = 1/16, 1/32, 1/64 and 1/128, from t = 0 to t = 1.
///
/// Powers of two, so that Δt is exact and the last step ends at t = 1. On both problems
/// |Δt L′(u)| is at most 1/8 (L′(u) is −1 or −2u, and 0 < u ≤ 1), so the error is in its
/// asymptotic range C Δt^p (1 + O(Δt)), and the O(Δt) term moves an observed order by a few
/// hundredths. Δt stops at 1/128 so that SSP-RK3's errors, about 10⁻⁸ there, stay above
/// [`ROUND_OFF_THRESHOLD`]. These steps and that floor's round-off bound suit tables of at most
/// three stages, so orders up to 3. An explicit fourth-order table has at least four stages, so
/// `integrate_to_one` rejects it, and it needs steps and a round-off bound of its own: its
/// error at Δt = 1/128, about 10⁻¹¹ for the classical RK4, would also be below the floor.
const ORDER_STEPS: [u32; 4] = [16, 32, 64, 128];

/// The first stage of the SSP tables, a forward-Euler step, for the mistyped tables below.
const FORWARD_EULER_STAGE: Stage =
    Stage { delta: 0.0, gamma_current: 1.0, gamma_accumulated: 0.0, gamma_initial: 0.0, beta: 1.0 };

/// SSP-RK2 with its second stage mistyped as γ1 = ¾, γ3 = ¼, β = ¼ (the method has ½, ½, ½).
///
/// Its weights still add up to one step: on du/dt = c both stages give u⁰ + Δt c, so the
/// constant-rate test of `kernels` passes it. On du/dt = λu its step is 1 + z + z²/4, z = λΔt,
/// which is first order.
const MISTYPED_SSP_RK2: Table = Table::new(
    "mistyped SSP-RK2",
    2,
    &[
        FORWARD_EULER_STAGE,
        Stage {
            delta: 0.0,
            gamma_current: 0.75,
            gamma_accumulated: 0.0,
            gamma_initial: 0.25,
            beta: 0.25,
        },
    ],
);

/// SSP-RK3 with its second stage mistyped as γ1 = ½, γ3 = ½, β = 0 (the method has ¼, ¾, ¼).
///
/// Its weights still add up to one step: on du/dt = c the second stage gives u⁰ + Δt c / 2, as
/// the method's does, so the constant-rate test of `kernels` passes it. It falls to first order.
const MISTYPED_SSP_RK3: Table = Table::new(
    "mistyped SSP-RK3",
    3,
    &[
        FORWARD_EULER_STAGE,
        Stage {
            delta: 0.0,
            gamma_current: 0.5,
            gamma_accumulated: 0.0,
            gamma_initial: 0.5,
            beta: 0.0,
        },
        Stage {
            delta: 0.0,
            gamma_current: 2.0 / 3.0,
            gamma_accumulated: 0.0,
            gamma_initial: 1.0 / 3.0,
            beta: 2.0 / 3.0,
        },
    ],
);

/// A scalar problem du/dt = L(u) from u(0) = 1, with its exact solution at t = 1.
#[derive(Clone, Copy, Debug)]
enum Problem {
    /// The linear problem du/dt = −u: u(t) = e⁻ᵗ, so u(1) = e⁻¹.
    Decay,
    /// The nonlinear problem du/dt = −u²: u(t) = 1 / (1 + t), so u(1) = ½.
    QuadraticDecay,
}

impl Problem {
    /// Both problems.
    const ALL: [Self; 2] = [Self::Decay, Self::QuadraticDecay];

    /// The problem, for messages.
    const fn name(self) -> &'static str {
        match self {
            Self::Decay => "du/dt = −u",
            Self::QuadraticDecay => "du/dt = −u²",
        }
    }

    /// The rate of change L(u) at `value`, which stays in (0, 1] on both problems, as the
    /// round-off bound of [`ROUND_OFF_THRESHOLD`] assumes.
    fn rate(self, value: f64) -> f64 {
        assert!(value > 0.0, "{}: u stays positive, got {value}", self.name());
        assert!(value <= 1.0, "{}: u stays at most u(0) = 1, got {value}", self.name());
        match self {
            Self::Decay => -value,
            Self::QuadraticDecay => -(value * value),
        }
    }

    /// The exact u(1). `E` is e rounded to a double, so 1/E is within 10⁻¹⁶ of e⁻¹.
    fn exact(self) -> f64 {
        let exact = match self {
            Self::Decay => 1.0 / E,
            Self::QuadraticDecay => 0.5,
        };
        assert!(exact > 0.0, "{}: u stays positive", self.name());
        assert!(exact < 1.0, "{}: u decays from u(0) = 1", self.name());
        exact
    }
}

/// Runs `table` on `problem` from u(0) = 1 to t = 1 in `steps` steps of Δt = 1/`steps`, as a
/// driver would: S2 starts each step at zero and S3 as a copy of S1, L(S1) is evaluated before
/// each stage's combination, and β Δt L(S1) is added after it. Returns u(1).
fn integrate_to_one(table: &Table, problem: Problem, steps: u32) -> f64 {
    assert!(steps.is_power_of_two(), "Δt = 1/{steps} is exact, so the steps end at t = 1");
    let stages = table.stages().len();
    assert!(stages <= 3, "{}: the round-off bound assumes at most three stages", table.name());
    for stage in table.stages() {
        let weights = [
            stage.delta,
            stage.gamma_current,
            stage.gamma_accumulated,
            stage.gamma_initial,
            stage.beta,
        ];
        let non_negative = weights.iter().all(|&weight| weight >= 0.0);
        assert!(non_negative, "{}: the round-off bound assumes non-negative weights", table.name());
    }
    let step = 1.0 / f64::from(steps);
    let mut current = [1.0];
    for _ in 0..steps {
        let initial = current;
        let mut accumulated = [0.0];
        for stage in table.stages() {
            let [derivative] = current.map(|value| problem.rate(value));
            combine_registers(stage, &mut current, &mut accumulated, &initial);
            let [value] = &mut current;
            *value += stage.beta * step * derivative;
        }
    }
    let [value] = current;
    assert!(value.is_finite(), "{}: u(1) must be finite", table.name());
    value
}

/// The error ratios e(Δt) / e(Δt/2) of `table` on `problem` between neighbouring step counts
/// of [`ORDER_STEPS`], the coarsest pair first. Asserts that every error |u(1) − exact| is at
/// least [`ROUND_OFF_THRESHOLD`].
fn error_ratios(table: &Table, problem: Problem) -> [f64; 3] {
    let case = format!("{}, {}", table.name(), problem.name());
    let [coarsest, coarse, fine, finest] = ORDER_STEPS.map(|steps| {
        let error = (integrate_to_one(table, problem, steps) - problem.exact()).abs();
        let below = "is below the round-off threshold: take larger steps";
        assert!(error >= ROUND_OFF_THRESHOLD, "{case}, Δt = 1/{steps}: {error} {below}");
        error
    });
    let ratios = [coarsest / coarse, coarse / fine, fine / finest];
    let positive = ratios.iter().all(|ratio| ratio.is_finite() && *ratio > 0.0);
    assert!(positive, "{case}: the ratios {ratios:?} are finite and positive");
    ratios
}

/// Asserts that `table` reaches its declared order p on du/dt = −u and du/dt = −u²: every
/// error ratio of [`error_ratios`] is at least 2^(p − δ), the order-1 ratio
/// [`ERROR_RATIO_FIRST_ORDER`] = 2^(1 − δ) doubled p − 1 times, which is exact.
fn assert_reaches_order(table: &Table) {
    let (name, order) = (table.name(), table.order());
    let mut threshold = ERROR_RATIO_FIRST_ORDER;
    for _ in 1..order {
        threshold *= 2.0;
    }
    let ceiling = f64::from(1_u32 << order);
    assert!(threshold > ceiling / 2.0, "{name}: 2^({order} − 0.1) = {threshold} > 2^({order} − 1)");
    assert!(threshold < ceiling, "{name}: 2^({order} − 0.1) = {threshold} < 2^{order}");
    for problem in Problem::ALL {
        let ratios = error_ratios(table, problem);
        let reached = ratios.iter().all(|&ratio| ratio >= threshold);
        let short = format!("not all at least {threshold}: below order {order} − 0.1");
        assert!(reached, "{name}, {}: e(Δt) / e(Δt/2) = {ratios:?}, {short}", problem.name());
    }
}

// Goal: every table reaches its declared order p. Each runs from u(0) = 1 to t = 1 at the step
// counts of `ORDER_STEPS` on two problems, and the error ratio e(Δt) / e(Δt/2) of every pair
// of neighbouring steps must be at least 2^(p − δ), with `reference`'s shortfall δ = 0.1: an
// observed order log2(e(Δt) / e(Δt/2)) of at least p − δ, written without a logarithm, as
// `reference` writes its own order checks. du/dt = −u checks the stability polynomial.
// du/dt = −u², whose L has a non-zero second derivative, also checks the order conditions that
// involve it, such as Σ bᵢ cᵢ² = 1/3 at order 3 in the Butcher form, which no linear problem
// sees. The doubled order-1 ratio is checked against `reference`'s own order-2 ratio, bit for
// bit.
#[test]
fn every_table_reaches_its_declared_order() {
    let doubled = 2.0 * ERROR_RATIO_FIRST_ORDER;
    assert_eq!(doubled.to_bits(), ERROR_RATIO_SECOND_ORDER.to_bits(), "2 · 2^0.9 = 2^1.9");
    for table in &TABLES {
        assert_reaches_order(table);
    }
}

// Goal: the order test can fail. A table whose weights add up to one step but that falls to
// order 1 passes the constant-rate test of `kernels` and fails here: its ratios are near 2,
// below 2^1.9 for a declared order 2.
#[test]
#[should_panic(expected = "mistyped SSP-RK2, du/dt = −u: e(Δt) / e(Δt/2)")]
fn a_first_order_table_declared_second_order_fails() {
    assert_eq!(MISTYPED_SSP_RK2.order(), 2, "the mistyped SSP-RK2 declares the method's order");
    assert_reaches_order(&MISTYPED_SSP_RK2);
    unreachable!("the order test must reject {}", MISTYPED_SSP_RK2.name());
}

// Goal: as above for a declared order 3: the mistyped SSP-RK3's ratios are near 2, below 2^2.9.
#[test]
#[should_panic(expected = "mistyped SSP-RK3, du/dt = −u: e(Δt) / e(Δt/2)")]
fn a_first_order_table_declared_third_order_fails() {
    assert_eq!(MISTYPED_SSP_RK3.order(), 3, "the mistyped SSP-RK3 declares the method's order");
    assert_reaches_order(&MISTYPED_SSP_RK3);
    unreachable!("the order test must reject {}", MISTYPED_SSP_RK3.name());
}
