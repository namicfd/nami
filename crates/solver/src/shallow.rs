//! The example problem `shallow`: the shallow water equations over a bed, along x or y of the unit
//! cube (ADR-0037, ADR-0041).
//!
//! The state is the depth h of the water, its horizontal velocity and the height b of the bed,
//! under the gravity g = `shallow.gravity`. The velocity is (u, v), with u along the one active
//! axis and v along the other horizontal one, so that a problem is the same along both. z is the
//! vertical: the solver refuses it as the active axis. `mesh.boundary` chooses periodic or outflow
//! boundaries. `shallow.profile` names the initial state, one of the M3 plan's
//! (`docs/exec-plans/active/m3-shallow-water/plan.md`, The references and `m3-example`), with
//! φ = 16 x² (1 − x)²:
//!
//! - `dam break`: over the flat bed b = 0, the state of the `shallow.left_*` keys on [0, x₀) and
//!   that of the `shallow.right_*` keys on [x₀, 1), with x₀ = `shallow.jump`. It is meant for
//!   outflow boundaries;
//! - `lake over a bump`: water at rest, whose surface has the level h + b = 1, over the bed ⅜ φ;
//! - `lake over a step`: the same water over a block of height 3/10 on [¼, ½), and 0 elsewhere;
//! - `shear wave`: h = 1/g, so that the waves' speed c = √(gh) is 1, over b = 0, with u = ½ and v =
//!   φ. The exact solution moves v unchanged at the speed ½;
//! - `steady flow`: over a bump, h = (1 − φ/4)/g and hu = 0.3/g with v = 0. The bed follows from
//!   Bernoulli's relation, u²/2 + g (h + b) = const with b = 0 where φ = 0: g b = φ/4 − ½ 0.3² ((1
//!   − φ/4)⁻² − 1). The exact solution does not change.
//!
//! All but the dam break are meant for periodic boundaries.
//!
//! Each cell starts from the average over the cell of the conserved variables, h, hu, hv and b, not
//! of the primitive ones. No key has a default, so a configuration of another profile gives the
//! values of the dam break too.
//!
//! # What is refused
//!
//! Two active axes are a configuration error that names the keys of their cells: the solver runs
//! the shallow water equations along both x and y, but every profile here varies along one.
//!
//! A value that the problem cannot use is a configuration error that names its key: a gravity or a
//! depth that is not positive or lies outside [[`STATE_MIN`], [`STATE_MAX`]], a velocity whose
//! magnitude is above [`STATE_MAX`], and a jump outside the domain. Nothing raises a depth: a run
//! stops at the next stage or step that reads one that is not positive, and the state that a run
//! ends with is not checked (`crate::time_loop`, What catches a state that is not admissible).
//!
//! The problem lives here, not in `crates/solver/examples/shallow.rs`, so that the tests in
//! `crates/solver/tests/shallow_example.rs` run the example's own problem: a test cannot import an
//! example. The example's `main` hands [`Combinations`] to `crate::cli::main_compiled`.

use core::marker::PhantomData;

use base::index::{CellIndex, CellSliceMut};
use base::rows::RowPosition;
use kernels::reduce::sum_fixed;
use kernels::shallow_water::{
    ShallowWater, ShallowWaterConserved, ShallowWaterParameters, ShallowWaterPrimitive,
};
use kernels::system::{
    AdmissibleStates as _, Direction, EquationSystem as _, FaceFrame as _, Finite as _,
};
use mesh::block::{AxisGeometry, BlockMut};

use crate::cli::{
    self, Compiled, KEY_INTEGRATOR, KEY_OUTPUTS, KEY_RECONSTRUCTION, KEY_RIEMANN_SOLVER, Offer,
};
use crate::config::{Config, Key, Kind};
use crate::problem::{
    COMBINATIONS, Combination, Problem, ShallowWaterDonorCellHlle, ShallowWaterDonorCellLlf,
    ShallowWaterPlmMcHlleSspRk2, ShallowWaterPlmMcHlleSspRk3, ShallowWaterPlmMcLlfSspRk2,
    ShallowWaterPlmMcLlfSspRk3, ShallowWaterPlmMinmodHlleSspRk2, ShallowWaterPlmMinmodHlleSspRk3,
    ShallowWaterPlmMinmodLlfSspRk2, ShallowWaterPlmMinmodLlfSspRk3,
    ShallowWaterPlmVanLeerHlleSspRk2, ShallowWaterPlmVanLeerHlleSspRk3,
    ShallowWaterPlmVanLeerLlfSspRk2, ShallowWaterPlmVanLeerLlfSspRk3, Variables as _,
};
use crate::time_loop::{
    InitError, InitReason, KEY_BOUNDARY, KEY_BUDGET, KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z,
    KEY_COURANT, KEY_END, KEY_RUN_DIRECTORY, one_axis_check,
};

/// A key of the problem that holds a number.
const fn number(name: &'static str, meaning: &'static str) -> Key {
    Key { name, kind: Kind::Float, meaning, defines_problem: true }
}

/// The gravity g, positive.
pub const KEY_GRAVITY: Key = number("shallow.gravity", "the gravity, positive");

/// The initial state: `dam break`, one of the two lakes, `shear wave` or `steady flow`.
pub const KEY_PROFILE: Key = Key {
    name: "shallow.profile",
    kind: Kind::Text,
    meaning: "the initial state, `dam break`, `lake over a bump`, `lake over a step`, \
              `shear wave` or `steady flow`",
    defines_problem: true,
};

/// The position x₀ of the dam.
pub const KEY_JUMP: Key = number("shallow.jump", "the position of the dam, between 0 and 1");

