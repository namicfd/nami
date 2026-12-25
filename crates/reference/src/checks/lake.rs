//! The lake at rest, the check that a shallow water row's claim to be well balanced selects
//! (ADR-0007, the invariants tier; ADR-0042, point 1).
//!
//! Still water with a level surface, u = v = 0 and h + b = η₀, is a steady solution over any bed
//! that it covers: the pressure's gradient balances the bed's force. A scheme that takes the two
//! apart balances them only up to its truncation error, and sets the lake in motion. The check sets
//! up its own runs, so it does not read the cases that it is given with the other checks: two beds
//! under two levels each ([`LAKES`]).

use base::index::CellCount;

use super::shallow_water::SteppedShallowWater;
use super::steps::each_step;
use super::{Case, Check, Contract, Failure};
use crate::advection::{Profile, Shape, initial};
use crate::checks::euler::square_root;
use crate::contract::{
    Boundary, Method, ShallowWaterInitial, ShallowWaterScheme, ShallowWaterVariable,
    shallow_water_row,
};
use crate::thresholds::SHALLOW_WATER_LAKE_ROUNDING;

/// The gravitational acceleration g of the lakes, that of the M3 plan's problems.
pub(crate) const LAKE_GRAVITY: f64 = 9.8;

/// The end time of the lakes' runs, that of the M3 plan's smooth problems.
const LAKE_END_TIME: f64 = 0.25;

/// The resolutions of the lakes' runs.
const LAKE_RESOLUTIONS: [u32; 3] = [32, 64, 128];

/// The bed of a lake.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LakeBed {
    /// The smooth bump ⅜ · 16x²(1 − x)².
    Bump,
    /// A block of height 3/10 on [¼, ½), and 0 elsewhere: a step up and one down.
    Step,
}

/// A lake at rest.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Lake {
    /// The name in an `ERROR` line.
    label: &'static str,
    /// The bed.
    pub(crate) bed: LakeBed,
    /// The level η₀ of the surface, above every bed.
    pub(crate) level: f64,
}

/// The lakes of the check. Neither ⅜ nor 3/10 of a bed leaves less than half the level's depth
/// over it, at which `crate::thresholds::SHALLOW_WATER_LAKE_ROUNDING` is derived.
pub(crate) const LAKES: [Lake; 4] = [
    Lake { label: "lake over a bump", bed: LakeBed::Bump, level: 1.0 },
    Lake { label: "shallow lake over a bump", bed: LakeBed::Bump, level: 0.75 },
    Lake { label: "lake over a step", bed: LakeBed::Step, level: 1.0 },
    Lake { label: "shallow lake over a step", bed: LakeBed::Step, level: 0.7 },
];

impl LakeBed {
    /// The bed's averages on `cells` cells, a multiple of 4.
    pub(crate) fn averages(self, cells: u32) -> Box<[f64]> {
        assert!(cells.is_multiple_of(4), "the step's ends are cell edges");
        let bed: Box<[f64]> = match self {
            Self::Bump => initial(Profile { shape: Shape::Smooth, rotation: 0 }, cells)
                .averages()
                .iter()
                .map(|average| 0.375 * average)
                .collect(),
            Self::Step => (0..cells)
                .map(|cell| if (cells..2 * cells).contains(&(4 * cell)) { 0.3 } else { 0.0 })
                .collect(),
        };
        assert_eq!(CellCount::from_usize(bed.len()).value(), cells, "one average per cell");
        assert!(bed.iter().all(|height| (0.0..0.4).contains(height)), "every lake covers the bed");
        bed
    }
}

impl Lake {
    /// The lake on `cells` cells of a periodic grid.
    pub(crate) fn initial(&self, cells: u32) -> ShallowWaterInitial {
        let bed = self.bed.averages(cells);
        let depth: Box<[f64]> = bed.iter().map(|height| self.level - height).collect();
        let submerged = depth.iter().all(|height| *height >= 0.5 * self.level);
        assert!(submerged, "{}: the water is at least half as deep as its level", self.label);
        let still: Box<[f64]> = bed.iter().map(|_height| 0.0).collect();
        assert_eq!(still.len(), depth.len(), "every cell is at rest");
        let rows = [depth, still.clone(), still, bed];
        ShallowWaterInitial::new(LAKE_GRAVITY, Boundary::Periodic, rows)
    }

