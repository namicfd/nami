//! The tests of `super` at its edges: the beds and the data of a lake worked out by hand, how far
//! from rest a state is, and a lake that rises by exactly as much as the check allows and by one
//! spacing more. `crate::checks::tests` runs the check on whole schemes.

use base::index::CellCount;

use super::{LAKES, Lake, LakeBed, stays_at_rest};
use crate::checks::Failure;
use crate::checks::schemes::cells_along;
use crate::checks::shallow_water::SteppedShallowWater;
use crate::contract::{
    Axis, Boundary, Limiter, Method, ShallowWaterProblem, ShallowWaterScheme, ShallowWaterVariable,
    SspRungeKutta, shallow_water_row,
};
use crate::thresholds::EXACT_AVERAGE_ROUNDING;

/// A scheme whose water rises in the first cell by `SPACINGS` · ε in each of its two steps, and
/// stays as it is elsewhere.
#[derive(Debug)]
struct Rises<const SPACINGS: u32> {
    /// The averages of the four variables, in the order of [`ShallowWaterVariable::ALL`].
    averages: Box<[f64]>,
    /// The axis the rows lie along.
    axis: Axis,
    /// The time reached.
    time: f64,
    /// The steps taken.
    steps: u32,
}

impl<const SPACINGS: u32> ShallowWaterScheme for Rises<SPACINGS> {
    fn new(problem: &ShallowWaterProblem<'_>) -> Self {
        let rows = ShallowWaterVariable::ALL.iter();
        let averages: Box<[f64]> =
            rows.flat_map(|name| problem.initial().averages(*name)).copied().collect();
        assert!(!averages.is_empty(), "a run has at least one cell");
        assert!(SPACINGS > 0, "the water rises");
        Self { averages, axis: problem.axis(), time: 0.0, steps: 0 }
    }

    fn step_toward(&mut self, time: f64) {
        assert!(self.steps < 2, "the scheme takes two steps");
        assert!(time > self.time, "a step is taken toward a later time");
        let depth = self.averages.first_mut().expect("a run has at least one cell");
        *depth += f64::from(SPACINGS) * f64::EPSILON;
        self.time = if self.steps == 0 { 0.5 * time } else { time };
        self.steps += 1;
    }

    fn cell_averages(&self, variable: ShallowWaterVariable) -> &[f64] {
        shallow_water_row(&self.averages, variable)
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
        4.0
    }
}

/// What the check says of the lake over a step at the level 1, whose first cell is 1 deep, at
/// N = 32 when its water rises by `SPACINGS` · ε a step.
fn risen<const SPACINGS: u32>(method: Method) -> Result<(), Failure> {
    let [_, _, lake, _] = &LAKES;
    assert_eq!(lake.bed, LakeBed::Step, "the bed is 0 in the first cell");
    assert_eq!(lake.level.to_bits(), 1.0_f64.to_bits(), "the level is 1");
    let case = lake.case();
    let start = case.initials().first().expect("a case has initial data");
    stays_at_rest::<SteppedShallowWater<Rises<SPACINGS>>>(lake, &case, start, method)
}

/// A lake of the level 5, where the celerity √(9.8 · 5) is 7.
const DEEP: Lake = Lake { label: "deep lake", bed: LakeBed::Step, level: 5.0 };

/// How far from rest [`DEEP`] is with the averages `rows`: the bits of the size, and the phrase.
fn unrest(rows: [[f64; 2]; 4]) -> (u64, String) {
    let averages = rows.concat();
    assert_eq!(averages.len(), 8, "two cells of four variables");
    let (largest, phrase) = DEEP.unrest(&averages);
    assert!(largest.is_finite(), "the averages are finite");
    (largest.to_bits(), phrase)
}

// Goal: the step of a bed is its peak on [¼, ½) and 0 elsewhere (`super::LakeBed::Step`). Method:
// 16 cells, of which the fifth to the eighth lie in that range.
#[test]
fn the_step_of_a_bed_is_on_its_second_quarter() {
    let step = |height: f64| [[0.0; 4], [height; 4], [0.0; 4], [0.0; 4]].concat();
    assert_eq!(*LakeBed::Step.shares(16), step(1.0), "the shares of the peak");
    assert_eq!(*LakeBed::Step.averages(16), step(0.3), "the heights");
}

// Goal: the bump of a bed is highest in the middle of the grid, not moved along it. Method: on 4
// cells the averages of 16x²(1 − x)² are 4 (F(b) − F(a)) with F(x) = 16 (x³/3 − x⁴/2 + x⁵/5), so
// F(¼) = 53/960 and F(½) = 256/960, and the averages are 53/240, 203/240, 203/240 and 53/240, to
// the round-off of `crate::advection::exact_cell_averages`.
#[test]
fn the_bump_of_a_bed_is_in_its_middle() {
    let shares = LakeBed::Bump.shares(4);
    let expected = [53.0, 203.0, 203.0, 53.0].map(|part: f64| part / 240.0);
    assert_eq!(shares.len(), expected.len(), "one average per cell");
    for (share, exact) in shares.iter().zip(expected) {
        let error = (share - exact).abs();
        let allowed = EXACT_AVERAGE_ROUNDING * 4.0 * f64::EPSILON;
        assert!(error <= allowed, "the share {share} is {exact}, off by {error:e}");
    }
}