/// The depth on the dam's left side.
pub const KEY_LEFT_DEPTH: Key =
    number("shallow.left_depth", "the depth on the dam's left side, positive");

/// The velocity u, along the active axis, on the dam's left side.
pub const KEY_LEFT_U: Key =
    number("shallow.left_u", "the velocity along the active axis on the dam's left side");

/// The velocity v, along the other horizontal axis, on the dam's left side.
pub const KEY_LEFT_V: Key =
    number("shallow.left_v", "the transverse velocity on the dam's left side");

/// The depth on the dam's right side.
pub const KEY_RIGHT_DEPTH: Key =
    number("shallow.right_depth", "the depth on the dam's right side, positive");

/// The velocity u, along the active axis, on the dam's right side.
pub const KEY_RIGHT_U: Key =
    number("shallow.right_u", "the velocity along the active axis on the dam's right side");

/// The velocity v, along the other horizontal axis, on the dam's right side.
pub const KEY_RIGHT_V: Key =
    number("shallow.right_v", "the transverse velocity on the dam's right side");

/// The keys of the solver, of the command line, of the scheme, and of the problem.
const SCHEMA: [Key; 21] = [
    KEY_CELLS_X,
    KEY_CELLS_Y,
    KEY_CELLS_Z,
    KEY_BOUNDARY,
    KEY_COURANT,
    KEY_END,
    KEY_BUDGET,
    KEY_RUN_DIRECTORY,
    KEY_OUTPUTS,
    KEY_RECONSTRUCTION,
    KEY_RIEMANN_SOLVER,
    KEY_INTEGRATOR,
    KEY_GRAVITY,
    KEY_PROFILE,
    KEY_JUMP,
    KEY_LEFT_DEPTH,
    KEY_LEFT_U,
    KEY_LEFT_V,
    KEY_RIGHT_DEPTH,
    KEY_RIGHT_U,
    KEY_RIGHT_V,
];

/// The largest gravity, depth and magnitude of a velocity.
///
/// At this bound the fluxes of an initial state lie far inside the range of `f64`: a momentum is at
/// most 10⁴⁰ and the bounds on the waves at a dam are a few times 10²⁰, so a momentum flux is a few
/// times 10⁶⁰. A value above it is an operating error, which the problem refuses.
pub const STATE_MAX: f64 = 1.0e20;

/// The least gravity and depth.
///
/// It keeps gh at 10⁻⁴⁰ or more, far above the subnormal numbers, where the bounds on the waves
/// can be far too wide (`kernels::shallow_water`, Rounding). The depth `h_RR` behind those bounds,
/// which divides by g, stays below 10⁶⁰.
pub const STATE_MIN: f64 = 1.0e-20;

/// The level η₀ of a lake's surface, above both beds.
const LAKE_LEVEL: f64 = 1.0;

/// The height of the bump under a lake, the factor of φ.
const BUMP_HEIGHT: f64 = 0.375;

/// The height of the block under a lake.
const STEP_HEIGHT: f64 = 0.3;

/// Where the block under a lake starts and ends.
const STEP: Edges = Edges { low: 0.25, high: 0.5 };

/// The velocity u of the shear wave, half the waves' speed.
const SHEAR_SPEED: f64 = 0.5;

/// The share of the depth 1/g that the steady flow loses over the crest of its bump.
const STEADY_DIP: f64 = 0.25;

/// The Froude number u/c of the steady flow where the bed is 0, with c = 1 there.
const STEADY_FROUDE: f64 = 0.3;

/// The nodes of the seven-point Gauss–Legendre rule on [−1, 1], from the lowest, each with half its
/// weight, so that the weights add up to 1.
///
/// The rule averages a polynomial of degree 13 or lower exactly, up to rounding.
const GAUSS_RULE: [(f64, f64); 7] = [
    (-0.949_107_912_342_758_5, 0.064_742_483_084_434_85),
    (-0.741_531_185_599_394_5, 0.139_852_695_744_638_32),
    (-0.405_845_151_377_397_2, 0.190_915_025_252_559_46),
    (0.0, 0.208_979_591_836_734_7),
    (0.405_845_151_377_397_2, 0.190_915_025_252_559_46),
    (0.741_531_185_599_394_5, 0.139_852_695_744_638_32),
    (0.949_107_912_342_758_5, 0.064_742_483_084_434_85),
];

/// The edges of a cell, or of another interval, along the active axis: it covers [`low`, `high`).
#[derive(Clone, Copy, Debug)]
struct Edges {
    /// The lower edge.
    low: f64,
    /// The upper edge, above the lower.
    high: f64,
}

/// A dam break: two constant states over the flat bed b = 0, which meet at x₀.
#[derive(Clone, Copy, Debug)]
struct DamBreak {
    /// The state on [0, x₀).
    left: ShallowWaterPrimitive,
    /// The state on [x₀, 1).
    right: ShallowWaterPrimitive,
    /// The position x₀ of the dam, inside (0, 1).
    jump: f64,
}

/// The initial state on [0, 1).
#[derive(Clone, Copy, Debug)]
enum Profile {
    /// Two constant states.
    DamBreak(DamBreak),
    /// The lake at rest over the smooth bump.
    LakeOverBump,
    /// The lake at rest over the block.
    LakeOverStep,
    /// The shear wave.
    ShearWave,
    /// The steady flow over a bump.
    SteadyFlow,
}

/// The shallow water equations along the active axis with the combination `C`, from the profile
/// that the configuration chooses.
#[derive(Debug)]
struct Chosen<C>(PhantomData<C>);

