//! What the contract of a run in a box needs to know of each system: its face frames, which states
//! are admissible, its signal speeds along an axis, and the scales of its totals.
//!
//! Each reads the averages with the functions of the 1D contracts (`crate::checks::euler`,
//! `crate::checks::shallow_water`), one axis at a time.

use core::fmt;
use core::marker::PhantomData;

use super::{BoxProblem, BoxSystem, Euler, Grid, Setting, ShallowWater};
use crate::checks::contracts::Variable;
use crate::checks::symmetry::Mirror;
use crate::checks::{euler, shallow_water};
use crate::contract::{
    Axis, Courant, EulerVariable, ShallowWaterVariable, row_among, shallow_water_row,
};
use crate::thresholds::{
    EULER_SPEED_ROUNDING, MULTI_AXIS_CONSERVATION_CONSTANT_EULER,
    MULTI_AXIS_CONSERVATION_CONSTANT_SHALLOW_WATER, SHALLOW_WATER_SPEED_ROUNDING,
};

/// The largest signal speed along one axis of a state.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Signal {
    /// The speed s = max(|ū| + c).
    pub(crate) speed: f64,
    /// How far a correct scheme's own value of it may lie from it by round-off.
    pub(crate) slack: f64,
}

/// A system in the terms that the checks of a box are written in.
pub(crate) trait Laws: BoxSystem {
    /// The largest of each quantity over a set of states, seen along one axis.
    type Extent: Copy + fmt::Debug;

    /// The variables of [`BoxSystem::VARIABLES`], as the shared checks read them.
    const READ_AS: &'static [Variable];

    /// The conservation constant of one donor-cell step along every axis.
    const CONSERVATION_CONSTANT: f64;

    /// The variables in the face frame of `axis`, in the order of [`BoxSystem::VARIABLES`], which
    /// is that along x.
    fn in_frame(axis: Axis) -> Box<[Self::Variable]>;

    /// The first cell of `averages` that is not admissible, as a phrase for an `ERROR` line, for
    /// the system's constant, γ or g.
    fn inadmissible_cell(averages: &[f64], constant: f64) -> Option<String>;

    /// The extent of the states of `averages` along `axis`.
    fn extent(averages: &[f64], axis: Axis, constant: f64) -> Self::Extent;

    /// The larger of each quantity of the two extents of `pair`, which are along one axis.
    fn joined(pair: [&Self::Extent; 2]) -> Self::Extent;

    /// The largest signal speed along the axis of `extent`.
    fn signal(extent: &Self::Extent) -> Signal;

    /// The scale per cell of the total of each variable, from the extents along each of
    /// [`BoxSystem::AXES`].
    fn scales(extents: &[Self::Extent], constant: f64) -> Box<[f64]>;

    /// Whether each total of a periodic run from `averages` stays as it is: all but the momenta
    /// over a bed that is not flat, which pushes the water.
    fn kept(averages: &[f64]) -> Box<[bool]>;

    /// Sets up a run on `grid`, asserting that the system can run along its active axes, a Courant
    /// number in (0, 1], and that every cell of `averages` is finite and admissible.
    fn problem(grid: Grid, setting: Setting, averages: Box<[f64]>) -> BoxProblem<Self> {
        let Setting { constant, courant, .. } = setting;
        assert!(courant > 0.0, "the Courant number {courant} is positive");
        assert!(courant <= 1.0, "the Courant number {courant} is at most 1");
        let runs = grid.active().iter().all(|axis| Self::AXES.contains(axis));
        assert!(runs, "{} does not run along every active axis of {grid} cells", Self::SYSTEM);
        let values = Self::VARIABLES.len() * grid.cells().to_usize();
        assert_eq!(averages.len(), values, "every variable has an average in every cell");
        assert!(averages.iter().all(|average| average.is_finite()), "the data is finite");
        let inadmissible = Self::inadmissible_cell(&averages, constant);
        assert_eq!(inadmissible, None, "the initial data is admissible");
        BoxProblem { grid, setting, averages, system: PhantomData }
    }

    /// `problem` at the Courant number `courant`.
    fn stepped_at(problem: &BoxProblem<Self>, Courant(courant): Courant) -> BoxProblem<Self> {
        assert!(courant > 0.0, "the Courant number {courant} is positive");
        let kept =
            problem.averages.len() == Self::VARIABLES.len() * problem.grid.cells().to_usize();
        assert!(kept, "every variable has an average in every cell");
        let setting = Setting { courant, ..problem.setting };
        Self::problem(problem.grid, setting, problem.averages.clone())
    }

    /// Data that varies along x, `averages`, turned to lie along `axis` by the cyclic permutation
    /// of the axes that takes x to it, its cells in the order they are in.
    fn turned(averages: &[f64], axis: Axis) -> Box<[f64]> {
        let frame = Self::in_frame(axis);
        assert_eq!(frame.len(), Self::VARIABLES.len(), "a face frame holds every variable");
        let turned: Box<[f64]> = Self::VARIABLES
            .iter()
            .flat_map(|variable| {
                let mut pairs = frame.iter().zip(Self::VARIABLES);
                let Some((_, source)) = pairs.find(|(target, _)| *target == variable) else {
                    unreachable!("a face frame holds every variable")
                };
                row_among(averages, Self::VARIABLES, *source)
            })
            .copied()
            .collect();
        assert_eq!(turned.len(), averages.len(), "the turn keeps the averages");
        turned
    }
}

impl Laws for Euler {
    type Extent = euler::Extent;

