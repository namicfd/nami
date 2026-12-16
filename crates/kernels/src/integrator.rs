//! Time integrators as tables of stages in the low-storage 3S* form (ADR-0037).
//!
//! The method of lines turns the conservation law into the system du/dt = L(u), where L(u) is
//! minus the flux divergence. A table advances it by one step Δt with three registers per
//! variable (Ketcheson 2010, J. Comput. Phys. 229, 1763, the 3S* form):
//!
//! - S1, `current`: the stage value, and the new state after the last stage;
//! - S2, `accumulated`: a weighted sum of the earlier stage values;
//! - S3, `initial`: the state at the start of the step.
//!
//! A step starts with S2 = 0 and S3 = S1: the driver fills S2 with zeros and copies S1 into S3.
//! Each stage, with its own
//! coefficients δ, γ1, γ2, γ3 and β ([`Stage`]), then computes
//!
//! ```text
//! S2 ← S2 + δ S1
//! S1 ← γ1 S1 + γ2 S2 + γ3 S3 + β Δt L(S1)
//! ```
//!
//! where L is evaluated at S1 as it was before the stage. A driver runs each stage over every
//! block in this order:
//!
//! 1. it computes the fluxes from S1;
//! 2. [`combine_registers`] does everything but the last term, row by row;
//! 3. the conservative update adds β Δt L(S1) to S1: it runs with the time step β Δt on the fluxes
//!    of step 1.
//!
//! Athena++ orders a stage the same way (Stone et al. 2020, `ApJS` 249, 4). One generic driver
//! runs every table, so a new integrator is a new constant, not new code.

use crate::reduce::all_finite;

/// The coefficients of one stage of a 3S* table, named after Ketcheson's δ, γ and β.
#[derive(Clone, Copy, Debug)]
pub struct Stage {
    /// The weight δ of S1 added to S2 before the combination.
    pub delta: f64,
    /// The weight γ1 of S1 in the new S1.
    pub gamma_current: f64,
    /// The weight γ2 of S2 in the new S1.
    pub gamma_accumulated: f64,
    /// The weight γ3 of S3 in the new S1.
    pub gamma_initial: f64,
    /// The fraction β of the step Δt with which the update adds L(S1) to S1.
    pub beta: f64,
}

impl Stage {
    /// Returns true if every coefficient is finite.
    #[must_use]
    pub const fn is_finite(&self) -> bool {
        self.delta.is_finite()
            & self.gamma_current.is_finite()
            & self.gamma_accumulated.is_finite()
            & self.gamma_initial.is_finite()
            & self.beta.is_finite()
    }
}

/// A time integrator: its stages, run in order, each over every block, and its order.
#[derive(Clone, Copy, Debug)]
pub struct Table {
    /// The name of the method, for messages and output metadata.
    name: &'static str,
    /// The order of accuracy p, at least 1: on a smooth problem, the error at a fixed time falls
    /// as Δt^p. A test checks it for every table in [`TABLES`].
    order: u32,
    /// The stages, at least one.
    stages: &'static [Stage],
}

impl Table {
    /// Builds a table, asserting that it has a name, at least one stage and an order of at least
    /// one.
    #[must_use]
    pub const fn new(name: &'static str, order: u32, stages: &'static [Stage]) -> Self {
        assert!(!name.is_empty(), "a table has a name");
        assert!(!stages.is_empty(), "a table has at least one stage");
        assert!(order >= 1, "a table's order is at least one");
        Self { name, order, stages }
    }

    /// Returns the name of the method.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// Returns the order of accuracy p: the error at a fixed time falls as Δt^p.
    #[must_use]
    pub const fn order(&self) -> u32 {
        self.order
    }

    /// Returns the stages, in the order in which they run.
    #[must_use]
    pub const fn stages(&self) -> &'static [Stage] {
        self.stages
    }
}

