//! The runs of the checks of a box: the periodic data that varies along every active axis, the 1D
//! problems and the planes to embed and to turn, the uniform flows and the lakes over a hill.

use base::index::CellCount;

use super::systems::Laws;
use super::{BoxProblem, BoxSystem, Euler, Grid, Setting, ShallowWater, checks, courant_of, part};
use crate::advection::{Profile, Shape, exact_cell_averages};
use crate::checks::Case;
use crate::checks::lake::{LAKE_END_TIME, LAKE_GRAVITY, LAKES, Lake};
use crate::combinations::Row;
use crate::contract::{
    Axis, Boundary, Courant, EulerInitial, InitialAverages, ShallowWaterInitial,
};
use crate::euler::smooth as euler_smooth;
use crate::shallow_water::smooth as water_smooth;
use crate::{euler, shallow_water};

/// The end time of the periodic runs, of the planes and of the uniform flows.
const END_TIME: f64 = 0.125;

/// The ratio of specific heats γ of the gas, that of the M2 plan's problems.
const GAMMA: f64 = 1.4;

/// The gravitational acceleration g of every run of the water in a box.
const GRAVITY: f64 = LAKE_GRAVITY;

/// The grids of the runs in 2D: the first has its smallest cells along x and the second along y, so
/// that each axis sets the time step on one of them.
const GRIDS_TWO: [[u32; 3]; 2] = [[32, 16, 1], [32, 64, 1]];

/// The grids of the runs in 3D, whose smallest cells lie along x and along z.
const GRIDS_THREE: [[u32; 3]; 2] = [[16, 8, 4], [8, 16, 32]];

/// The grid of the planes that are embedded and turned, with at least 8 times the transverse cells
/// of a box along each axis, and of the uniform water.
const GRID_PLANE: [u32; 3] = [32, 32, 1];

/// The grid of the uniform gas.
const GRID_SPACE: [u32; 3] = [16, 8, 4];

/// One initial state with the time that its run ends at.
#[derive(Clone, Debug)]
pub(super) struct Start<E> {
    /// The problem's name in an `ERROR` line.
    pub(super) label: &'static str,
    /// The end time.
    pub(super) end_time: f64,
    /// The problem.
    pub(super) problem: BoxProblem<E>,
}

/// Every run of the checks of one row.
#[derive(Clone, Debug)]
pub(super) struct Suite<E> {
    /// The Courant number of the runs with two active axes, then, for a system with a third axis,
    /// with three.
    courants: Box<[Courant]>,
    /// The periodic data that varies along every active axis.
    pub(super) cases: Box<[Case<BoxProblem<E>>]>,
    /// The 1D problems, along x.
    pub(super) lines: Box<[Start<E>]>,
    /// The planes, along x and y: for a system with a third axis.
    pub(super) planes: Box<[Start<E>]>,
    /// The uniform flow.
    pub(super) uniform: Start<E>,
    /// The lakes over a hill: for a system with a bed.
    pub(super) lakes: Box<[(Lake, Case<BoxProblem<E>>)]>,
}

impl<E: Laws> Suite<E> {
    /// The axes of the boxes that hold a problem of fewer axes: the first two of the system's, and
    /// all three for a system that has them.
    pub(super) fn boxes(&self) -> impl Iterator<Item = &'static [Axis]> {
        assert!(E::AXES.len() >= 2, "{} runs along several axes", E::SYSTEM);
        assert_eq!(self.courants.len(), E::AXES.len() - 1, "each number of axes has its ν");
        [2, 3].into_iter().filter_map(|active| E::AXES.get(..active))
    }

    /// The Courant number of a run with the active axes `active`, two or three.
    pub(super) fn courant(&self, active: &[Axis]) -> Courant {
        assert!(active.len() >= 2, "the runs have several active axes");
        assert!(active.len() <= E::AXES.len(), "{} has the axes", E::SYSTEM);
        assert_eq!(self.courants.len(), E::AXES.len() - 1, "each number of axes has its ν");
        *self.courants.get(active.len() - 2).expect("each number of axes has its ν")
    }
}