/// Every shallow water combination of `crate::problem::COMBINATIONS`, of which the configuration
/// chooses one, with the example's problem.
#[derive(Clone, Copy, Debug)]
pub struct Combinations;

impl Compiled for Combinations {
    const SCHEMA: &'static [Key] = &SCHEMA;

    fn offer_each<O: Offer>(&self, offer: &mut O) {
        // The offers below are one per shallow water entry of COMBINATIONS, whose type names start
        // with `ShallowWater`: a new one needs one here too.
        let shallow = COMBINATIONS.iter().filter(|name| name.starts_with("ShallowWater")).count();
        assert_eq!(shallow, 14, "the example offers every shallow water combination of the solver");
        assert!(cli::schema_holds_scheme_keys(&SCHEMA), "the configuration chooses the scheme");
        offer.offer(Chosen::<ShallowWaterDonorCellLlf>(PhantomData));
        offer.offer(Chosen::<ShallowWaterDonorCellHlle>(PhantomData));
        offer.offer(Chosen::<ShallowWaterPlmMinmodLlfSspRk2>(PhantomData));
        offer.offer(Chosen::<ShallowWaterPlmMinmodLlfSspRk3>(PhantomData));
        offer.offer(Chosen::<ShallowWaterPlmMinmodHlleSspRk2>(PhantomData));
        offer.offer(Chosen::<ShallowWaterPlmMinmodHlleSspRk3>(PhantomData));
        offer.offer(Chosen::<ShallowWaterPlmVanLeerLlfSspRk2>(PhantomData));
        offer.offer(Chosen::<ShallowWaterPlmVanLeerLlfSspRk3>(PhantomData));
        offer.offer(Chosen::<ShallowWaterPlmVanLeerHlleSspRk2>(PhantomData));
        offer.offer(Chosen::<ShallowWaterPlmVanLeerHlleSspRk3>(PhantomData));
        offer.offer(Chosen::<ShallowWaterPlmMcLlfSspRk2>(PhantomData));
        offer.offer(Chosen::<ShallowWaterPlmMcLlfSspRk3>(PhantomData));
        offer.offer(Chosen::<ShallowWaterPlmMcHlleSspRk2>(PhantomData));
        offer.offer(Chosen::<ShallowWaterPlmMcHlleSspRk3>(PhantomData));
    }
}

impl DamBreak {
    /// The dam break of `config`.
    ///
    /// # Errors
    ///
    /// [`InitReason::Configuration`], naming the key, for a value that is out of its range.
    fn read(config: &Config) -> Result<Self, InitError> {
        let left = ShallowWaterPrimitive {
            depth: positive_read(config, KEY_LEFT_DEPTH)?,
            velocity: [bounded_read(config, KEY_LEFT_U)?, bounded_read(config, KEY_LEFT_V)?],
            bed: 0.0,
        };
        let right = ShallowWaterPrimitive {
            depth: positive_read(config, KEY_RIGHT_DEPTH)?,
            velocity: [bounded_read(config, KEY_RIGHT_U)?, bounded_read(config, KEY_RIGHT_V)?],
            bed: 0.0,
        };
        let jump = config.float(KEY_JUMP.name);
        if jump <= 0.0 || jump >= 1.0 {
            return Err(refused(format!(
                "{} = {jump:?} is not inside the domain; set it above 0 and below 1",
                KEY_JUMP.name
            )));
        }
        assert!(jump > 0.0, "the left state has a part of the domain");
        assert!(jump < 1.0, "the right state has a part of the domain");
        Ok(Self { left, right, jump })
    }

    /// The average over `cell` of the conserved variables, in the frame of the active axis.
    ///
    /// A cell on one side of the dam has that side's state bit for bit. A cell that holds the dam
    /// has both, weighted by their shares. For some counts of cells an edge at the dam is rounded
    /// to just beside it, and the cell there holds a sliver of the other side.
    fn average(self, cell: Edges, parameters: ShallowWaterParameters) -> ShallowWaterConserved {
        let Self { left, right, jump } = self;
        for side in [left, right] {
            assert!(ShallowWater::is_admissible(side, &parameters), "both states are bounded");
        }
        let behind = ShallowWater::conserved_from_primitive(left, &parameters);
        let ahead = ShallowWater::conserved_from_primitive(right, &parameters);
        let Edges { low, high } = cell;
        if high <= jump {
            return behind;
        }
        if low >= jump {
            return ahead;
        }
        let share = (jump - low) / (high - low);
        let rest = (high - jump) / (high - low);
        assert!(share > 0.0, "the cell has a part below the dam");
        assert!(rest > 0.0, "the cell has a part above the dam");
        behind * share + ahead * rest
    }
}

impl Profile {
    /// The profile that `config` chooses, with its values.
    ///
    /// # Errors
    ///
    /// [`InitReason::Configuration`], naming the key, for a value of the dam break that is out of
    /// its range, whichever profile is chosen, or a name that is not a profile's.
    fn read(config: &Config) -> Result<Self, InitError> {
        let dam_break = DamBreak::read(config)?;
        match config.text(KEY_PROFILE.name) {
            "dam break" => Ok(Self::DamBreak(dam_break)),
            "lake over a bump" => Ok(Self::LakeOverBump),
            "lake over a step" => Ok(Self::LakeOverStep),
            "shear wave" => Ok(Self::ShearWave),
            "steady flow" => Ok(Self::SteadyFlow),
            other => Err(refused(format!(
                "{} = {other:?} is not a profile; set it to \"dam break\", \"lake over a bump\", \
                 \"lake over a step\", \"shear wave\" or \"steady flow\"",
                KEY_PROFILE.name
            ))),
        }
    }