/// Forward Euler: u ← u + Δt L(u), in one stage.
///
/// S2 and S3 get zero weight, and δ = 0 keeps S2 at +0, so the combination leaves S1 unchanged
/// to the bit for every finite value but −0, which becomes +0. The step is then exactly the
/// conservative update with the time step Δt.
pub const FORWARD_EULER: Table = Table::new(
    "forward Euler",
    1,
    &[Stage {
        delta: 0.0,
        gamma_current: 1.0,
        gamma_accumulated: 0.0,
        gamma_initial: 0.0,
        beta: 1.0,
    }],
);

/// The first stage of both SSP tables: a forward-Euler step, u⁽¹⁾ = u⁰ + Δt L(u⁰).
const SSP_FIRST_STAGE: Stage =
    Stage { delta: 0.0, gamma_current: 1.0, gamma_accumulated: 0.0, gamma_initial: 0.0, beta: 1.0 };

/// SSP-RK2: two stages, second order, SSP coefficient 1.
///
/// The optimal two-stage strong-stability-preserving Runge–Kutta method (Shu & Osher 1988,
/// J. Comput. Phys. 77, 439; Gottlieb & Shu 1998, Math. Comp. 67, 73). Its Shu–Osher form is
///
/// ```text
/// u⁽¹⁾ = u⁰ + Δt L(u⁰)
/// uⁿ⁺¹ = ½ u⁰ + ½ u⁽¹⁾ + ½ Δt L(u⁽¹⁾)
/// ```
///
/// In the 3S* form S3 holds u⁰ and S1 the latest stage value, so each stage is γ1 = the weight
/// of the latest stage value, γ3 = the weight of u⁰ and β = the weight of Δt L. S2 is not used:
/// δ = 0 keeps it at +0, and γ2 = 0. Its stability polynomial is 1 + z + z²/2, z = λΔt.
pub const SSP_RK2: Table = Table::new(
    "SSP-RK2",
    2,
    &[
        SSP_FIRST_STAGE,
        Stage {
            delta: 0.0,
            gamma_current: 0.5,
            gamma_accumulated: 0.0,
            gamma_initial: 0.5,
            beta: 0.5,
        },
    ],
);