    /// The lake at each of [`LAKE_RESOLUTIONS`].
    pub(crate) fn case(&self) -> Case<ShallowWaterInitial> {
        assert!(self.level > 0.0, "a lake has water");
        let initials = LAKE_RESOLUTIONS.map(|cells| self.initial(cells));
        assert_eq!(initials.len(), LAKE_RESOLUTIONS.len(), "every resolution runs");
        Case::new(self.label, LAKE_END_TIME, initials.into())
    }

    /// How far the lake with `averages` is from rest: the larger of max |h + b − η₀|/η₀ and
    /// max |hu|/(η₀ √(gη₀)) over both momenta, with the phrase of an `ERROR` line that names it. A
    /// NaN is never seen: finite first fails it.
    pub(crate) fn unrest(&self, averages: &[f64]) -> (f64, String) {
        let row = |variable| shallow_water_row(averages, variable);
        let depth_and_bed =
            row(ShallowWaterVariable::Depth).iter().zip(row(ShallowWaterVariable::Bed));
        let surface = depth_and_bed
            .enumerate()
            .map(|(cell, (depth, bed))| (cell, "h + b − η₀", depth + bed - self.level));
        let momenta = [ShallowWaterVariable::MomentumX, ShallowWaterVariable::MomentumY];
        let speed = square_root(LAKE_GRAVITY * self.level);
        assert!(speed > 0.0, "a lake has a celerity");
        let motion = momenta.into_iter().flat_map(|variable| {
            row(variable)
                .iter()
                .enumerate()
                .map(move |(cell, average)| (cell, "hu/√(gη₀)", average / speed))
        });
        let nothing = (0.0, String::new());
        let (largest, phrase) =
            surface.chain(motion).fold(nothing, |worst, (cell, name, value)| {
                let distance = value.abs() / self.level;
                if distance > worst.0 {
                    (distance, format!("{name} of cell {cell} is {value:e}"))
                } else {
                    worst
                }
            });
        assert!(largest >= 0.0, "a magnitude is not negative");
        (largest, phrase)
    }
}

/// Every lake stays at rest: after every step n, |h + b − η₀| ≤ K n η₀ and |hu| ≤ K n η₀ √(gη₀) in
/// every cell, for both momenta, with K = `crate::thresholds::SHALLOW_WATER_LAKE_ROUNDING` times
/// the stages of `method`.
pub(super) fn at_rest<S: ShallowWaterScheme>(method: Method) -> Result<(), Failure> {
    assert!(method.stages() >= 1, "a step has a stage");
    for lake in &LAKES {
        let case = lake.case();
        assert!(!case.initials().is_empty(), "every lake runs");
        for start in case.initials() {
            stays_at_rest::<S>(lake, &case, start, method)?;
        }
    }
    Ok(())
}

/// [`at_rest`] for the run of `lake` from `start`, one of the initial data of `case`.
fn stays_at_rest<S: ShallowWaterScheme>(
    lake: &Lake,
    case: &Case<ShallowWaterInitial>,
    start: &ShallowWaterInitial,
    method: Method,
) -> Result<(), Failure> {
    let check = Check::LakeAtRest { method };
    let unit = SHALLOW_WATER_LAKE_ROUNDING * f64::from(method.stages());
    assert!(unit > 0.0, "a scheme rounds");
    for problem in SteppedShallowWater::<S>::problems(start) {
        let reached = each_step::<SteppedShallowWater<S>, _>(
            case,
            &problem,
            check,
            |stride, averages, context| {
                let allowed = unit * f64::from(stride.driven);
                let (largest, phrase) = lake.unrest(averages);
                if largest <= allowed {
                    return Ok(());
                }
                let message = format!(
                    "{context}: after step {} {phrase}, {largest:e} of the level {}, above \
                     {allowed:e} for {method}",
                    stride.driven, lake.level,
                );
                Err(Failure { check, message })
            },
        )?;
        assert!(reached.is_finite(), "each step ends at a finite time");
        if reached < case.end_time() {
            let context = SteppedShallowWater::<S>::describe(&problem, case.label());
            let message = format!(
                "{context}: the run stops at t = {reached}, not at the end time {}",
                case.end_time(),
            );
            return Err(Failure { check, message });
        }
    }
    Ok(())
}