    /// The average over `cell` of the conserved variables, in the frame of the active axis.
    fn average(self, cell: Edges, parameters: ShallowWaterParameters) -> ShallowWaterConserved {
        let Edges { low, high } = cell;
        assert!(low >= 0.0, "a cell of the unit cube starts at 0 or above: {low}");
        assert!(high > low, "a cell has a positive width: [{low}, {high})");
        assert!(high <= 1.0, "a cell of the unit cube ends at 1 or below: {high}");
        let average = match self {
            Self::DamBreak(dam_break) => dam_break.average(cell, parameters),
            Self::LakeOverBump => lake(BUMP_HEIGHT * mean_over(cell, |bump| bump)),
            Self::LakeOverStep => lake(step_mean(cell)),
            Self::ShearWave => {
                let depth = parameters.gravity().recip();
                let transverse = depth * mean_over(cell, |bump| bump);
                let momentum = [SHEAR_SPEED * depth, transverse];
                ShallowWaterConserved { depth, momentum, bed: 0.0 }
            }
            Self::SteadyFlow => {
                let gravity = parameters.gravity();
                ShallowWaterConserved {
                    depth: mean_over(cell, |bump| 1.0 - STEADY_DIP * bump) / gravity,
                    momentum: [STEADY_FROUDE / gravity, 0.0],
                    bed: mean_over(cell, steady_bed) / gravity,
                }
            }
        };
        assert!(average.depth > 0.0, "every profile has water: {}", average.depth);
        assert!(average.is_finite(), "an average of a bounded profile is finite");
        average
    }
}

/// The lake at rest where the bed's average height is `bed`.
fn lake(bed: f64) -> ShallowWaterConserved {
    assert!(bed >= 0.0, "the beds rise from 0: {bed}");
    assert!(bed < LAKE_LEVEL, "the lake covers its bed: {bed}");
    ShallowWaterConserved { depth: LAKE_LEVEL - bed, momentum: [0.0; 2], bed }
}

/// g times the height of the steady flow's bed where φ is `bump` (module doc).
fn steady_bed(bump: f64) -> f64 {
    assert!(bump >= 0.0, "φ is a square: {bump}");
    let share = 1.0 - STEADY_DIP * bump;
    assert!(share > 0.0, "the flow has water: {share}");
    let kinetic = 0.5 * (STEADY_FROUDE * STEADY_FROUDE) * ((share * share).recip() - 1.0);
    STEADY_DIP * bump - kinetic
}

/// The average over `cell` of the function `value` of φ = 16 x² (1 − x)², by [`GAUSS_RULE`].
///
/// It is exact up to rounding for a polynomial in x of degree 13 or lower, such as φ itself. The
/// steady flow's bed is no polynomial, and there the rule errs by about 2 · 10⁻¹⁰/g on two cells,
/// and by no more than rounding from 8 cells on. The difference of an antiderivative would lose the
/// average of φ to rounding in a narrow cell at an end of the domain.
fn mean_over<Value: Fn(f64) -> f64>(cell: Edges, value: Value) -> f64 {
    let Edges { low, high } = cell;
    assert!(high > low, "a cell has a positive width: [{low}, {high})");
    let (middle, half) = (0.5 * low + 0.5 * high, 0.5 * (high - low));
    let mean = sum_fixed(&GAUSS_RULE.map(|(node, weight)| {
        let place = middle + half * node;
        let root = 4.0 * place * (1.0 - place);
        weight * value(root * root)
    }));
    assert!(mean.is_finite(), "the average of a bounded function is finite: {mean}");
    mean
}

/// The average over `cell` of the bed with the block: [`STEP_HEIGHT`] on [`STEP`], else 0.
///
/// A cell that the block covers has its height bit for bit, and a cell beside it 0.
fn step_mean(cell: Edges) -> f64 {
    let Edges { low, high } = cell;
    assert!(high > low, "a cell has a positive width: [{low}, {high})");
    if high <= STEP.low || low >= STEP.high {
        return 0.0;
    }
    if low >= STEP.low && high <= STEP.high {
        return STEP_HEIGHT;
    }
    let start = if low < STEP.low { STEP.low } else { low };
    let end = if high > STEP.high { STEP.high } else { high };
    assert!(end > start, "the cell and the block overlap: [{start}, {end})");
    STEP_HEIGHT * ((end - start) / (high - low))
}

/// The error for a value of the configuration that the problem cannot use.
fn refused(message: String) -> InitError {
    assert!(!message.is_empty(), "the message says what is wrong and how to fix it");
    assert!(!message.contains('\n'), "an error is one line: {message}");
    InitError { reason: InitReason::Configuration, message: message.into() }
}

/// The value of `key`, a velocity.
///
/// # Errors
///
/// [`InitReason::Configuration`], naming the key, when its magnitude is above [`STATE_MAX`].
fn bounded_read(config: &Config, key: Key) -> Result<f64, InitError> {
    let value = config.float(key.name);
    assert!(value.is_finite(), "the configuration checked that {} is finite", key.name);
    if value.abs() > STATE_MAX {
        return Err(refused(format!(
            "{} = {value:e} is too large a velocity; set it from -{STATE_MAX:e} to {STATE_MAX:e}",
            key.name
        )));
    }
    assert!((value * value).is_finite(), "an accepted velocity has a finite square");
    Ok(value)
}