/// Along each axis of `grid`, the averages of the smooth profile 16 x² (1 − x)², moved by
/// `quarters` quarters of the axis; over an inactive axis its mean 8/15. A profile moved by one
/// quarter or by three is not its own mirror image.
fn profiles(grid: Grid, quarters: [u32; 3]) -> [Box<[f64]>; 3] {
    assert!(quarters.iter().all(|moved| *moved < 4), "a move is by less than the axis");
    let rows = Axis::ALL.map(|axis| -> Box<[f64]> {
        let cells = grid.along(axis);
        if cells == 1 {
            return Box::new([8.0 / 15.0]);
        }
        let rotation = part(quarters, axis) * cells.div_euclid(4);
        let smooth = Profile { shape: Shape::Smooth, rotation };
        exact_cell_averages(smooth, CellCount::new(cells), 0.0)
    });
    let within = rows.iter().flatten().all(|average| (0.0..=1.0).contains(average));
    assert!(within, "0 ≤ 16x²(1 − x)² ≤ 1");
    rows
}

/// The state of each cell of `grid`, one variable after another, from `state` of the cell's
/// `values`: one along each axis, of the rows `along`.
fn field<F, const VARIABLES: usize>(grid: Grid, along: &[Box<[f64]>; 3], state: F) -> Box<[f64]>
where
    F: Fn([f64; 3]) -> [f64; VARIABLES],
{
    let [row_x, row_y, row_z] = along;
    let cells: Box<[[f64; VARIABLES]]> = row_z
        .iter()
        .flat_map(|upper| {
            row_y
                .iter()
                .flat_map(move |middle| row_x.iter().map(move |low| [*low, *middle, *upper]))
        })
        .map(state)
        .collect();
    assert_eq!(CellCount::from_usize(cells.len()), grid.cells(), "each cell has a state");
    let averages: Box<[f64]> = (0..VARIABLES)
        .flat_map(|variable| {
            cells.iter().map(move |cell| *cell.get(variable).expect("a state has each variable"))
        })
        .collect();
    assert_eq!(averages.len(), VARIABLES * cells.len(), "each variable has every cell");
    assert!(averages.iter().all(|average| average.is_finite()), "each average is finite");
    averages
}

/// 1 in the cells of the second quarter of each active axis of `grid` and 0 in the others: the
/// block that the runs with jumps start from. Along an inactive axis 1.
fn block(grid: Grid) -> [Box<[f64]>; 3] {
    let rows = Axis::ALL.map(|axis| -> Box<[f64]> {
        let cells = grid.along(axis);
        let inside = |cell: u32| cells == 1 || (cells..2 * cells).contains(&(4 * cell));
        (0..cells).map(|cell| if inside(cell) { 1.0 } else { 0.0 }).collect()
    });
    assert!(rows.iter().all(|row| row.contains(&1.0)), "the block has cells along each axis");
    assert!(rows.iter().any(|row| row.contains(&0.0)), "and does not fill the box");
    rows
}

/// The conserved variables of the gas with ρ, u, v, w and p.
fn gas([density, along, across, upward, pressure]: [f64; 5]) -> [f64; 5] {
    assert!(density > 0.0, "a gas has mass");
    assert!(pressure > 0.0, "and pressure");
    let kinetic = 0.5 * density * (along * along + across * across + upward * upward);
    let energy = pressure / (GAMMA - 1.0) + kinetic;
    [density, density * along, density * across, density * upward, energy]
}

/// The conserved variables of the water with h, u, v and b.
fn water([depth, along, across, bed]: [f64; 4]) -> [f64; 4] {
    assert!(depth > 0.0, "the bed is covered");
    assert!(bed.is_finite(), "the bed has a height");
    [depth, depth * along, depth * across, bed]
}

/// The smooth gas on `grid`: every variable varies along every active axis, and the velocity has a
/// component along each axis.
fn smooth_gas(grid: Grid) -> Box<[f64]> {
    let averages = field(grid, &profiles(grid, [1, 1, 1]), |[low, middle, upper]| {
        let bump = low * middle * upper;
        let velocity = [0.25 + 0.5 * middle, 0.5 - 0.25 * low, 0.25 * upper - 0.5 * low];
        let [u, second, third] = velocity;
        gas([1.0 + 0.5 * bump, u, second, third, 1.0 + 0.25 * low * (1.0 - middle * upper)])
    });
    let [first, last] = [averages.first(), averages.get(grid.cells().to_usize() - 1)];
    assert!(first.is_some(), "the gas has cells");
    assert_ne!(first, last, "it varies");
    averages
}