// Goal: a lake is at rest under its level on a periodic grid with g = 9.8, to the end time ¼ on 32,
// 64 and 128 cells. Method: the data of the lake over a step on 8 cells, and its case.
#[test]
fn a_lake_starts_at_rest_under_its_level() {
    let lake = Lake { label: "lake", bed: LakeBed::Step, level: 2.0 };
    let initial = lake.initial(8);
    let high = 2.0 - 0.3;
    let depths = [2.0, 2.0, high, high, 2.0, 2.0, 2.0, 2.0];
    assert_eq!(initial.averages(ShallowWaterVariable::Depth), depths, "the depths");
    assert_eq!(initial.averages(ShallowWaterVariable::MomentumX), [0.0; 8], "still along x");
    assert_eq!(initial.averages(ShallowWaterVariable::MomentumY), [0.0; 8], "still along y");
    assert_eq!(initial.gravity().to_bits(), 9.8_f64.to_bits(), "g");
    assert_eq!(initial.boundary(), Boundary::Periodic, "the boundary");
    let case = lake.case();
    assert_eq!(case.end_time().to_bits(), 0.25_f64.to_bits(), "the end time");
    let cells: Vec<u32> = case.initials().iter().map(|start| start.cells().value()).collect();
    assert_eq!(cells, [32, 64, 128], "the resolutions");
}

// Goal: a lake may be exactly half as deep over its bed as its level. Method: the step of height
// 3/10 under the level 6/10, which is twice 3/10 in `f64` too, so that the depth 3/10 is exact.
#[test]
fn a_lake_may_be_half_as_deep_as_its_level() {
    let lake = Lake { label: "half a lake", bed: LakeBed::Step, level: 0.6 };
    let initial = lake.initial(8);
    let depths = [0.6, 0.6, 0.3, 0.3, 0.6, 0.6, 0.6, 0.6];
    assert_eq!(initial.averages(ShallowWaterVariable::Depth), depths, "the depths");
}

// Goal: a lake that is anywhere less than half as deep as its level is refused, since
// `crate::thresholds::SHALLOW_WATER_LAKE_ROUNDING` is not derived for it. Method: the step of
// height 3/10 under the level ½, which leaves 2/10 over it and ½ elsewhere.
#[test]
#[should_panic(expected = "shoal: the water is at least half as deep as its level")]
fn a_lake_less_than_half_as_deep_is_refused() {
    let initial = Lake { label: "shoal", bed: LakeBed::Step, level: 0.5 }.initial(8);
    assert_eq!(initial.cells().value(), 8, "unreachable: the lake must be refused");
}

// Goal: a lake at rest has no unrest and nothing to name. Method: two cells, one over a bed.
#[test]
fn a_lake_at_rest_has_no_unrest() {
    let still = unrest([[5.0, 4.0], [0.0; 2], [0.0; 2], [0.0, 1.0]]);
    assert_eq!(still, (0.0_f64.to_bits(), String::new()), "h + b = η₀ and hu = hv = 0");
}

// Goal: a surface off its level is |h + b − η₀|/η₀ from rest. Method: h + b = 4 + 3 under the level
// 5 is 2 too high, 2/5 of the level, and 1 + 2 is as much too low; of two cells as far the first is
// named.
#[test]
fn a_surface_off_its_level_is_named() {
    let share = 0.4_f64.to_bits();
    let phrase = |cell: u32, value: &str| format!("h + b − η₀ of cell {cell} is {value}");
    let raised = unrest([[5.0, 4.0], [0.0; 2], [0.0; 2], [0.0, 3.0]]);
    assert_eq!(raised, (share, phrase(1, "2e0")), "the second cell is too high");
    let both = unrest([[1.0, 4.0], [0.0; 2], [0.0; 2], [2.0, 3.0]]);
    assert_eq!(both, (share, phrase(0, "-2e0")), "the first is too low by as much");
}

// Goal: a moving lake is |hu|/(η₀ √(gη₀)) from rest, over both momenta. Method: under the level 5
// the celerity is 7, so a momentum of 14 is 2 celerities, 2/5 of the level; with one along each
// axis the one along x is named, in its own cell.
#[test]
fn a_moving_lake_is_named() {
    let share = 0.4_f64.to_bits();
    let phrase = |cell: u32, value: &str| format!("hu/√(gη₀) of cell {cell} is {value}");
    let along_y = unrest([[5.0; 2], [0.0; 2], [0.0, -14.0], [0.0; 2]]);
    assert_eq!(along_y, (share, phrase(1, "-2e0")), "along y");
    let both = unrest([[5.0; 2], [0.0, 14.0], [14.0, 0.0], [0.0; 2]]);
    assert_eq!(both, (share, phrase(1, "2e0")), "along x first");
}

// Goal: after n steps a lake may be K n from rest, with K = 6ε a stage
// (`crate::thresholds::SHALLOW_WATER_LAKE_ROUNDING`), and no further. Method: the level 1, whose
// water rises by 6ε a step for a method of one stage and by 12ε for one of two stages keeps the
// bound exactly in both steps; one ε more breaks it in the first. All of it is exact.
#[test]
fn a_lake_may_reach_the_bound_and_not_pass_it() {
    let single = Method::DonorCellForwardEuler;
    let double = Method::Plm { limiter: Limiter::Minmod, integrator: SspRungeKutta::Two };
    assert_eq!(risen::<6>(single), Ok(()), "at the bound of one stage");
    assert_eq!(risen::<12>(double), Ok(()), "at the bound of two stages");
    let (largest, allowed) = (7.0 * f64::EPSILON, 6.0 * f64::EPSILON);
    let line = format!(
        "ERROR lake-at-rest: lake over a step, N = 32, along x: after step 1 h + b − η₀ of cell 0 \
         is {largest:e}, {largest:e} of the level 1, above {allowed:e} for donor cell with forward \
         Euler"
    );
    let failure = risen::<7>(single).expect_err("the lake is past the bound");
    assert_eq!(failure.to_string(), line, "one stage");
    let past = risen::<13>(double).expect_err("the lake is past the bound of two stages");
    assert!(past.message.contains("after step 1 h + b − η₀ of cell 0 is "), "{past}");
}