/// The value of `key`, the gravity or a depth.
///
/// # Errors
///
/// [`InitReason::Configuration`], naming the key, when it is below [`STATE_MIN`], as zero and a
/// negative value are, or above [`STATE_MAX`].
fn positive_read(config: &Config, key: Key) -> Result<f64, InitError> {
    let value = config.float(key.name);
    assert!(value.is_finite(), "the configuration checked that {} is finite", key.name);
    if !(STATE_MIN..=STATE_MAX).contains(&value) {
        return Err(refused(format!(
            "{} = {value:e} is not a positive value that the example takes; set it from \
             {STATE_MIN:e} to {STATE_MAX:e}",
            key.name
        )));
    }
    assert!(value > 0.0, "the gravity and a depth are positive");
    Ok(value)
}

/// The parameters of `config`.
///
/// # Errors
///
/// [`InitReason::Configuration`], naming the key, for a gravity that is not positive or is out of
/// its range.
fn parameters_read(config: &Config) -> Result<ShallowWaterParameters, InitError> {
    let gravity = positive_read(config, KEY_GRAVITY)?;
    assert!(ShallowWaterParameters::accepts(gravity), "a positive finite gravity: {gravity}");
    let parameters = ShallowWaterParameters::new(gravity);
    assert_eq!(parameters.gravity().to_bits(), gravity.to_bits(), "the configured gravity");
    Ok(parameters)
}

/// The edges of interior cell `cell` along `axis`.
fn edges(axis: AxisGeometry, cell: u32) -> Edges {
    assert!(axis.origin >= 0.0, "a block of the unit cube starts at 0 or above");
    assert!(axis.spacing > 0.0, "an axis's cells have a positive spacing: {}", axis.spacing);
    let low = axis.origin + f64::from(cell) * axis.spacing;
    let high = axis.origin + f64::from(cell + 1) * axis.spacing;
    assert!(high > low, "a cell has a positive width");
    Edges { low, high }
}

impl<C: Combination<System = ShallowWater>> Problem for Chosen<C> {
    type Combination = C;
    type Settings = Profile;

    const NAME: &'static str = "shallow";
    const SCHEMA: &'static [Key] = &SCHEMA;

    fn parameters(&self, config: &Config) -> Result<(ShallowWaterParameters, Profile), InitError> {
        one_axis_check(config, Self::NAME)?;
        Ok((parameters_read(config)?, Profile::read(config)?))
    }