/// A block of dense gas at pressure 1 in a thin one at 1/10, both in shear.
fn block_of_gas(grid: Grid) -> Box<[f64]> {
    let averages = field(grid, &block(grid), |[low, middle, upper]| {
        if low * middle * upper > 0.5 {
            gas([1.0, 0.0, 0.5, -0.25, 1.0])
        } else {
            gas([0.125, 0.25, -0.25, 0.5, 0.1])
        }
    });
    let row = averages.get(..grid.cells().to_usize()).expect("the density comes first");
    assert!(row.contains(&1.0), "the block has cells");
    assert!(row.iter().any(|average| *average < 1.0), "and so has what is around it");
    averages
}

/// Smooth water over a hill, neither its own mirror image along any axis.
fn smooth_water(grid: Grid) -> Box<[f64]> {
    let beds = field(grid, &profiles(grid, [3, 1, 0]), |[low, middle, _]| [0.25 * low * middle]);
    let mut averages = field(grid, &profiles(grid, [1, 1, 0]), |[low, middle, _]| {
        let depth = 1.0 + 0.25 * low * (1.0 - middle);
        water([depth, 0.25 + 0.5 * middle, 0.5 - 0.25 * low, 0.0])
    });
    let cells = grid.cells().to_usize();
    let bed = averages.chunks_exact_mut(cells).last().expect("the bed comes last");
    bed.copy_from_slice(&beds);
    assert_eq!(averages.len(), 4 * beds.len(), "each cell has four variables");
    assert!(beds.iter().any(|height| *height > 0.0), "the hill has a height");
    averages
}

/// A block of deep water in shallow water, both in shear, over a flat bed that is not at 0.
fn block_of_water(grid: Grid) -> Box<[f64]> {
    let averages = field(grid, &block(grid), |[low, middle, _]| {
        if low * middle > 0.5 {
            water([1.0, 0.25, 0.5, 0.25])
        } else {
            water([0.5, 0.0, -0.25, 0.25])
        }
    });
    let row = averages.get(..grid.cells().to_usize()).expect("the depth comes first");
    assert!(row.contains(&1.0), "the block has cells");
    assert!(row.iter().any(|average| *average < 1.0), "and so has what is around it");
    averages
}

/// Uniform gas that moves along every axis, whose conserved averages SSP-RK3 returns exactly
/// (`super::bitwise::uniform_flow`).
fn uniform_gas(grid: Grid) -> Box<[f64]> {
    field(grid, &block(grid), |_| gas([0.7, 1.0, 0.5, 0.25, 1.0]))
}

/// Uniform water that moves along both axes over a flat bed, chosen as [`uniform_gas`] is.
fn uniform_water(grid: Grid) -> Box<[f64]> {
    field(grid, &block(grid), |_| water([1.0, 0.3, 0.7, 0.1]))
}

/// What the periodic runs of one row have in common.
#[derive(Clone, Copy, Debug)]
struct Common<'row> {
    /// The system's constant, γ or g.
    constant: f64,
    /// The row, whose Courant limit for the active axes sets the Courant number.
    row: &'row Row,
}

