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
//! A step starts with S2 = 0 and S3 = S1 ([`start_step`]). Each stage, with its own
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

/// A time integrator: its stages, run in order, each over every block.
#[derive(Clone, Copy, Debug)]
pub struct Table {
    /// The name of the method, for messages and output metadata.
    name: &'static str,
    /// The stages, at least one.
    stages: &'static [Stage],
}

impl Table {
    /// Builds a table, asserting that it has a name and at least one stage.
    #[must_use]
    pub const fn new(name: &'static str, stages: &'static [Stage]) -> Self {
        assert!(!name.is_empty(), "a table has a name");
        assert!(!stages.is_empty(), "a table has at least one stage");
        Self { name, stages }
    }

    /// Returns the name of the method.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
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
    &[Stage {
        delta: 0.0,
        gamma_current: 1.0,
        gamma_accumulated: 0.0,
        gamma_initial: 0.0,
        beta: 1.0,
    }],
);

/// Every table nami supports, so that tests can run each one (ADR-0037, point 5).
pub const TABLES: [Table; 1] = [FORWARD_EULER];

/// Starts a step on one row: S2 ← 0 and S3 ← S1.
///
/// The three rows are the same row of the three registers, so they have the same length.
pub fn start_step(current: &[f64], accumulated: &mut [f64], initial: &mut [f64]) {
    assert_eq!(accumulated.len(), current.len(), "the registers' rows have the same length");
    assert_eq!(initial.len(), current.len(), "the registers' rows have the same length");
    assert!(all_finite(current), "the state must be finite at the start of a step (ADR-0005)");
    accumulated.fill(0.0);
    initial.copy_from_slice(current);
    assert!(all_finite(accumulated), "S2 starts at zero");
    assert!(all_finite(initial), "S3 starts as a copy of the finite state");
}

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
    assert_eq!(accumulated.len(), current.len(), "the registers' rows have the same length");
    assert_eq!(initial.len(), current.len(), "the registers' rows have the same length");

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
    use super::{FORWARD_EULER, Stage, TABLES, Table, combine_registers, start_step};

    /// Relative round-off allowed when a table integrates a constant rate: a few units in the
    /// last place of the result, since coefficients such as 1/3 are not exact in binary.
    const ROUND_OFF: f64 = 1.0e-15;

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

    /// Runs `table` for one step of `step` on du/dt = `rate`, adding β Δt `rate` after each
    /// stage's combination as the update would, and returns S1.
    fn integrate_constant_rate(table: &Table, state: &[f64], rate: f64, step: f64) -> Vec<f64> {
        let mut current = state.to_vec();
        let mut accumulated = vec![f64::NAN; state.len()];
        let mut initial = vec![f64::NAN; state.len()];
        start_step(&current, &mut accumulated, &mut initial);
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
        let mut accumulated = [f64::NAN; 5];
        let mut initial = [f64::NAN; 5];
        start_step(&current, &mut accumulated, &mut initial);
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

    // Goal: consistency. Every table integrates du/dt = c to u + c Δt, to round-off: the
    // weights of its stages add up to one step. A table with a wrong β or γ fails this.
    #[test]
    fn every_table_integrates_a_constant_rate_exactly() {
        let state = [1.0, -2.5, 0.75, 1.0e3];
        let (rate, step) = (3.0, 0.125);
        for table in &TABLES {
            let integrated = integrate_constant_rate(table, &state, rate, step);
            for (&value, &start) in integrated.iter().zip(&state) {
                let expected = start + rate * step;
                let error = (value - expected).abs();
                assert!(
                    error <= ROUND_OFF * expected.abs(),
                    "{}: {start} became {value}, not {expected}",
                    table.name()
                );
            }
        }
    }

    // Goal: start_step sets S2 to zero and S3 to a copy of S1, whatever they held before.
    #[test]
    fn start_step_clears_s2_and_copies_s1_into_s3() {
        let current = [1.5, -0.0, 7.0];
        let mut accumulated = [9.0, f64::NAN, -1.0];
        let mut initial = [f64::INFINITY, 2.0, 3.0];
        start_step(&current, &mut accumulated, &mut initial);
        assert_eq!(bits(&accumulated), bits(&[0.0; 3]));
        assert_eq!(bits(&initial), bits(&current));
    }

    // Goal: a table without stages is rejected when it is built.
    #[test]
    #[should_panic(expected = "a table has at least one stage")]
    fn a_table_without_stages_is_rejected() {
        let table = Table::new("empty", &[]);
        unreachable!("Table::new must panic, not return {table:?}");
    }

    // Goal: a table without a name is rejected when it is built.
    #[test]
    #[should_panic(expected = "a table has a name")]
    fn a_table_without_a_name_is_rejected() {
        let table = Table::new("", &[DYADIC]);
        unreachable!("Table::new must panic, not return {table:?}");
    }

    // Goal: rows of different registers that differ in length are rejected before the loop.
    #[test]
    #[should_panic(expected = "the registers' rows have the same length")]
    fn rows_of_different_lengths_are_rejected() {
        let mut current = [1.0, 2.0];
        let mut accumulated = [0.0; 3];
        combine_registers(&DYADIC, &mut current, &mut accumulated, &[0.0, 0.0]);
    }

    // Goal: the initial register's row is checked too, not only S2's.
    #[test]
    #[should_panic(expected = "the registers' rows have the same length")]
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

    // Goal: a step cannot start from a non-finite state.
    #[test]
    #[should_panic(expected = "the state must be finite at the start of a step")]
    fn a_step_from_a_non_finite_state_is_rejected() {
        let mut accumulated = [0.0];
        let mut initial = [0.0];
        start_step(&[f64::NAN], &mut accumulated, &mut initial);
    }
}