    const CONSERVATION_CONSTANT: f64 = MULTI_AXIS_CONSERVATION_CONSTANT_EULER;
    const READ_AS: &'static [Variable] = &[
        Variable { name: "ρ", mirror: Mirror::Kept },
        Variable { name: "ρu along x", mirror: Mirror::NegatedAlong(Axis::AlongX) },
        Variable { name: "ρu along y", mirror: Mirror::NegatedAlong(Axis::AlongY) },
        Variable { name: "ρu along z", mirror: Mirror::NegatedAlong(Axis::AlongZ) },
        Variable { name: "E", mirror: Mirror::Kept },
    ];

    fn in_frame(axis: Axis) -> Box<[EulerVariable]> {
        Box::new(EulerVariable::in_frame(axis))
    }

    /// The cells are read in the face frame of every axis, as the extents read them, since the
    /// pressure depends in its last digits on the order in which the momenta are summed.
    fn inadmissible_cell(averages: &[f64], constant: f64) -> Option<String> {
        assert!(constant > 1.0, "the γ-law has γ above 1");
        assert!(!averages.is_empty(), "a run has at least one cell");
        Self::AXES.iter().find_map(|axis| euler::inadmissible_cell(averages, *axis, constant))
    }

    fn extent(averages: &[f64], axis: Axis, constant: f64) -> euler::Extent {
        euler::Extent::spanning(averages, axis, constant)
    }

    fn joined([own, new]: [&euler::Extent; 2]) -> euler::Extent {
        own.joined(new)
    }

    fn signal(extent: &euler::Extent) -> Signal {
        let euler::Extent { speed, width, .. } = *extent;
        assert!(speed > 0.0, "a gas has a sound speed");
        assert!(width >= speed, "E/e is at least 1");
        Signal { speed, slack: EULER_SPEED_ROUNDING * width }
    }

    fn scales(extents: &[euler::Extent], constant: f64) -> Box<[f64]> {
        let [along_x, along_y, along_z] = extents else {
            unreachable!("a gas has an extent along each of three axes")
        };
        let speeds = [along_x.speed, along_y.speed, along_z.speed];
        let [square_x, square_y, square_z] = speeds.map(|speed| speed * speed);
        let motion = square_x + square_y + square_z;
        let (density, pressure) = (along_x.density, along_x.pressure);
        assert!(density > 0.0, "a gas has mass");
        assert!(constant > 1.0, "the γ-law has γ above 1");
        let [momentum_x, momentum_y, momentum_z] = speeds.map(|speed| density * speed);
        let energy = pressure / (constant - 1.0) + density * motion;
        Box::new([density, momentum_x, momentum_y, momentum_z, energy])
    }

    fn kept(averages: &[f64]) -> Box<[bool]> {
        assert!(!averages.is_empty(), "a run has at least one cell");
        let whole = averages.len().is_multiple_of(Self::VARIABLES.len());
        assert!(whole, "each variable of a gas has every cell");
        Box::new([true; 5])
    }
}

impl Laws for ShallowWater {
    type Extent = shallow_water::Extent;

    const CONSERVATION_CONSTANT: f64 = MULTI_AXIS_CONSERVATION_CONSTANT_SHALLOW_WATER;
    const READ_AS: &'static [Variable] = &[
        Variable { name: "h", mirror: Mirror::Kept },
        Variable { name: "hu along x", mirror: Mirror::NegatedAlong(Axis::AlongX) },
        Variable { name: "hu along y", mirror: Mirror::NegatedAlong(Axis::AlongY) },
        Variable { name: "b", mirror: Mirror::Kept },
    ];

    fn in_frame(axis: Axis) -> Box<[ShallowWaterVariable]> {
        Box::new(ShallowWaterVariable::in_frame(axis))
    }

    fn inadmissible_cell(averages: &[f64], constant: f64) -> Option<String> {
        assert!(constant > 0.0, "g is positive");
        assert!(!averages.is_empty(), "a run has at least one cell");
        shallow_water::inadmissible_cell(averages)
    }

    fn extent(averages: &[f64], axis: Axis, constant: f64) -> shallow_water::Extent {
        shallow_water::Extent::spanning(averages, axis, constant)
    }

    fn joined([own, new]: [&shallow_water::Extent; 2]) -> shallow_water::Extent {
        own.joined(new)
    }

    fn signal(extent: &shallow_water::Extent) -> Signal {
        let shallow_water::Extent { speed, depth, .. } = *extent;
        assert!(depth > 0.0, "an admissible state has water");
        assert!(speed > 0.0, "and so a celerity");
        Signal { speed, slack: SHALLOW_WATER_SPEED_ROUNDING * speed }
    }

    fn scales(extents: &[shallow_water::Extent], constant: f64) -> Box<[f64]> {
        let [along_x, along_y] = extents else {
            unreachable!("water has an extent along each of two axes")
        };
        let (depth, bed) = (along_x.depth, along_x.bed);
        assert!(constant > 0.0, "g is positive");
        assert!(depth > 0.0, "an admissible run has water");
        let [momentum_x, momentum_y] =
            [along_x, along_y].map(|extent| extent.speed * (depth + bed));
        Box::new([depth, momentum_x, momentum_y, bed])
    }

    fn kept(averages: &[f64]) -> Box<[bool]> {
        let bed = shallow_water_row(averages, ShallowWaterVariable::Bed);
        let first = bed.first().expect("the bed has at least one cell");
        assert!(first.is_finite(), "the bed's height {first} is finite");
        assert_eq!(averages.len(), Self::VARIABLES.len() * bed.len(), "of four variables");
        let flat = bed.iter().all(|height| (height - first).abs() <= 0.0);
        Box::new([true, flat, flat, true])
    }
}