impl Common<'_> {
    /// The periodic problem from `averages` on `grid`, at the row's Courant number for its axes.
    fn problem<E: Laws>(&self, grid: Grid, averages: Box<[f64]>) -> BoxProblem<E> {
        let active = CellCount::from_usize(grid.active().len()).value();
        assert!(active >= 2, "the data varies along several axes");
        let Courant(courant) = courant_of(self.row, active);
        assert!(courant < 1.0, "ν is below 1");
        assert!(self.constant > 0.0, "γ and g are positive");
        let setting = Setting { constant: self.constant, boundary: Boundary::Periodic, courant };
        E::problem(grid, setting, averages)
    }

    /// The case `label` of `state` on each of `grids`.
    fn case<E: Laws, F>(
        &self,
        label: &'static str,
        grids: [[u32; 3]; 2],
        state: F,
    ) -> Case<BoxProblem<E>>
    where
        F: Fn(Grid) -> Box<[f64]>,
    {
        assert!(!label.is_empty(), "a case has a name");
        let initials = grids.map(Grid::new).map(|grid| self.problem(grid, state(grid)));
        let [first, second] = &initials;
        assert_ne!(first.grid, second.grid, "the grids differ in the axis of their smallest cells");
        Case::new(label, END_TIME, initials.into())
    }

    /// One run `label` of `state` on the grid with `cells` along each axis.
    fn start<E: Laws, F>(&self, label: &'static str, cells: [u32; 3], state: F) -> Start<E>
    where
        F: Fn(Grid) -> Box<[f64]>,
    {
        assert!(!label.is_empty(), "a run has a name");
        let grid = Grid::new(cells);
        let problem = self.problem(grid, state(grid));
        assert_eq!(problem.grid, grid, "the run has the grid's cells");
        Start { label, end_time: END_TIME, problem }
    }
}