/// SSP-RK3: three stages, third order, SSP coefficient 1.
///
/// The optimal three-stage strong-stability-preserving Runge–Kutta method (Shu & Osher 1988,
/// J. Comput. Phys. 77, 439; Gottlieb & Shu 1998, Math. Comp. 67, 73). Its Shu–Osher form is
///
/// ```text
/// u⁽¹⁾ = u⁰ + Δt L(u⁰)
/// u⁽²⁾ = ¾ u⁰ + ¼ u⁽¹⁾ + ¼ Δt L(u⁽¹⁾)
/// uⁿ⁺¹ = ⅓ u⁰ + ⅔ u⁽²⁾ + ⅔ Δt L(u⁽²⁾)
/// ```
///
/// mapped to the 3S* form as [`SSP_RK2`] is: γ1 is the weight of the latest stage value, γ3 that
/// of u⁰, β that of Δt L, and S2 is not used. ⅓ and ⅔ are the nearest doubles. Its stability
/// polynomial is 1 + z + z²/2 + z³/6, z = λΔt.
pub const SSP_RK3: Table = Table::new(
    "SSP-RK3",
    3,
    &[
        SSP_FIRST_STAGE,
        Stage {
            delta: 0.0,
            gamma_current: 0.25,
            gamma_accumulated: 0.0,
            gamma_initial: 0.75,
            beta: 0.25,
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

/// Every table nami supports, so that tests can run each one (ADR-0037, point 5).
pub const TABLES: [Table; 3] = [FORWARD_EULER, SSP_RK2, SSP_RK3];

/// Combines the registers on one row for `stage`: S2 ← S2 + δ S1, then
/// S1 ← γ1 S1 + γ2 S2 + γ3 S3, with the new S2.
///
/// Call it after the stage's fluxes have been computed from S1, and before the update adds
/// β Δt L(S1) to S1 (see the module documentation). The three rows are the same row of the three
/// registers, so they have the same length.
pub fn combine_registers(
    stage: &Stage,
    current: &mut [f64],
    accumulated: &mut [f64],
    initial: &[f64],
) {
    assert!(stage.is_finite(), "a stage's coefficients must be finite: {stage:?}");
    assert_eq!(accumulated.len(), current.len(), "S2's row must be as long as S1's");
    assert_eq!(initial.len(), current.len(), "S3's row must be as long as S1's");

    let cells = current.iter_mut().zip(accumulated.iter_mut()).zip(initial);
    for ((current_value, accumulated_value), &initial_value) in cells {
        *accumulated_value += stage.delta * *current_value;
        *current_value = stage.gamma_current * *current_value
            + stage.gamma_accumulated * *accumulated_value
            + stage.gamma_initial * initial_value;
    }

    assert!(all_finite(accumulated), "S2 must stay finite; NaN is always a bug (ADR-0005)");
    assert!(all_finite(current), "S1 must stay finite; NaN is always a bug (ADR-0005)");
}

#[cfg(test)]
mod tests {
    use core::f64::consts::E;

    use super::{FORWARD_EULER, SSP_RK2, SSP_RK3, Stage, TABLES, Table, combine_registers};

    /// A stage whose coefficients are powers of two, so that every operation is exact.
    const DYADIC: Stage = Stage {
        delta: 0.5,
        gamma_current: 0.25,
        gamma_accumulated: 2.0,
        gamma_initial: -1.0,
        beta: 0.75,
    };

    fn bits(values: &[f64]) -> Vec<u64> {
        values.iter().map(|value| value.to_bits()).collect()
    }

    /// A constant rate of change and the step to integrate it over, named at the call site.
    #[derive(Clone, Copy)]
    struct ConstantRate {
        /// The rate of change du/dt.
        rate: f64,
        /// The step Δt.
        step: f64,
    }

    /// Runs `table` for one step of `drive.step` on du/dt = `drive.rate`, as a driver would: S2
    /// starts at zero and S3 as a copy of S1, and β Δt du/dt is added after each stage's
    /// combination. Returns S1.
    fn integrate_constant_rate(table: &Table, state: &[f64], drive: ConstantRate) -> Vec<f64> {
        let ConstantRate { rate, step } = drive;
        let mut current = state.to_vec();
        let mut accumulated = vec![0.0; state.len()];
        let initial = state.to_vec();
        for stage in table.stages() {
            combine_registers(stage, &mut current, &mut accumulated, &initial);
            for value in &mut current {
                *value += stage.beta * step * rate;
            }
        }
        current
    }

    // Goal: forward Euler is one stage that leaves S1 as it is, so that the update with the
    // full step Δt is the whole step, bit for bit.
    #[test]
    fn forward_euler_is_one_stage() {
        assert_eq!(FORWARD_EULER.stages().len(), 1);
        assert_eq!(FORWARD_EULER.name(), "forward Euler");
        let [stage] = FORWARD_EULER.stages() else {
            unreachable!("forward Euler has exactly one stage");
        };
        assert_eq!(stage.beta.to_bits(), 1.0_f64.to_bits());
        let state = [0.1, -2.5, 1.0e300, f64::MIN_POSITIVE, 0.0];
        let mut current = state;
        let mut accumulated = [0.0; 5];
        let initial = state;
        combine_registers(stage, &mut current, &mut accumulated, &initial);
        assert_eq!(bits(&current), bits(&state));
        assert_eq!(bits(&accumulated), bits(&[0.0; 5]));
    }

    // Goal: the combination matches hand-computed values bit for bit, in both registers it
    // writes, with the new S2 used in S1. The coefficients and data are dyadic, so every
    // operation is exact.
    #[test]
    fn stage_combination_matches_hand_computed_values() {
        let mut current = [4.0, -8.0, 0.5];
        let mut accumulated = [1.0, 2.0, 0.0];
        let initial = [3.0, 1.0, -2.0];
        combine_registers(&DYADIC, &mut current, &mut accumulated, &initial);
        // S2 = S2 + S1 / 2: 1 + 2, 2 − 4, 0 + 1/4.
        assert_eq!(bits(&accumulated), bits(&[3.0, -2.0, 0.25]));
        // S1 = S1 / 4 + 2 S2 − S3: 1 + 6 − 3, −2 − 4 − 1, 1/8 + 1/2 + 2.
        assert_eq!(bits(&current), bits(&[4.0, -7.0, 2.625]));
        assert_eq!(bits(&initial), bits(&[3.0, 1.0, -2.0]));
    }

    // Goal: consistency. Every table integrates du/dt = c to u + c Δt: the weights of its
    // stages add up to one step. A table whose weights do not fails this. The data are dyadic,
    // and the result is compared bit for bit.
    #[test]
    fn every_table_integrates_a_constant_rate_exactly() {
        let state = [1.0, -2.5, 0.75, 1.0e3];
        let (rate, step) = (3.0, 0.125);
        let expected: Vec<f64> = state.iter().map(|start| start + rate * step).collect();
        for table in &TABLES {
            let integrated = integrate_constant_rate(table, &state, ConstantRate { rate, step });
            assert_eq!(bits(&integrated), bits(&expected), "{}", table.name());
        }
    }

    /// The least error ratio e(Δt) / e(Δt/2) of a first-order method: 2^(1 − δ) = 2^0.9, with
    /// ADR-0007's default order shortfall δ = 0.1, correctly rounded. It is the value of
    /// `reference::thresholds::ERROR_RATIO_FIRST_ORDER`, whose tests prove the rounding. Order
    /// p's least ratio 2^(p − δ) is this times 2^(p − 1), and doubling is exact.
    const ORDER_ONE_RATIO_THRESHOLD: f64 = 1.866_065_983_073_614_8;

    /// The least error that the order test accepts, 10⁻⁹, so that round-off cannot spoil a ratio.
    ///
    /// Every value a step of these tables computes has magnitude at most 1: 0 < u ≤ 1, and the
    /// weights are non-negative. A stage rounds at most 11 times, each by at most 2⁻⁵³ ≈ 1.1·10⁻¹⁶,
    /// and both problems damp earlier errors, so 128 steps of at most three stages add at most
    /// 128 · 3 · 11 · 2⁻⁵³ ≈ 4.7·10⁻¹³. The exact values are off by under 10⁻¹⁶. Above 10⁻⁹ that
    /// is under 5·10⁻⁴ of each error, which moves an observed order by under 0.002, far inside δ.
    const ROUND_OFF_THRESHOLD: f64 = 1.0e-9;

    /// The step counts of the order test: Δt = 1/16, 1/32, 1/64 and 1/128, from t = 0 to t = 1.
    ///
    /// Powers of two, so that Δt is exact and the last step ends at t = 1. On both problems
    /// |Δt L′(u)| is at most 1/8 (L′(u) is −1 or −2u, and 0 < u ≤ 1), so the error is in its
    /// asymptotic range C Δt^p (1 + O(Δt)), and the O(Δt) term moves an observed order by a few
    /// hundredths. Δt stops at 1/128 so that SSP-RK3's errors, about 10⁻⁸ there, stay above
    /// [`ROUND_OFF_THRESHOLD`].
    const ORDER_STEPS: [u32; 4] = [16, 32, 64, 128];

    /// A scalar problem du/dt = L(u) from u(0) = 1, and its exact solution at t = 1.
    struct Problem {
        /// The problem, for messages.
        name: &'static str,
        /// The rate of change L(u).
        rate: fn(f64) -> f64,
        /// The exact u(1).
        exact: f64,
    }

    /// Runs `table` on du/dt = `rate`(u) from u(0) = 1 to t = 1 in `steps` steps of
    /// Δt = 1/`steps`, as a driver would: S2 starts each step at zero and S3 as a copy of S1,
    /// L(S1) is evaluated before each stage's combination, and β Δt L(S1) is added after it.
    /// Returns u(1).
    fn integrate_to_one(table: &Table, steps: u32, rate: fn(f64) -> f64) -> f64 {
        assert!(steps.is_power_of_two(), "Δt = 1/{steps} is exact, so the steps end at t = 1");
        let step = 1.0 / f64::from(steps);
        let mut current = [1.0];
        for _ in 0..steps {
            let initial = current;
            let mut accumulated = [0.0];
            for stage in table.stages() {
                let [derivative] = current.map(rate);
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
    fn error_ratios(table: &Table, problem: &Problem) -> [f64; 3] {
        let case = format!("{}, {}", table.name(), problem.name);
        let [coarsest, coarse, fine, finest] = ORDER_STEPS.map(|steps| {
            let error = (integrate_to_one(table, steps, problem.rate) - problem.exact).abs();
            let below = "is below the round-off threshold: take larger steps";
            assert!(error >= ROUND_OFF_THRESHOLD, "{case}, Δt = 1/{steps}: {error} {below}");
            error
        });
        [coarsest / coarse, coarse / fine, fine / finest]
    }

    // Goal: every table reaches its declared order p. Each runs from u(0) = 1 to t = 1 at the
    // step counts of `ORDER_STEPS` on two problems, and the error ratio e(Δt) / e(Δt/2) of every
    // pair of neighbouring steps must be at least 2^(p − δ), δ = 0.1: an observed order
    // log2(e(Δt) / e(Δt/2)) of at least p − δ, written without a logarithm. du/dt = −u checks
    // the stability polynomial. du/dt = −u², whose L has a non-zero second derivative, also
    // checks the order conditions that involve it, such as Σ bᵢ cᵢ² = 1/3 at order 3 in the
    // Butcher form, which no linear problem sees. A table whose weights add up to one step but
    // that falls to order p − 1 passes the constant-rate test above and fails here: its ratios
    // are near 2^(p − 1), about half the threshold.
    #[test]
    fn every_table_reaches_its_declared_order() {
        let problems = [
            Problem { name: "du/dt = −u", rate: |value| -value, exact: 1.0 / E },
            Problem { name: "du/dt = −u²", rate: |value| -(value * value), exact: 0.5 },
        ];
        for table in &TABLES {
            let (name, order) = (table.name(), table.order());
            let mut threshold = ORDER_ONE_RATIO_THRESHOLD;
            for _ in 1..order {
                threshold *= 2.0;
            }
            for problem in &problems {
                let ratios = error_ratios(table, problem);
                let reached = ratios.iter().all(|&ratio| ratio >= threshold);
                let short = format!("not all at least {threshold}: below order {order} − 0.1");
                assert!(reached, "{name}, {}: e(Δt) / e(Δt/2) = {ratios:?}, {short}", problem.name);
            }
        }
    }

    // Goal: the order test's threshold is 2^0.9. Its tenth power must be 2^9 to within 10⁻¹¹:
    // the roundings of a correctly rounded c and of the four products that compute c¹⁰ allow
    // under 1.1·10⁻¹², and one wrong digit among c's first 15 significant digits moves c¹⁰ by
    // more than 2.7·10⁻¹¹.
    #[test]
    fn order_one_ratio_threshold_is_two_to_the_nine_tenths() {
        let square = ORDER_ONE_RATIO_THRESHOLD * ORDER_ONE_RATIO_THRESHOLD;
        let fourth = square * square;
        let tenth = fourth * fourth * square;
        assert!((tenth - 512.0).abs() < 1.0e-11, "(2^0.9)¹⁰ = 2⁹, but c¹⁰ = {tenth}");
    }

    // Goal: the declared orders are those of the methods: forward Euler 1, SSP-RK2 2, SSP-RK3 3.
    // The order test checks that each table reaches its declared order; this checks that no
    // table declares less than its method has.
    #[test]
    fn tables_declare_the_orders_of_their_methods() {
        let orders = TABLES.map(|table| table.order());
        assert_eq!(orders, [1, 2, 3], "forward Euler, SSP-RK2 and SSP-RK3");
        assert_eq!(TABLES.map(|table| table.name()), ["forward Euler", "SSP-RK2", "SSP-RK3"]);
    }

    // Goal: no table declares an order above its number of stages s. On du/dt = λu, one step of
    // an explicit table of s stages is a polynomial in λΔt of degree at most s, and order p needs
    // it to match e^(λΔt) through the power p, so p ≤ s. `Table::new` does not assert it: in its
    // `const fn`, `TryFrom` and `From` are not const on stable Rust and `as` is denied (ADR-0002).
    // Converting the length through its bytes (`to_le_bytes`, `from_le_bytes`) would compile, but
    // only as a way round the cast rules, so this test checks every table in `TABLES` instead.
    #[test]
    fn no_table_declares_an_order_above_its_number_of_stages() {
        for table in &TABLES {
            let Ok(stages) = u32::try_from(table.stages().len()) else {
                unreachable!("{}: the number of stages fits in u32", table.name());
            };
            let (name, order) = (table.name(), table.order());
            assert!(order <= stages, "{name}: order {order} is above its {stages} stages");
        }
    }

    /// A linear rate of change du/dt = λu and the step to integrate it over, named at the call
    /// site.
    #[derive(Clone, Copy)]
    struct LinearRate {
        /// The factor λ in du/dt = λu.
        lambda: f64,
        /// The step Δt.
        step: f64,
    }

    /// Runs `table` for one step of `drive.step` on du/dt = λu, λ = `drive.lambda`, as a driver
    /// would: L(S1) = λ S1 is evaluated before each stage's combination, and β Δt L(S1) is added
    /// after it. Returns S1.
    fn integrate_linear_rate(table: &Table, state: &[f64], drive: LinearRate) -> Vec<f64> {
        let LinearRate { lambda: rate, step } = drive;
        let mut current = state.to_vec();
        let mut accumulated = vec![0.0; state.len()];
        let initial = state.to_vec();
        for stage in table.stages() {
            let derivatives: Vec<f64> = current.iter().map(|value| rate * value).collect();
            combine_registers(stage, &mut current, &mut accumulated, &initial);
            for (value, derivative) in current.iter_mut().zip(&derivatives) {
                *value += stage.beta * step * derivative;
            }
        }
        current
    }

    /// The stage coefficients as (γ1, γ3, β), for tables that leave S2 unused.
    fn stage_weights(table: &Table) -> Vec<[u64; 3]> {
        for stage in table.stages() {
            assert_eq!(stage.delta.to_bits(), 0.0_f64.to_bits(), "{}: δ = +0", table.name());
            let gamma_accumulated = stage.gamma_accumulated.to_bits();
            assert_eq!(gamma_accumulated, 0.0_f64.to_bits(), "{}: γ2 = +0", table.name());
        }
        let weights = |stage: &Stage| [stage.gamma_current, stage.gamma_initial, stage.beta];
        table.stages().iter().map(|stage| weights(stage).map(f64::to_bits)).collect()
    }

    // Goal: the SSP tables carry the Shu–Osher coefficients of their doc comments, in the slots
    // the 3S* mapping names: γ1 for the latest stage value, γ3 for u⁰, β for Δt L, and S2 unused.
    #[test]
    fn ssp_tables_have_the_shu_osher_coefficients() {
        assert_eq!(SSP_RK2.name(), "SSP-RK2");
        assert_eq!(SSP_RK3.name(), "SSP-RK3");
        let rk2 = [[1.0, 0.0, 1.0], [0.5, 0.5, 0.5]];
        let rk3 = [[1.0, 0.0, 1.0], [0.25, 0.75, 0.25], [2.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0]];
        let to_bits = |rows: &[[f64; 3]]| -> Vec<[u64; 3]> {
            rows.iter().map(|row| row.map(f64::to_bits)).collect()
        };
        assert_eq!(stage_weights(&SSP_RK2), to_bits(&rk2));
        assert_eq!(stage_weights(&SSP_RK3), to_bits(&rk3));
    }

    // Goal: on du/dt = λu, one step of each SSP table is its stability polynomial in z = λΔt,
    // written in the nested Shu–Osher form and evaluated in the step's operation order, bit for
    // bit. λΔt and the data are dyadic, so SSP-RK2's step is exact and also equals the expanded
    // 1 + z + z²/2. SSP-RK3's ⅓ and ⅔ round, so only the nested form is compared; expanded, it
    // is 1 + z + z²/2 + z³/6.
    #[test]
    fn ssp_tables_reproduce_their_stability_polynomials() {
        let state = [1.0, -3.0, 0.375, 1.0e3];
        let step = 0.25;
        for rate in [-2.0, -0.5, 1.0] {
            let drive = LinearRate { lambda: rate, step };
            let lambda_dt = rate * step;
            // The first stage of both tables, u⁽¹⁾ = u⁰ + Δt λu⁰.
            let forward_euler = |start: f64| start + step * (rate * start);
            let rk2: Vec<f64> = state
                .iter()
                .map(|&start| {
                    let first = forward_euler(start);
                    0.5 * first + 0.5 * start + 0.5 * step * (rate * first)
                })
                .collect();
            let polynomial = 1.0 + lambda_dt + lambda_dt * lambda_dt / 2.0;
            let expanded: Vec<f64> = state.iter().map(|start| start * polynomial).collect();
            let rk3: Vec<f64> = state
                .iter()
                .map(|&start| {
                    let first = forward_euler(start);
                    let second = 0.25 * first + 0.75 * start + 0.25 * step * (rate * first);
                    2.0 / 3.0 * second + 1.0 / 3.0 * start + 2.0 / 3.0 * step * (rate * second)
                })
                .collect();
            assert_eq!(
                bits(&integrate_linear_rate(&SSP_RK2, &state, drive)),
                bits(&rk2),
                "{lambda_dt}"
            );
            assert_eq!(bits(&rk2), bits(&expanded), "SSP-RK2 is exact for z = {lambda_dt}");
            assert_eq!(
                bits(&integrate_linear_rate(&SSP_RK3, &state, drive)),
                bits(&rk3),
                "{lambda_dt}"
            );
        }
    }

    // Goal: SSP-RK3's step carries the cubic term z³/6 of its stability polynomial, checked
    // against the expanded polynomial and not the table's own literals. ⅓ and ⅔ round, so the
    // step and the polynomial 1 + z(1 + z(½ + z/6)), each evaluated in doubles, may differ in
    // the last bit: the step must be the polynomial's double or one of its two neighbours. A
    // cubic coefficient off by at least 1/12, such as z³/4, or a missing cubic term moves the
    // result by at least |z³ u⁰|/12, which for these data is more than 10⁹ ulp.
    #[test]
    fn ssp_rk3_step_is_within_one_ulp_of_its_expanded_polynomial() {
        let state = [1.0, -3.0, 0.375, 1.0e3];
        let step = 0.25;
        for lambda in [-2.0, -0.5, 1.0] {
            let lambda_dt = lambda * step;
            let polynomial = 1.0 + lambda_dt * (1.0 + lambda_dt * (0.5 + lambda_dt / 6.0));
            let integrated = integrate_linear_rate(&SSP_RK3, &state, LinearRate { lambda, step });
            for (&start, &value) in state.iter().zip(&integrated) {
                let expected = start * polynomial;
                let neighbours = [expected.next_down(), expected, expected.next_up()];
                let within = neighbours.map(f64::to_bits).contains(&value.to_bits());
                assert!(within, "z = {lambda_dt}, u⁰ = {start}: {value} is not {expected} ± 1 ulp");
            }
        }
    }

    // Goal: `TABLES` lists every integrator once, in the order forward Euler, SSP-RK2, SSP-RK3.
    #[test]
    fn tables_lists_forward_euler_ssp_rk2_and_ssp_rk3() {
        let names = TABLES.map(|table| table.name());
        assert_eq!(names, ["forward Euler", "SSP-RK2", "SSP-RK3"]);
        let stages = TABLES.map(|table| table.stages().len());
        assert_eq!(stages, [1, 2, 3]);
    }

    // Goal: a table without stages is rejected when it is built.
    #[test]
    #[should_panic(expected = "a table has at least one stage")]
    fn a_table_without_stages_is_rejected() {
        let table = Table::new("empty", 1, &[]);
        unreachable!("Table::new must panic, not return {table:?}");
    }

    // Goal: a table without a name is rejected when it is built.
    #[test]
    #[should_panic(expected = "a table has a name")]
    fn a_table_without_a_name_is_rejected() {
        let table = Table::new("", 1, &[DYADIC]);
        unreachable!("Table::new must panic, not return {table:?}");
    }

    // Goal: a table of order zero, which would not even integrate a constant rate, is rejected
    // when it is built.
    #[test]
    #[should_panic(expected = "a table's order is at least one")]
    fn a_table_of_order_zero_is_rejected() {
        let table = Table::new("order zero", 0, &[DYADIC]);
        unreachable!("Table::new must panic, not return {table:?}");
    }

    // Goal: an S2 row that is not as long as S1's is rejected before the loop.
    #[test]
    #[should_panic(expected = "S2's row must be as long as S1's")]
    fn a_long_accumulated_row_is_rejected() {
        let mut current = [1.0, 2.0];
        let mut accumulated = [0.0; 3];
        combine_registers(&DYADIC, &mut current, &mut accumulated, &[0.0, 0.0]);
    }

    // Goal: an S3 row that is not as long as S1's is rejected before the loop.
    #[test]
    #[should_panic(expected = "S3's row must be as long as S1's")]
    fn a_short_initial_row_is_rejected() {
        let mut current = [1.0, 2.0];
        let mut accumulated = [0.0; 2];
        combine_registers(&DYADIC, &mut current, &mut accumulated, &[0.0]);
    }

    // Goal: a stage with a non-finite coefficient is a programmer error, caught at the call.
    #[test]
    #[should_panic(expected = "a stage's coefficients must be finite")]
    fn a_non_finite_coefficient_is_rejected() {
        let stage = Stage { gamma_initial: f64::NAN, ..DYADIC };
        let mut current = [1.0];
        let mut accumulated = [0.0];
        combine_registers(&stage, &mut current, &mut accumulated, &[1.0]);
    }

    // Goal: the backstop. A non-finite value in S3 fails in this kernel, not later.
    #[test]
    #[should_panic(expected = "S1 must stay finite")]
    fn a_non_finite_register_trips_the_backstop() {
        let mut current = [1.0, 2.0];
        let mut accumulated = [0.0; 2];
        combine_registers(&DYADIC, &mut current, &mut accumulated, &[0.0, f64::INFINITY]);
    }

    // Goal: the backstop on S2. An overflow in S2 fails in this kernel.
    #[test]
    #[should_panic(expected = "S2 must stay finite")]
    fn an_overflow_in_s2_trips_the_backstop() {
        let mut current = [f64::MAX];
        let mut accumulated = [f64::MAX];
        combine_registers(&DYADIC, &mut current, &mut accumulated, &[0.0]);
    }
}