    fn initial_conditions(
        &self,
        parameters: &ShallowWaterParameters,
        settings: &Profile,
        block: &mut BlockMut<'_>,
    ) {
        assert_eq!(block.layout().variables(), ShallowWater::COUNT, "the block holds h, hu, hv, b");
        let extents = block.layout().shape().extents();
        let geometry = block.geometry();
        let axes = [
            (Direction::AlongX, extents.row, geometry.row),
            (Direction::AlongY, extents.along_y, geometry.along_y),
            (Direction::AlongZ, extents.along_z, geometry.along_z),
        ];
        let mut active = axes.into_iter().filter(|(_, extent, _)| extent.interior.value() > 1);
        let (direction, extent, axis) = active.next().expect("an axis is active");
        assert!(active.next().is_none(), "`parameters` refuses several active axes");
        assert_ne!(direction, Direction::AlongZ, "the solver refuses an active z axis");
        let state = block.state_mut();
        for cell in 0..extent.interior.value() {
            let average = settings.average(edges(axis, cell), *parameters);
            // The cell's offsets along x, y and z from the first interior cell: `cell` along the
            // active axis, and none along the others.
            let [offset_x, offset_y, offset_z] = direction.to_global_frame([cell, 0, 0]);
            let along_x = CellIndex::new(extents.row.ghosts.value() + offset_x);
            let position = RowPosition {
                along_y: CellIndex::new(extents.along_y.ghosts.value() + offset_y),
                along_z: CellIndex::new(extents.along_z.ghosts.value() + offset_z),
            };
            ShallowWater::conserved_store(average.to_global_frame(direction), |variable, value| {
                let mut row = CellSliceMut::new(state.row_mut(variable, position));
                row[along_x] = value;
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use core::any;
    use core::marker::PhantomData;

    use base::index::CellCount;
    use kernels::math;
    use kernels::riemann::{Hlle, LocalLaxFriedrichs, RiemannSolver};
    use kernels::shallow_water::hydrostatic::Hydrostatic;
    use kernels::shallow_water::{
        ShallowWater, ShallowWaterConserved, ShallowWaterParameters, ShallowWaterPrimitive,
    };
    use kernels::system::{Finite as _, WaveSpeedBounds as _};
    use mesh::block::{AxisGeometry, BlockLayout, BlockMut, Geometry, InteriorCells};

    use super::{
        Chosen, Combinations, Edges, KEY_GRAVITY, KEY_JUMP, KEY_LEFT_DEPTH, KEY_LEFT_U, KEY_LEFT_V,
        KEY_PROFILE, KEY_RIGHT_DEPTH, KEY_RIGHT_U, KEY_RIGHT_V, Profile, STATE_MAX, STATE_MIN,
        edges,
    };
    use crate::cli::{Compiled as _, Offer, VariableNames};
    use crate::config::{Config, Input};
    use crate::problem::{
        COMBINATIONS, Problem, Selectable, ShallowWaterDonorCellHlle, SystemOf, Variables as _,
    };
    use crate::time_loop::{InitError, InitReason};

    /// The type name of each combination that it was offered, without its path, in order. The
    /// slots after the last are empty.
    struct Offered([Option<&'static str>; COMBINATIONS.len()]);

    impl Offer for Offered {
        fn offer<P>(&mut self, _problem: P)
        where
            P: Problem,
            P::Combination: Selectable,
            SystemOf<P::Combination>: VariableNames,
        {
            let path = any::type_name::<P::Combination>();
            let name = path.rsplit("::").next().expect("a type has a name");
            assert!(!name.is_empty(), "{path}: the name follows the path");
            let slot = self.0.iter_mut().find(|slot| slot.is_none());
            *slot.expect("at most as many offers as combinations") = Some(name);
        }
    }

    // Goal: the example offers each shallow water combination of the solver once, and nothing else,
    // so that a configuration can choose any of them. Method: compare the type names of the offered
    // combinations with the entries of COMBINATIONS that start with `ShallowWater`.
    #[test]
    fn every_shallow_water_combination_is_offered_once() {
        let mut slots = Offered([None; COMBINATIONS.len()]);
        Combinations.offer_each(&mut slots);
        let mut offered: Vec<&str> = slots.0.into_iter().flatten().collect();
        offered.sort_unstable();
        let is_shallow = |name: &&str| name.starts_with("ShallowWater");
        let mut expected: Vec<&str> = COMBINATIONS.iter().copied().filter(is_shallow).collect();
        expected.sort_unstable();
        assert!(!expected.is_empty(), "the solver has shallow water combinations");
        assert_eq!(offered, expected, "the offered combinations and those of COMBINATIONS");
    }

    /// A configuration that the problem takes, in which every value of the problem differs from the
    /// others, so that a test sees one that lands in another's place.
    const TAKEN: &str = "[mesh]\ncells_x = 4\ncells_y = 1\ncells_z = 1\nboundary = \"outflow\"\n\
                         [time]\ncourant = 0.45\nend = 0.25\n[memory]\nbudget_bytes = 1048576\n\
                         [run]\ndirectory = \"run\"\n\
                         [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                         [scheme]\nreconstruction = \"donor cell\"\n\
                         riemann_solver = \"hydrostatic HLLE\"\nintegrator = \"forward Euler\"\n\
                         [shallow]\ngravity = 8.0\nprofile = \"dam break\"\njump = 0.375\n\
                         left_depth = 2.0\nleft_u = 3.0\nleft_v = 5.0\n\
                         right_depth = 7.0\nright_u = 11.0\nright_v = 13.0\n";

    /// The parameters and the profile that the problem reads from [`TAKEN`] with `overrides`.
    fn read(overrides: &[&str]) -> Result<(ShallowWaterParameters, Profile), InitError> {
        let input = Input { file: "shallow.toml", text: TAKEN, overrides };
        let config = Config::parse(input, Combinations::SCHEMA).expect("the text parses");
        let problem = Chosen::<ShallowWaterDonorCellHlle>(PhantomData);
        problem.parameters(&config)
    }

    /// The profile called `name`, with the dam break of [`TAKEN`].
    fn chosen(name: &str) -> Result<Profile, InitError> {
        let set = format!("{}={name:?}", KEY_PROFILE.name);
        read(&[&set]).map(|(_, profile)| profile)
    }

    /// The values of a conserved state, in variable order.
    fn values_of(state: ShallowWaterConserved) -> [f64; 4] {
        let ShallowWaterConserved { depth, momentum: [normal, transverse], bed } = state;
        [depth, normal, transverse, bed]
    }

    // Goal: each value of the configuration sets its own part of the state it is named after.
    // Method: averages of a cell on each side of the dam and of one that holds it, for values that
    // all differ, whose conserved variables are exact in `f64`.
    #[test]
    fn the_configuration_sets_both_states_and_the_jump() {
        let (parameters, profile) = read(&[]).expect("the problem takes the text's values");
        assert_eq!(parameters.gravity().to_bits(), 8.0_f64.to_bits(), "the gravity");
        // A quarter of the last cell lies below the dam.
        let left = [2.0, 6.0, 10.0, 0.0];
        let right = [7.0, 77.0, 91.0, 0.0];
        let mixed = [5.75, 59.25, 70.75, 0.0];
        for (low, high, expected) in [(0.0, 0.375, left), (0.375, 1.0, right), (0.25, 0.75, mixed)]
        {
            let found = values_of(profile.average(Edges { low, high }, parameters));
            assert_eq!(found.map(f64::to_bits), expected.map(f64::to_bits), "[{low}, {high})");
        }
    }

    // Goal: two active axes, which the solver takes for the shallow water equations, are refused by
    // the example as a configuration error that names the keys, for every profile, before
    // `initial_conditions` asserts that one axis is active. One axis alone is taken.
    #[test]
    fn a_second_active_axis_is_refused_by_name() {
        let profiles =
            ["dam break", "lake over a bump", "lake over a step", "shear wave", "steady flow"];
        for profile in profiles {
            let set = format!("{}={profile:?}", KEY_PROFILE.name);
            let error = read(&["mesh.cells_y=8", &set]).expect_err("two axes are refused");
            assert_eq!(error.reason, InitReason::Configuration, "{}", error.message);
            assert_eq!(
                &*error.message,
                "mesh.cells_x = 4 and mesh.cells_y = 8 make two axes active, but a profile of the \
                 example `shallow` varies along at most 1 at once; set the cells along the others \
                 to 1",
                "{profile}",
            );
            assert!(read(&[&set]).is_ok(), "{profile}: one axis is taken");
        }
    }

    // Goal: each profile's name chooses it, and another name is refused with its key.
    #[test]
    fn the_configuration_chooses_the_profile() {
        assert!(matches!(chosen("dam break"), Ok(Profile::DamBreak(_))), "the dam break");
        assert!(matches!(chosen("lake over a bump"), Ok(Profile::LakeOverBump)), "the bump");
        assert!(matches!(chosen("lake over a step"), Ok(Profile::LakeOverStep)), "the step");
        assert!(matches!(chosen("shear wave"), Ok(Profile::ShearWave)), "the shear wave");
        assert!(matches!(chosen("steady flow"), Ok(Profile::SteadyFlow)), "the steady flow");
        let error = chosen("lake").expect_err("no profile has that name");
        assert_eq!(error.reason, InitReason::Configuration, "{}", error.message);
        assert!(error.message.starts_with("shallow.profile = "), "{}", error.message);
    }

    // Goal: the problem refuses each value outside its range with an error that names its key, not
    // a panic, and takes the ends of each closed range and values inside the open one. The message
    // ends with the range that the values show.
    #[test]
    fn the_problem_refuses_each_value_out_of_its_range() {
        let positive = [KEY_GRAVITY, KEY_LEFT_DEPTH, KEY_RIGHT_DEPTH].map(|key| {
            let refused = ["0.0", "9.0e-21", "-1.0", "1.1e20"];
            (key, ["1.0e-20", "1.0e20"], refused, "set it from 1e-20 to 1e20")
        });
        let bounded = [KEY_LEFT_U, KEY_LEFT_V, KEY_RIGHT_U, KEY_RIGHT_V].map(|key| {
            let refused = ["-1.1e20", "1.1e20", "-1.0e300", "1.0e300"];
            (key, ["-1.0e20", "1.0e20"], refused, "set it from -1e20 to 1e20")
        });
        let jump = (
            KEY_JUMP,
            ["1.0e-9", "0.999"],
            ["0.0", "1.0", "-0.5", "1.5"],
            "set it above 0 and below 1",
        );
        for (key, taken, refused, range) in positive.into_iter().chain(bounded).chain([jump]) {
            for value in taken {
                let set = format!("{}={value}", key.name);
                assert!(read(&[&set]).is_ok(), "{set} is taken");
            }
            for value in refused {
                let set = format!("{}={value}", key.name);
                let error = read(&[&set]).expect_err("the value is out of its range");
                assert_eq!(error.reason, InitReason::Configuration, "{set}: {}", error.message);
                let start = format!("{} = ", key.name);
                assert!(error.message.starts_with(&start), "{set}: {}", error.message);
                assert!(error.message.ends_with(range), "{set}: {}", error.message);
            }
        }
    }

    /// Fails unless the bounds on the waves at a dam between `left` and `right`, each a depth and a
    /// velocity along the normal, are at most 4 [`STATE_MAX`], and the flux of `Solver` there is
    /// finite and passes the solver's checks.
    fn assert_finite_flux<Solver: RiemannSolver<ShallowWater>>(
        left: [f64; 2],
        right: [f64; 2],
        parameters: ShallowWaterParameters,
    ) {
        let state = |[depth, normal]: [f64; 2]| ShallowWaterPrimitive {
            depth,
            velocity: [normal, STATE_MAX],
            bed: 0.0,
        };
        let speeds = ShallowWater::signal_speeds(state(left), state(right), &parameters);
        let fastest = math::max(speeds.lower.abs(), speeds.upper.abs());
        assert!(fastest <= 4.0 * STATE_MAX, "{left:?} | {right:?}, {parameters:?}: {speeds:?}");
        let face = Solver::flux(state(left), state(right), &parameters);
        assert!(face.flux.is_finite(), "{left:?} | {right:?}, {parameters:?}: {face:?}");
        assert!(face.checks_pass, "{left:?} | {right:?}, {parameters:?}: the checks");
    }

    // Goal: no dam that the problem takes overflows a flux, and the bounds on its waves stay near
    // the ranges' ends (`STATE_MAX`). Method: between every pair of states at the ends of the
    // ranges, for the least and the largest gravity, those bounds are at most 4 `STATE_MAX`, and
    // both solvers' flux is finite and passes the solver's checks.
    #[test]
    fn the_fluxes_are_finite_at_the_ends_of_the_ranges() {
        let depths = [STATE_MIN, STATE_MAX];
        let velocities = [-STATE_MAX, 0.0, STATE_MAX];
        let states: Vec<[f64; 2]> =
            depths.into_iter().flat_map(|depth| velocities.map(|normal| [depth, normal])).collect();
        assert_eq!(states.len(), 6, "two depths with three velocities each");
        let pairs = states.iter().flat_map(|left| states.iter().map(move |right| (*left, *right)));
        for (left, right) in pairs {
            for parameters in [STATE_MIN, STATE_MAX].map(ShallowWaterParameters::new) {
                assert_finite_flux::<Hydrostatic<LocalLaxFriedrichs>>(left, right, parameters);
                assert_finite_flux::<Hydrostatic<Hlle>>(left, right, parameters);
            }
        }
    }

    /// The average over `cell` of the state that `formula` gives at x, by Simpson's rule on 256
    /// parts.
    fn simpson(cell: Edges, formula: fn(f64) -> [f64; 4]) -> [f64; 4] {
        let parts = 256_u32;
        let width = cell.high - cell.low;
        assert!(width > 0.0, "a cell has a positive width");
        let mut sums = [0.0_f64; 4];
        for node in 0..=parts {
            let weight = if node == 0 || node == parts {
                1.0
            } else if node.is_multiple_of(2) {
                2.0
            } else {
                4.0
            };
            let values = formula(cell.low + width * f64::from(node) / f64::from(parts));
            for (sum, value) in sums.iter_mut().zip(values) {
                *sum += weight * value;
            }
        }
        sums.map(|sum| sum / (3.0 * f64::from(parts)))
    }

    /// φ = 16 x² (1 − x)² at `place`.
    fn bump(place: f64) -> f64 {
        assert!((0.0..=1.0).contains(&place), "{place} lies in the domain");
        16.0 * (place * (1.0 - place)) * (place * (1.0 - place))
    }

    // Goal: the averages of the smooth profiles are those of the module doc's formulas, on coarse
    // cells too. Method: g = 8, so that 1/g is exact; every cell of a mesh of 2, 5 and 16 cells
    // against Simpson's rule, whose error is below 1e-9 there, as that of the profile's own rule is
    // on the steady flow's bed, which is no polynomial. That bed is checked against Bernoulli's
    // relation, not against the formula for b.
    #[test]
    fn the_averages_are_the_integrals_of_the_formulas() {
        let parameters = ShallowWaterParameters::new(8.0);
        let lake: fn(f64) -> [f64; 4] =
            |place| [1.0 - 0.375 * bump(place), 0.0, 0.0, 0.375 * bump(place)];
        let shear: fn(f64) -> [f64; 4] = |place| [0.125, 0.0625, 0.125 * bump(place), 0.0];
        let steady: fn(f64) -> [f64; 4] = |place| {
            let depth = 0.125 * (1.0 - 0.25 * bump(place));
            let velocity = 0.0375 / depth;
            // u²/2 + g (h + b) = 0.3²/2 + 1, its value where φ = 0.
            [depth, 0.0375, 0.0, (1.045 - 0.5 * velocity * velocity) / 8.0 - depth]
        };
        for (name, formula) in
            [("lake over a bump", lake), ("shear wave", shear), ("steady flow", steady)]
        {
            let profile = chosen(name).expect("the profile has that name");
            let parts = [2, 5, 16]
                .into_iter()
                .flat_map(|cells| (0..cells).map(move |cell| edges(axis_of(cells), cell)));
            for part in parts {
                let found = values_of(profile.average(part, parameters));
                let mut pairs = found.into_iter().zip(simpson(part, formula));
                let is_near = pairs.all(|(value, expected)| (value - expected).abs() <= 1.0e-9);
                assert!(is_near, "{name}, {part:?}: {found:?}");
            }
        }
    }

    // Goal: the lake over the step has the block's height on [¼, ½) and none beside it, bit for
    // bit, a cell that holds an end of the block has its share, and the level is 1 everywhere.
    #[test]
    fn the_lake_over_the_step_covers_the_block() {
        let parameters = ShallowWaterParameters::new(9.8);
        let profile = chosen("lake over a step").expect("the profile has that name");
        let average = |low, high| values_of(profile.average(Edges { low, high }, parameters));
        for (low, high, expected) in [
            (0.0, 0.25, 0.0),
            (0.25, 0.375, 0.3),
            (0.375, 0.5, 0.3),
            (0.5, 0.75, 0.0),
            (0.0, 0.5, 0.15),
            (0.4375, 0.6875, 0.075),
            (0.0, 1.0, 0.075),
        ] {
            let [depth, normal, transverse, bed] = average(low, high);
            assert_eq!(bed.to_bits(), f64::to_bits(expected), "[{low}, {high}): {bed}");
            assert_eq!(depth.to_bits(), (1.0 - bed).to_bits(), "[{low}, {high}): the level is 1");
            assert_eq!([normal, transverse].map(f64::to_bits), [0; 2], "the water is at rest");
        }
    }

    /// The active axis of a mesh of `cells` cells.
    fn axis_of(cells: u32) -> AxisGeometry {
        assert!(cells > 1, "an active axis has at least two cells");
        AxisGeometry { origin: 0.0, spacing: 1.0 / f64::from(cells) }
    }

    // Goal: two cells, the fewest of an active axis, are set along x and along y, with u along the
    // active axis and v along the other, and no ghost cell is. Method: the two sides of a dam
    // break, in a block with one ghost cell on each side of them.
    #[test]
    fn two_cells_along_either_axis_take_the_two_states() {
        let (parameters, profile) = read(&["shallow.jump=0.5"]).expect("the problem takes a half");
        let (normal, transverse) = ([6.0, 77.0], [10.0, 91.0]);
        for (cells, momenta) in
            [([2, 1, 1], [normal, transverse]), ([1, 2, 1], [transverse, normal])]
        {
            let interior = {
                let [row, along_y, along_z] = cells.map(CellCount::new);
                InteriorCells { row, along_y, along_z }
            };
            let layout = BlockLayout::new(interior, CellCount::new(1), ShallowWater::COUNT);
            let geometry = {
                let axis = |count| AxisGeometry { origin: 0.0, spacing: 1.0 / f64::from(count) };
                let [row, along_y, along_z] = cells.map(axis);
                Geometry { row, along_y, along_z }
            };
            let mut values = [-7.0_f64; 4 * 4];
            let mut block = BlockMut::new(layout, geometry, &mut values);
            let problem = Chosen::<ShallowWaterDonorCellHlle>(PhantomData);
            problem.initial_conditions(&parameters, &profile, &mut block);
            let [momenta_x, momenta_y] = momenta;
            let expected = [[2.0, 7.0], momenta_x, momenta_y, [0.0, 0.0]]
                .map(|[first, second]| [-7.0, first, second, -7.0]);
            let bits = |averages: &[f64]| -> Vec<u64> {
                averages.iter().map(|average| average.to_bits()).collect()
            };
            assert_eq!(bits(&values), bits(expected.as_flattened()), "{cells:?}: {values:?}");
        }
    }
}