/// The 1D problem `label` along x of `averages`, all variables one after another, with `setting`.
fn line<E: Laws>(
    (label, end_time): (&'static str, f64),
    setting: Setting,
    averages: &[f64],
) -> Start<E> {
    assert!(end_time > 0.0, "{label} runs to a later time");
    let cells = CellCount::from_usize(averages.len().div_euclid(E::VARIABLES.len()));
    let grid = Grid::new([cells.value(), 1, 1]);
    assert_eq!(*grid.active(), [Axis::AlongX], "a line lies along x");
    Start { label, end_time, problem: E::problem(grid, setting, averages.into()) }
}

/// A Courant number to set up the 1D problems and the planes at, until a check gives them that of
/// the box it puts them in.
const COURANT_UNSET: f64 = 1.0;

impl Suite<Euler> {
    /// The runs of the Euler row `row`.
    pub(super) fn euler(row: &Row) -> Self {
        assert!(!checks(&row.properties).is_empty(), "the row selects checks");
        assert_eq!(row.properties.system, Euler::SYSTEM, "{} is an Euler row", row.combination);
        let common = Common { constant: GAMMA, row };
        Self {
            courants: Box::new([courant_of(row, 2), courant_of(row, 3)]),
            cases: Box::new([
                common.case("smooth gas", GRIDS_TWO, smooth_gas),
                common.case("block of gas", GRIDS_TWO, block_of_gas),
                common.case("smooth gas in space", GRIDS_THREE, smooth_gas),
                common.case("block of gas in space", GRIDS_THREE, block_of_gas),
            ]),
            lines: euler_lines(),
            planes: Box::new([
                common.start("smooth plane", GRID_PLANE, smooth_gas),
                common.start("block in a plane", GRID_PLANE, block_of_gas),
            ]),
            uniform: common.start("uniform gas", GRID_SPACE, uniform_gas),
            lakes: Box::new([]),
        }
    }
}

/// Every 1D problem of M2, on its coarsest grid: the Riemann problems with outflow boundaries and
/// the periodic one (`crate::euler::cases`), and the smooth waves (`crate::euler::smooth`).
fn euler_lines() -> Box<[Start<Euler>]> {
    let setting = |initial: &EulerInitial| Setting {
        constant: initial.gamma(),
        boundary: initial.boundary(),
        courant: COURANT_UNSET,
    };
    let cases = euler::cases();
    let riemann = cases.iter().map(|case| {
        let initial = case.initials().first().expect("a case has initial data");
        line((case.label(), case.end_time()), setting(initial), initial.values())
    });
    let waves = euler_smooth::SmoothWave::ALL.into_iter().map(|wave| {
        let coarsest = euler_smooth::RESOLUTIONS.iter().copied().min().expect("there are grids");
        let initial = euler_smooth::SmoothRun::new(wave, coarsest).initial();
        line((wave.label(), euler_smooth::END_TIME), setting(&initial), initial.values())
    });
    let lines: Box<[Start<Euler>]> = riemann.chain(waves).collect();
    assert_eq!(lines.len(), cases.len() + euler_smooth::SmoothWave::ALL.len(), "each problem");
    let outflow = lines.iter().any(|start| start.problem.setting.boundary == Boundary::Outflow);
    assert!(outflow, "some have outflow boundaries");
    lines
}

impl Suite<ShallowWater> {
    /// The runs of the shallow water row `row`.
    pub(super) fn shallow_water(row: &Row) -> Self {
        assert!(!checks(&row.properties).is_empty(), "the row selects checks");
        let system = ShallowWater::SYSTEM;
        assert_eq!(row.properties.system, system, "{} is a shallow water row", row.combination);
        let common = Common { constant: GRAVITY, row };
        Self {
            courants: Box::new([courant_of(row, 2)]),
            cases: Box::new([
                common.case("smooth water over a hill", GRIDS_TWO, smooth_water),
                common.case("block of water", GRIDS_TWO, block_of_water),
            ]),
            lines: shallow_water_lines(),
            planes: Box::new([]),
            uniform: common.start("uniform water", GRID_PLANE, uniform_water),
            lakes: LAKES.map(|lake| (lake, over_a_hill(&lake, common))).into(),
        }
    }
}

/// Every 1D problem of M3, on its coarsest grid: the Riemann problems with outflow boundaries and
/// the periodic one (`crate::shallow_water::cases`), the smooth solutions, two of them over a bed
/// (`crate::shallow_water::smooth`), and the lakes at rest ([`LAKES`]).
fn shallow_water_lines() -> Box<[Start<ShallowWater>]> {
    let setting = |initial: &ShallowWaterInitial| Setting {
        constant: initial.gravity(),
        boundary: initial.boundary(),
        courant: COURANT_UNSET,
    };
    let cases = shallow_water::cases();
    let riemann = cases.iter().map(|case| {
        let initial = case.initials().first().expect("a case has initial data");
        line((case.label(), case.end_time()), setting(initial), initial.values())
    });
    let waves = water_smooth::SmoothWave::ALL.into_iter().map(|wave| {
        let coarsest = water_smooth::RESOLUTIONS.iter().copied().min().expect("there are grids");
        let initial = water_smooth::SmoothRun::new(wave, coarsest).initial();
        line((wave.label(), wave.end_time()), setting(&initial), initial.values())
    });
    let lakes = LAKES.iter().map(|lake| {
        let case = lake.case();
        let coarsest = case.initials().first().expect("a lake has initial data");
        line((lake.label, LAKE_END_TIME), setting(coarsest), coarsest.values())
    });
    let lines: Box<[Start<ShallowWater>]> = riemann.chain(waves).chain(lakes).collect();
    let problems = cases.len() + water_smooth::SmoothWave::ALL.len() + LAKES.len();
    assert_eq!(lines.len(), problems, "each problem has its line");
    let outflow = lines.iter().any(|start| start.problem.setting.boundary == Boundary::Outflow);
    assert!(outflow, "some have outflow boundaries");
    lines
}

/// `lake` over the hill of its bed, on each of [`GRIDS_TWO`], for which
/// `crate::thresholds::SHALLOW_WATER_LAKE_ROUNDING` is derived.
fn over_a_hill(lake: &Lake, common: Common<'_>) -> Case<BoxProblem<ShallowWater>> {
    let initials = GRIDS_TWO.map(|cells| {
        let grid = Grid::new(cells);
        let [along_x, along_y, _] = cells;
        let hill = [lake.bed.averages(along_x), lake.bed.shares(along_y), Box::new([1.0])];
        let averages = field(grid, &hill, |[low, middle, _]| {
            let bed = low * middle;
            [lake.level - bed, 0.0, 0.0, bed]
        });
        let submerged = averages.iter().take(grid.cells().to_usize());
        let deep = submerged.into_iter().all(|depth| *depth >= 0.5 * lake.level);
        assert!(deep, "{}: the water is at least half as deep as its level", lake.label);
        common.problem(grid, averages)
    });
    assert!(lake.level > 0.0, "a lake has water");
    Case::new(lake.label, LAKE_END_TIME, initials.into())
}
