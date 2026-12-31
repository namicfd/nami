//! The example problem `euler`: the Euler equations of gas dynamics along one axis of the unit
//! cube (ADR-0037, ADR-0041).
//!
//! The gas has the γ-law equation of state with γ = `euler.gamma`, in (1, 5/3]. Its velocity is
//! (u, v, w), with u along the one active axis and v and w along the next two in cyclic order, so
//! that a problem is the same along each axis. `mesh.boundary` chooses periodic or outflow
//! boundaries. `euler.profile` names the initial state, one of the M2 plan's
//! (`docs/exec-plans/active/m2-euler/plan.md`, The references and `m2-example`):
//!
//! - `shock tube`: the state of the `euler.left_*` keys on [0, x₀) and that of the `euler.right_*`
//!   keys on [x₀, 1), with x₀ = `euler.jump`;
//! - `wave`: ρ₀ = 1 + a φ, u = p = 1, v₀ = b φ and w₀ = c φ, with φ = 16 x² (1 − x)² and a, b and c
//!   = `euler.wave_density`, `euler.wave_v` and `euler.wave_w`. It is the entropy wave where b and
//!   c are zero, and the shear wave where they are not. With periodic boundaries the exact solution
//!   moves it unchanged at speed 1;
//! - `shu-osher`: the problem of Shu and Osher, a shock of Mach number 3 that runs into a sine wave
//!   in the density (below).
//!
//! Each cell starts from the average over the cell of the conserved variables, not of the primitive
//! ones. No key has a default, so a configuration of one profile gives the values of the others
//! too.
//!
//! # Shu and Osher's problem
//!
//! It is Example 8 of C.-W. Shu and S. Osher, *Efficient implementation of essentially
//! non-oscillatory shock-capturing schemes, II*, rescaled from [−5, 5] to [0, 1], which leaves the
//! equations unchanged: ρ, u and p are 3.857143, 2.629369 and 10.33333 for x < 0.1, and
//! 1 + 0.2 sin(50x − 25), 0 and 1 from there on, with v = w = 0. The paper's end time 1.8 becomes
//! 0.18, and it takes γ = 7/5 and outflow boundaries, which the configuration sets.
//!
//! The states, the jump and the end time are those of the paper's preprint, ICASE Report 88-24
//! (NASA CR-181656), equation 5.11. The amplitude 0.2 is the M2 plan's: the preprint prints 0.1 in
//! its text, and its Figure 46 shows about 0.2.
//!
//! # What is refused
//!
//! Several active axes are a configuration error that names the keys of their cells: the solver
//! runs the Euler equations along up to three, but every profile here varies along one.
//!
//! A value that the problem cannot use is a configuration error that names its key: a γ outside its
//! range, a jump outside the domain, a density or a pressure below [`STATE_MIN`], a magnitude above
//! [`STATE_MAX`], and an amplitude `euler.wave_density` that leaves no positive density. Values
//! that each pass can still give a state whose pressure is lost to rounding beside its kinetic
//! energy: the solver refuses that one, and names the cell (`crate::time_loop`).
//!
//! The problem lives here, not in `crates/solver/examples/euler.rs`, so that the tests in
//! `crates/solver/tests/euler_example.rs` run the example's own problem: a test cannot import an
//! example. The example's `main` hands [`Combinations`] to `crate::cli::main_compiled`.

use core::marker::PhantomData;

use base::index::{CellIndex, CellSliceMut};
use base::rows::RowPosition;
use kernels::euler::{Euler, EulerConserved, EulerParameters, EulerPrimitive};
use kernels::math;
use kernels::system::{
    AdmissibleStates as _, Direction, EquationSystem as _, FaceFrame as _, Finite as _, Zero as _,
};
use mesh::block::{AxisGeometry, BlockMut};

use crate::cli::{
    self, Compiled, KEY_INTEGRATOR, KEY_OUTPUTS, KEY_RECONSTRUCTION, KEY_RIEMANN_SOLVER, Offer,
};
use crate::config::{Config, Key, Kind};
use crate::problem::{
    COMBINATIONS, Combination, EulerDonorCellHllc, EulerDonorCellHlle, EulerDonorCellLlf,
    EulerPlmMcHllcSspRk2, EulerPlmMcHllcSspRk3, EulerPlmMcHlleSspRk2, EulerPlmMcHlleSspRk3,
    EulerPlmMcLlfSspRk2, EulerPlmMcLlfSspRk3, EulerPlmMinmodHllcSspRk2, EulerPlmMinmodHllcSspRk3,
    EulerPlmMinmodHlleSspRk2, EulerPlmMinmodHlleSspRk3, EulerPlmMinmodLlfSspRk2,
    EulerPlmMinmodLlfSspRk3, EulerPlmVanLeerHllcSspRk2, EulerPlmVanLeerHllcSspRk3,
    EulerPlmVanLeerHlleSspRk2, EulerPlmVanLeerHlleSspRk3, EulerPlmVanLeerLlfSspRk2,
    EulerPlmVanLeerLlfSspRk3, Problem, Variables as _,
};
use crate::time_loop::{
    InitError, InitReason, KEY_BOUNDARY, KEY_BUDGET, KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z,
    KEY_COURANT, KEY_END, KEY_RUN_DIRECTORY, one_axis_check,
};

/// A key of the problem that holds a number.
const fn number(name: &'static str, meaning: &'static str) -> Key {
    Key { name, kind: Kind::Float, meaning, defines_problem: true }
}

/// The ratio of specific heats γ, in (1, 5/3].
pub const KEY_GAMMA: Key =
    number("euler.gamma", "the ratio of specific heats, above 1 and at most 5/3");

/// The initial state: `shock tube`, `wave` or `shu-osher`.
pub const KEY_PROFILE: Key = Key {
    name: "euler.profile",
    kind: Kind::Text,
    meaning: "the initial state, `shock tube`, `wave` or `shu-osher`",
    defines_problem: true,
};

/// The position x₀ of the shock tube's jump.
pub const KEY_JUMP: Key =
    number("euler.jump", "the position of the shock tube's jump, between 0 and 1");

/// The density on the shock tube's left side.
pub const KEY_LEFT_DENSITY: Key =
    number("euler.left_density", "the density on the shock tube's left side");

/// The velocity u, along the active axis, on the shock tube's left side.
pub const KEY_LEFT_U: Key =
    number("euler.left_u", "the velocity along the active axis on the shock tube's left side");

/// The velocity v, along the axis after the active one, on the shock tube's left side.
pub const KEY_LEFT_V: Key =
    number("euler.left_v", "the first transverse velocity on the shock tube's left side");

/// The velocity w, along the axis after v's, on the shock tube's left side.
pub const KEY_LEFT_W: Key =
    number("euler.left_w", "the second transverse velocity on the shock tube's left side");

/// The pressure on the shock tube's left side.
pub const KEY_LEFT_PRESSURE: Key =
    number("euler.left_pressure", "the pressure on the shock tube's left side");

/// The density on the shock tube's right side.
pub const KEY_RIGHT_DENSITY: Key =
    number("euler.right_density", "the density on the shock tube's right side");

/// The velocity u, along the active axis, on the shock tube's right side.
pub const KEY_RIGHT_U: Key =
    number("euler.right_u", "the velocity along the active axis on the shock tube's right side");

/// The velocity v, along the axis after the active one, on the shock tube's right side.
pub const KEY_RIGHT_V: Key =
    number("euler.right_v", "the first transverse velocity on the shock tube's right side");

/// The velocity w, along the axis after v's, on the shock tube's right side.
pub const KEY_RIGHT_W: Key =
    number("euler.right_w", "the second transverse velocity on the shock tube's right side");

/// The pressure on the shock tube's right side.
pub const KEY_RIGHT_PRESSURE: Key =
    number("euler.right_pressure", "the pressure on the shock tube's right side");

/// The amplitude a of the wave's density, above −1.
pub const KEY_WAVE_DENSITY: Key =
    number("euler.wave_density", "the amplitude of the wave's density, above -1");

/// The amplitude b of the wave's velocity v; zero in the entropy wave.
pub const KEY_WAVE_V: Key =
    number("euler.wave_v", "the amplitude of the wave's first transverse velocity");

/// The amplitude c of the wave's velocity w; zero in the entropy wave.
pub const KEY_WAVE_W: Key =
    number("euler.wave_w", "the amplitude of the wave's second transverse velocity");

/// The keys of the solver, of the command line, of the scheme, and of the problem.
const SCHEMA: [Key; 28] = [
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
    KEY_GAMMA,
    KEY_PROFILE,
    KEY_JUMP,
    KEY_LEFT_DENSITY,
    KEY_LEFT_U,
    KEY_LEFT_V,
    KEY_LEFT_W,
    KEY_LEFT_PRESSURE,
    KEY_RIGHT_DENSITY,
    KEY_RIGHT_U,
    KEY_RIGHT_V,
    KEY_RIGHT_W,
    KEY_RIGHT_PRESSURE,
    KEY_WAVE_DENSITY,
    KEY_WAVE_V,
    KEY_WAVE_W,
];

/// The largest density, pressure, amplitude and magnitude of a velocity.
///
/// The energy flux u (E + p) is cubic in the velocity, and overflows in `f64` for a speed from
/// about 10¹⁰³ at ρ = 1. At this bound the flux of an initial state is about 10²⁰⁰ at most. A value
/// above it is an operating error, which the problem refuses.
pub const STATE_MAX: f64 = 1.0e50;

/// The least density and pressure of a shock tube's state, so that p/ρ lies far inside the range of
/// `f64`.
pub const STATE_MIN: f64 = 1.0e-50;

/// The position of the jump of Shu and Osher's problem: −4 on [−5, 5].
const SHU_OSHER_JUMP: f64 = 0.1;

/// The state behind the shock of Shu and Osher's problem.
const SHU_OSHER_LEFT: EulerPrimitive =
    EulerPrimitive { density: 3.857_143, velocity: [2.629_369, 0.0, 0.0], pressure: 10.333_33 };

/// The mean density and the pressure ahead of the shock of Shu and Osher's problem, at rest.
const SHU_OSHER_AHEAD: f64 = 1.0;

/// The amplitude of the sine wave in the density of Shu and Osher's problem (module doc).
const SHU_OSHER_AMPLITUDE: f64 = 0.2;

/// The wave number of that sine: 5 on [−5, 5].
const SHU_OSHER_WAVE_NUMBER: f64 = 50.0;

/// The phase of that sine at x = 0, negated: the angle is 50x − 25.
const SHU_OSHER_PHASE: f64 = 25.0;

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

/// The edges of a cell along the active axis: it covers [`low`, `high`).
#[derive(Clone, Copy, Debug)]
struct Edges {
    /// The lower edge.
    low: f64,
    /// The upper edge, above the lower.
    high: f64,
}

/// A shock tube: two constant states, which meet at x₀. Velocities are u, v, w.
#[derive(Clone, Copy, Debug)]
struct ShockTube {
    /// The state on [0, x₀).
    left: EulerPrimitive,
    /// The state on [x₀, 1).
    right: EulerPrimitive,
    /// The position x₀ of the jump, inside (0, 1).
    jump: f64,
}

/// The amplitudes of the smooth wave, the factors of φ = 16 x² (1 − x)².
#[derive(Clone, Copy, Debug)]
struct Wave {
    /// The amplitude a of ρ₀ = 1 + a φ, above −1.
    density: f64,
    /// The amplitude b of v₀ = b φ.
    first: f64,
    /// The amplitude c of w₀ = c φ.
    second: f64,
}

/// The initial state on [0, 1).
#[derive(Clone, Copy, Debug)]
enum Profile {
    /// Two constant states.
    ShockTube(ShockTube),
    /// The entropy wave or the shear wave.
    Wave(Wave),
    /// Shu and Osher's problem.
    ShuOsher,
}

/// The Euler equations along the active axis with the combination `C`, from the profile that the
/// configuration chooses.
#[derive(Debug)]
struct Chosen<C>(PhantomData<C>);

/// Every Euler combination of `crate::problem::COMBINATIONS`, of which the configuration chooses
/// one, with the example's problem.
#[derive(Clone, Copy, Debug)]
pub struct Combinations;

impl Compiled for Combinations {
    const SCHEMA: &'static [Key] = &SCHEMA;

    fn offer_each<O: Offer>(&self, offer: &mut O) {
        // The offers below are one per Euler entry of COMBINATIONS, whose type names start with
        // `Euler`: a new one needs one here too.
        let euler = COMBINATIONS.iter().filter(|name| name.starts_with("Euler")).count();
        assert_eq!(euler, 21, "the example offers every Euler combination of the solver");
        assert!(cli::schema_holds_scheme_keys(&SCHEMA), "the configuration chooses the scheme");
        offer.offer(Chosen::<EulerDonorCellLlf>(PhantomData));
        offer.offer(Chosen::<EulerDonorCellHlle>(PhantomData));
        offer.offer(Chosen::<EulerDonorCellHllc>(PhantomData));
        offer.offer(Chosen::<EulerPlmMinmodLlfSspRk2>(PhantomData));
        offer.offer(Chosen::<EulerPlmMinmodLlfSspRk3>(PhantomData));
        offer.offer(Chosen::<EulerPlmMinmodHlleSspRk2>(PhantomData));
        offer.offer(Chosen::<EulerPlmMinmodHlleSspRk3>(PhantomData));
        offer.offer(Chosen::<EulerPlmMinmodHllcSspRk2>(PhantomData));
        offer.offer(Chosen::<EulerPlmMinmodHllcSspRk3>(PhantomData));
        offer.offer(Chosen::<EulerPlmVanLeerLlfSspRk2>(PhantomData));
        offer.offer(Chosen::<EulerPlmVanLeerLlfSspRk3>(PhantomData));
        offer.offer(Chosen::<EulerPlmVanLeerHlleSspRk2>(PhantomData));
        offer.offer(Chosen::<EulerPlmVanLeerHlleSspRk3>(PhantomData));
        offer.offer(Chosen::<EulerPlmVanLeerHllcSspRk2>(PhantomData));
        offer.offer(Chosen::<EulerPlmVanLeerHllcSspRk3>(PhantomData));
        offer.offer(Chosen::<EulerPlmMcLlfSspRk2>(PhantomData));
        offer.offer(Chosen::<EulerPlmMcLlfSspRk3>(PhantomData));
        offer.offer(Chosen::<EulerPlmMcHlleSspRk2>(PhantomData));
        offer.offer(Chosen::<EulerPlmMcHlleSspRk3>(PhantomData));
        offer.offer(Chosen::<EulerPlmMcHllcSspRk2>(PhantomData));
        offer.offer(Chosen::<EulerPlmMcHllcSspRk3>(PhantomData));
    }
}

impl ShockTube {
    /// The shock tube of `config`.
    ///
    /// # Errors
    ///
    /// [`InitReason::Configuration`], naming the key, for a value that is out of its range.
    fn read(config: &Config) -> Result<Self, InitError> {
        let left = EulerPrimitive {
            density: positive_read(config, KEY_LEFT_DENSITY)?,
            velocity: [
                bounded_read(config, KEY_LEFT_U)?,
                bounded_read(config, KEY_LEFT_V)?,
                bounded_read(config, KEY_LEFT_W)?,
            ],
            pressure: positive_read(config, KEY_LEFT_PRESSURE)?,
        };
        let right = EulerPrimitive {
            density: positive_read(config, KEY_RIGHT_DENSITY)?,
            velocity: [
                bounded_read(config, KEY_RIGHT_U)?,
                bounded_read(config, KEY_RIGHT_V)?,
                bounded_read(config, KEY_RIGHT_W)?,
            ],
            pressure: positive_read(config, KEY_RIGHT_PRESSURE)?,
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
    fn average(self, cell: Edges, parameters: EulerParameters) -> EulerConserved {
        let Self { left, right, jump } = self;
        assert!(
            Euler::is_admissible(left, &parameters),
            "the values of the left state are bounded"
        );
        assert!(Euler::is_admissible(right, &parameters), "the values of the right are bounded");
        let behind = Euler::conserved_from_primitive(left, &parameters);
        let ahead = Euler::conserved_from_primitive(right, &parameters);
        across(cell, jump, behind, |_| ahead)
    }
}

impl Wave {
    /// The amplitudes of `config`.
    ///
    /// # Errors
    ///
    /// [`InitReason::Configuration`], naming the key, for a value that is out of its range.
    fn read(config: &Config) -> Result<Self, InitError> {
        let density = config.float(KEY_WAVE_DENSITY.name);
        if density <= -1.0 || density > STATE_MAX {
            return Err(refused(format!(
                "{} = {density:e} gives a density that the example does not take at x = 1/2, where \
                 it is 1 plus this amplitude; set it above -1 and at most {STATE_MAX:e}",
                KEY_WAVE_DENSITY.name
            )));
        }
        let first = bounded_read(config, KEY_WAVE_V)?;
        let second = bounded_read(config, KEY_WAVE_W)?;
        assert!(1.0 + density > 0.0, "the density is positive everywhere");
        assert!(first.abs() <= STATE_MAX, "`bounded_read` refuses a value above STATE_MAX");
        assert!(second.abs() <= STATE_MAX, "`bounded_read` refuses a value above STATE_MAX");
        Ok(Self { density, first, second })
    }

    /// The average over `cell` of the conserved variables, in the frame of the active axis.
    ///
    /// The conserved variables are polynomials in x of degree 12 or lower (ρ|v|² is the highest),
    /// so [`GAUSS_RULE`] is exact for them, up to rounding. Its weights are positive, as the
    /// density at each node is, so the average density is positive however fine the mesh. The
    /// difference of an antiderivative loses the average of φ to rounding in a narrow cell at
    /// an end of the domain.
    fn average(self, cell: Edges, parameters: EulerParameters) -> EulerConserved {
        let Edges { low, high } = cell;
        assert!(high > low, "a cell has a positive width: [{low}, {high})");
        let (middle, half) = (0.5 * low + 0.5 * high, 0.5 * (high - low));
        let average = GAUSS_RULE.iter().fold(EulerConserved::ZERO, |sum, (node, weight)| {
            let state = self.state(middle + half * node);
            sum + Euler::conserved_from_primitive(state, &parameters) * *weight
        });
        let density = average.density;
        assert!(density > 0.0, "the average of a positive density is positive: {density}");
        assert!(average.is_finite(), "the average of a bounded state is finite");
        average
    }

    /// The state at the position `point`, in the frame of the active axis.
    fn state(self, point: f64) -> EulerPrimitive {
        let Self { density: amplitude, first, second } = self;
        assert!(amplitude > -1.0, "the density is positive everywhere");
        assert!(point >= 0.0, "the position lies in the domain: {point}");
        assert!(point <= 1.0, "the position lies in the domain: {point}");
        let root = 4.0 * point * (1.0 - point);
        let profile = root * root;
        assert!(profile <= 1.0, "φ is at most 1, its value at x = 1/2: {profile} at {point}");
        EulerPrimitive {
            density: 1.0 + amplitude * profile,
            velocity: [1.0, first * profile, second * profile],
            pressure: 1.0,
        }
    }
}

impl Profile {
    /// The profile that `config` chooses, with its values.
    ///
    /// # Errors
    ///
    /// [`InitReason::Configuration`], naming the key, for a value that is out of its range, of any
    /// profile, or a name that is not a profile's.
    fn read(config: &Config) -> Result<Self, InitError> {
        let shock_tube = ShockTube::read(config)?;
        let wave = Wave::read(config)?;
        match config.text(KEY_PROFILE.name) {
            "shock tube" => Ok(Self::ShockTube(shock_tube)),
            "wave" => Ok(Self::Wave(wave)),
            "shu-osher" => Ok(Self::ShuOsher),
            other => Err(refused(format!(
                "{} = {other:?} is not a profile; set it to \"shock tube\", \"wave\" or \
                 \"shu-osher\"",
                KEY_PROFILE.name
            ))),
        }
    }

    /// The average over `cell` of the conserved variables, in the frame of the active axis.
    fn average(self, cell: Edges, parameters: EulerParameters) -> EulerConserved {
        let Edges { low, high } = cell;
        assert!(low >= 0.0, "a cell of the unit cube starts at 0 or above: {low}");
        assert!(high > low, "a cell has a positive width: [{low}, {high})");
        assert!(high <= 1.0, "a cell of the unit cube ends at 1 or below: {high}");
        let average = match self {
            Self::ShockTube(shock_tube) => shock_tube.average(cell, parameters),
            Self::Wave(wave) => wave.average(cell, parameters),
            Self::ShuOsher => {
                let behind = Euler::conserved_from_primitive(SHU_OSHER_LEFT, &parameters);
                across(cell, SHU_OSHER_JUMP, behind, |part| shu_osher_ahead(part, parameters))
            }
        };
        assert!(average.is_finite(), "an average of a bounded profile is finite");
        average
    }
}

/// The average over `part` of the state ahead of the shock of Shu and Osher's problem, a gas at
/// rest: the sine's average is exact, through its antiderivative.
fn shu_osher_ahead(part: Edges, parameters: EulerParameters) -> EulerConserved {
    let Edges { low, high } = part;
    assert!(high > low, "the part of a cell has a positive width: [{low}, {high})");
    let cosine = |point: f64| math::cos(SHU_OSHER_WAVE_NUMBER * point - SHU_OSHER_PHASE);
    let sine = (cosine(low) - cosine(high)) / (SHU_OSHER_WAVE_NUMBER * (high - low));
    let average = EulerConserved {
        density: SHU_OSHER_AHEAD + SHU_OSHER_AMPLITUDE * sine,
        momentum: [0.0; 3],
        energy: SHU_OSHER_AHEAD / (parameters.gamma() - 1.0),
    };
    assert!(average.is_finite(), "the average of a bounded state is finite");
    average
}

/// The average over `cell` of data that is `behind` below `jump`, and whose average over a part of
/// a cell above it is what `ahead` gives.
///
/// A cell on one side of the jump has that side's average bit for bit. A cell that holds the jump
/// has both, weighted by their shares. For some counts of cells an edge at the jump is rounded to
/// just beside it, and the cell there holds a sliver of the other side.
fn across<Ahead>(cell: Edges, jump: f64, behind: EulerConserved, ahead: Ahead) -> EulerConserved
where
    Ahead: Fn(Edges) -> EulerConserved,
{
    let Edges { low, high } = cell;
    assert!(high > low, "a cell has a positive width: [{low}, {high})");
    if high <= jump {
        return behind;
    }
    if low >= jump {
        return ahead(cell);
    }
    let share = (jump - low) / (high - low);
    let rest = (high - jump) / (high - low);
    assert!(share > 0.0, "the cell has a part below the jump");
    assert!(rest > 0.0, "the cell has a part above the jump");
    behind * share + ahead(Edges { low: jump, high }) * rest
}

/// The error for a value of the configuration that the problem cannot use.
fn refused(message: String) -> InitError {
    assert!(!message.is_empty(), "the message says what is wrong and how to fix it");
    assert!(!message.contains('\n'), "an error is one line: {message}");
    InitError { reason: InitReason::Configuration, message: message.into() }
}

/// The value of `key`, a velocity or the amplitude of one.
///
/// # Errors
///
/// [`InitReason::Configuration`], naming the key, when its magnitude is above [`STATE_MAX`].
fn bounded_read(config: &Config, key: Key) -> Result<f64, InitError> {
    let value = config.float(key.name);
    assert!(value.is_finite(), "the configuration checked that {} is finite", key.name);
    if value.abs() > STATE_MAX {
        return Err(refused(format!(
            "{} = {value:e} is too large: the energy flux is cubic in the velocity; set it from \
             -{STATE_MAX:e} to {STATE_MAX:e}",
            key.name
        )));
    }
    assert!((value * value * value).is_finite(), "the flux of an accepted value is finite");
    Ok(value)
}

/// The value of `key`, a density or a pressure.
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
            "{} = {value:e} is not a density or a pressure that the example takes; set it from \
             {STATE_MIN:e} to {STATE_MAX:e}",
            key.name
        )));
    }
    assert!(value > 0.0, "a density and a pressure are positive");
    Ok(value)
}

/// The parameters of `config`.
///
/// # Errors
///
/// [`InitReason::Configuration`], naming the key and the range, for a γ outside (1, 5/3].
fn parameters_read(config: &Config) -> Result<EulerParameters, InitError> {
    let gamma = config.float(KEY_GAMMA.name);
    assert!(gamma.is_finite(), "the configuration checked that {} is finite", KEY_GAMMA.name);
    if !EulerParameters::accepts(gamma) {
        return Err(refused(format!(
            "{} = {gamma:?} is outside (1, 5/3], the range in which the bounds on the waves are \
             proven; set it above 1 and at most {:?}",
            KEY_GAMMA.name,
            EulerParameters::GAMMA_MAX
        )));
    }
    let parameters = EulerParameters::new(gamma);
    assert_eq!(parameters.gamma().to_bits(), gamma.to_bits(), "the gas has the configured gamma");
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

impl<C: Combination<System = Euler>> Problem for Chosen<C> {
    type Combination = C;
    type Settings = Profile;

    const NAME: &'static str = "euler";
    const SCHEMA: &'static [Key] = &SCHEMA;

    fn parameters(&self, config: &Config) -> Result<(EulerParameters, Profile), InitError> {
        one_axis_check(config, Self::NAME)?;
        Ok((parameters_read(config)?, Profile::read(config)?))
    }

    fn initial_conditions(
        &self,
        parameters: &EulerParameters,
        settings: &Profile,
        block: &mut BlockMut<'_>,
    ) {
        assert_eq!(block.layout().variables(), Euler::COUNT, "the block holds the Euler variables");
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
            Euler::conserved_store(average.to_global_frame(direction), |variable, value| {
                let mut row = CellSliceMut::new(state.row_mut(variable, position));
                row[along_x] = value;
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use core::any;
    use core::f64::consts::PI;
    use core::marker::PhantomData;

    use base::index::CellCount;
    use kernels::euler::{Euler, EulerConserved, EulerParameters};
    use mesh::block::{AxisGeometry, BlockLayout, BlockMut, Geometry, InteriorCells};

    use super::{
        Chosen, Combinations, Edges, KEY_GAMMA, KEY_JUMP, KEY_LEFT_DENSITY, KEY_LEFT_PRESSURE,
        KEY_LEFT_U, KEY_LEFT_V, KEY_LEFT_W, KEY_PROFILE, KEY_RIGHT_DENSITY, KEY_RIGHT_PRESSURE,
        KEY_RIGHT_U, KEY_RIGHT_V, KEY_RIGHT_W, KEY_WAVE_DENSITY, KEY_WAVE_V, KEY_WAVE_W, Profile,
        Wave, edges,
    };
    use crate::cli::{Compiled as _, Offer, VariableNames};
    use crate::config::{Config, Input};
    use crate::problem::{
        COMBINATIONS, EulerDonorCellHllc, Problem, Selectable, SystemOf, Variables as _,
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

    // Goal: the example offers each Euler combination of the solver once, and nothing else, so
    // that a configuration can choose any of them. Method: compare the type names of the offered
    // combinations with the entries of COMBINATIONS that start with `Euler`.
    #[test]
    fn every_euler_combination_is_offered_once() {
        let mut slots = Offered([None; COMBINATIONS.len()]);
        Combinations.offer_each(&mut slots);
        let mut offered: Vec<&str> = slots.0.into_iter().flatten().collect();
        offered.sort_unstable();
        let is_euler = |name: &&str| name.starts_with("Euler");
        let mut expected: Vec<&str> = COMBINATIONS.iter().copied().filter(is_euler).collect();
        expected.sort_unstable();
        assert!(!expected.is_empty(), "the solver has Euler combinations");
        assert_eq!(offered, expected, "the offered combinations and those of COMBINATIONS");
    }

    /// A configuration that the problem takes, in which every value of the problem differs from the
    /// others, so that a test sees one that lands in another's place.
    const TAKEN: &str = "[mesh]\ncells_x = 4\ncells_y = 1\ncells_z = 1\nboundary = \"outflow\"\n\
                         [time]\ncourant = 0.45\nend = 0.25\n[memory]\nbudget_bytes = 1048576\n\
                         [run]\ndirectory = \"run\"\n\
                         [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                         [scheme]\nreconstruction = \"donor cell\"\nriemann_solver = \"HLLC\"\n\
                         integrator = \"forward Euler\"\n\
                         [euler]\ngamma = 1.5\nprofile = \"shock tube\"\njump = 0.375\n\
                         left_density = 2.0\nleft_u = 3.0\nleft_v = 5.0\nleft_w = 7.0\n\
                         left_pressure = 11.0\n\
                         right_density = 13.0\nright_u = 17.0\nright_v = 19.0\nright_w = 23.0\n\
                         right_pressure = 29.0\n\
                         wave_density = 0.5\nwave_v = 0.25\nwave_w = -0.125\n";

    /// The parameters and the profile that the problem reads from [`TAKEN`] with `overrides`.
    fn read(overrides: &[&str]) -> Result<(EulerParameters, Profile), InitError> {
        let input = Input { file: "euler.toml", text: TAKEN, overrides };
        let config = Config::parse(input, Combinations::SCHEMA).expect("the text parses");
        let problem = Chosen::<EulerDonorCellHllc>(PhantomData);
        problem.parameters(&config)
    }

    /// The values of a conserved state, in variable order.
    fn values_of(state: EulerConserved) -> [f64; 5] {
        let EulerConserved { density, momentum: [first, second, third], energy } = state;
        [density, first, second, third, energy]
    }

    // Goal: each value of the configuration sets its own part of the state it is named after.
    // Method: averages of a cell on each side of the jump, for values that all differ, whose
    // conserved variables are exact in `f64` at γ = 3/2: E = 2p + ½ρ|v|².
    #[test]
    fn the_configuration_sets_both_states_and_the_jump() {
        let (parameters, profile) = read(&[]).expect("the problem takes the text's values");
        assert_eq!(parameters.gamma().to_bits(), 1.5_f64.to_bits(), "the ratio of heats");
        let left = profile.average(Edges { low: 0.0, high: 0.375 }, parameters);
        let right = profile.average(Edges { low: 0.375, high: 1.0 }, parameters);
        let expected_left = [2.0, 6.0, 10.0, 14.0, 22.0 + 83.0];
        assert_eq!(values_of(left).map(f64::to_bits), expected_left.map(f64::to_bits), "{left:?}");
        let expected_right = [13.0, 221.0, 247.0, 299.0, 58.0 + 6.5 * 1179.0];
        assert_eq!(
            values_of(right).map(f64::to_bits),
            expected_right.map(f64::to_bits),
            "{right:?}"
        );
        // A quarter of this cell lies below the jump.
        let mixed = profile.average(Edges { low: 0.25, high: 0.75 }, parameters);
        for ((found, below), above) in
            values_of(mixed).into_iter().zip(expected_left).zip(expected_right)
        {
            let expected = 0.25 * below + 0.75 * above;
            assert_eq!(found.to_bits(), expected.to_bits(), "{found}, not {expected}");
        }
    }

    // Goal: several active axes, which the solver takes for the Euler equations, are refused by
    // the example as a configuration error that names the keys, for every profile, before
    // `initial_conditions` asserts that one axis is active. Method: a second axis along y and along
    // z, all three, and one axis alone, which is taken.
    #[test]
    fn a_second_active_axis_is_refused_by_name() {
        let cases: [(&[&str], &str); 3] = [
            (&["mesh.cells_y=8"], "mesh.cells_x = 4 and mesh.cells_y = 8 make two axes active"),
            (&["mesh.cells_z=2"], "mesh.cells_x = 4 and mesh.cells_z = 2 make two axes active"),
            (
                &["mesh.cells_y=8", "mesh.cells_z=2"],
                "mesh.cells_x = 4, mesh.cells_y = 8 and mesh.cells_z = 2 make three axes active",
            ),
        ];
        for profile in ["shock tube", "wave", "shu-osher"] {
            let set = format!("{}={profile:?}", KEY_PROFILE.name);
            for (cells, start) in cases {
                let overrides = [cells, &[set.as_str()]].concat();
                let error = read(&overrides).expect_err("several axes are refused");
                assert_eq!(error.reason, InitReason::Configuration, "{}", error.message);
                let expected = format!(
                    "{start}, but a profile of the example `euler` varies along at most 1 at once; \
                     set the cells along the others to 1"
                );
                assert_eq!(&*error.message, expected, "{profile}");
            }
            assert!(read(&[&set]).is_ok(), "{profile}: one axis is taken");
        }
    }

    // Goal: each profile's name chooses it, and the wave has its own three amplitudes.
    #[test]
    fn the_configuration_chooses_the_profile() {
        let chosen = |name: &str| {
            let set = format!("{}={name:?}", KEY_PROFILE.name);
            read(&[&set]).map(|(_, profile)| profile)
        };
        assert!(matches!(chosen("shock tube"), Ok(Profile::ShockTube(_))), "the shock tube");
        assert!(matches!(chosen("shu-osher"), Ok(Profile::ShuOsher)), "Shu and Osher's");
        let Ok(Profile::Wave(Wave { density, first, second })) = chosen("wave") else {
            panic!("the name `wave` chooses the wave");
        };
        let expected = [0.5_f64, 0.25, -0.125].map(f64::to_bits);
        assert_eq!([density, first, second].map(f64::to_bits), expected, "its amplitudes");
        let error = chosen("sod").expect_err("no profile has that name");
        assert_eq!(error.reason, InitReason::Configuration, "{}", error.message);
        assert!(error.message.starts_with("euler.profile = "), "{}", error.message);
    }

    // Goal: the problem refuses each value outside its range with an error that names its key, not
    // a panic, whichever profile the configuration chooses, and takes the ends of each closed range
    // and values inside the open ones. The message ends with the range that the values show.
    #[test]
    fn the_problem_refuses_each_value_out_of_its_range() {
        let positive = [KEY_LEFT_DENSITY, KEY_LEFT_PRESSURE, KEY_RIGHT_DENSITY, KEY_RIGHT_PRESSURE];
        let bounded = [
            KEY_LEFT_U,
            KEY_LEFT_V,
            KEY_LEFT_W,
            KEY_RIGHT_U,
            KEY_RIGHT_V,
            KEY_RIGHT_W,
            KEY_WAVE_V,
            KEY_WAVE_W,
        ];
        let ranges = positive
            .map(|key| {
                let refused = ["0.0", "9.0e-51", "-1.0", "1.1e50"];
                (key, ["1.0e-50", "1.0e50"], refused, "set it from 1e-50 to 1e50")
            })
            .into_iter()
            .chain(bounded.map(|key| {
                let refused = ["-1.1e50", "1.1e50", "-1.0e300", "1.0e300"];
                (key, ["-1.0e50", "1.0e50"], refused, "set it from -1e50 to 1e50")
            }))
            .chain([
                (
                    KEY_WAVE_DENSITY,
                    ["-0.9999999999999999", "1.0e50"],
                    ["-1.0", "-1.0e50", "1.1e50", "-1.0e300"],
                    "set it above -1 and at most 1e50",
                ),
                (
                    KEY_JUMP,
                    ["1.0e-9", "0.999"],
                    ["0.0", "1.0", "-0.5", "1.5"],
                    "set it above 0 and below 1",
                ),
                (
                    KEY_GAMMA,
                    ["1.0000000000000002", "1.6666666666666667"],
                    ["1.0", "1.666666666666667", "0.5", "2.0"],
                    "set it above 1 and at most 1.6666666666666667",
                ),
            ]);
        for (key, taken, refused, range) in ranges {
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

    /// The averages over `cell` of φ, φ² and φ³, as the averages of two waves at γ = 3/2,
    /// where E = 2 + ½ρ(1 + v²), give them: a = 0 and b = 1 gives φ, and a = b = 1 the others.
    fn profile_means(cell: Edges) -> [f64; 3] {
        let average = |density: f64, first: f64| {
            let wave = Profile::Wave(Wave { density, first, second: 0.0 });
            values_of(wave.average(cell, EulerParameters::new(1.5)))
        };
        let [_, _, mean, _, sheared] = average(0.0, 1.0);
        let [density, normal, both, _, heated] = average(1.0, 1.0);
        assert!((density - (1.0 + mean)).abs() <= 4.0 * f64::EPSILON, "ρ = 1 + φ: {density}");
        assert_eq!(normal.to_bits(), density.to_bits(), "u = 1, so ρu = ρ");
        let square = both - mean;
        let cube = 2.0 * (heated - 2.0 - 0.5 * density) - square;
        assert!((sheared - (2.5 + 0.5 * square)).abs() <= 4.0 * f64::EPSILON, "E: {sheared}");
        [mean, square, cube]
    }

    // Goal: the wave's averages are those of the formula, through the averages of φ, φ² and φ³ in
    // them. Over the domain, and over each half by symmetry, those are 8/15, 128/315 and 1024/3003,
    // from the integrals of xⁿ (1 − x)ⁿ. Over [¼, ½), which no symmetry covers, they are those of
    // Simpson's rule on 256 parts.
    #[test]
    fn the_averages_of_the_wave_are_its_integrals() {
        let whole = [8.0 / 15.0, 128.0 / 315.0, 1024.0 / 3003.0];
        for (low, high) in [(0.0, 1.0), (0.0, 0.5), (0.5, 1.0)] {
            for (mean, expected) in profile_means(Edges { low, high }).into_iter().zip(whole) {
                let distance = (mean - expected).abs();
                assert!(distance <= 16.0 * f64::EPSILON, "[{low}, {high}): {mean}");
            }
        }
        let parts = 256_u32;
        let (low, width) = (0.25, 0.25);
        let mut sums = [0.0_f64; 3];
        for node in 0..=parts {
            let point = low + width * f64::from(node) / f64::from(parts);
            let bump = 16.0 * (point * (1.0 - point)) * (point * (1.0 - point));
            let weight = if node == 0 || node == parts {
                1.0
            } else if node.is_multiple_of(2) {
                2.0
            } else {
                4.0
            };
            for (sum, power) in sums.iter_mut().zip([bump, bump * bump, bump * bump * bump]) {
                *sum += weight * power;
            }
        }
        let quarter = Edges { low, high: low + width };
        for (mean, sum) in profile_means(quarter).into_iter().zip(sums) {
            let expected = sum / (3.0 * f64::from(parts));
            assert!((mean - expected).abs() <= 1.0e-9, "{mean}, not {expected}");
        }
    }

    /// The active axis of a mesh of `cells` cells.
    fn axis_of(cells: u32) -> AxisGeometry {
        assert!(cells > 1, "an active axis has at least two cells");
        AxisGeometry { origin: 0.0, spacing: 1.0 / f64::from(cells) }
    }

    /// The average density over `cell` of the wave with the amplitude `amplitude` of its density.
    fn wave_density(amplitude: f64, cell: Edges) -> f64 {
        let wave = Wave { density: amplitude, first: 0.0, second: 0.0 };
        Profile::Wave(wave).average(cell, EulerParameters::new(1.4)).density
    }

    /// Meshes so fine that the difference of an antiderivative loses the average of φ at the ends.
    const FINE_MESHES: [u32; 3] = [828_807, 2_000_000, 4_194_304];

    // Goal: on a fine mesh, small averages of φ are accurate to their own size, so that no
    // amplitude gives a cell a negative density. Method: the three cells at each end of the
    // domain with the largest amplitude, whose density is it times the average of φ, against
    // the integral of 16x² − 32x³ over the cell (the rest is below the tolerance).
    #[test]
    fn the_wave_s_small_averages_are_accurate_on_a_fine_mesh() {
        for cells in FINE_MESHES {
            let axis = axis_of(cells);
            let width = axis.spacing;
            for (cell, thirds, quarters) in [(0, 1.0, 1.0), (1, 7.0, 15.0), (2, 19.0, 65.0)] {
                let expected = width * width * (16.0 / 3.0 * thirds - 8.0 * width * quarters);
                let ratios = [cell, cells - 1 - cell]
                    .map(|place| wave_density(1.0e50, edges(axis, place)) / 1.0e50 / expected);
                let accurate = ratios.iter().all(|ratio| (ratio - 1.0).abs() <= 1.0e-9);
                assert!(accurate, "cell {cell} from each end of {cells}: {ratios:?}");
            }
        }
    }

    // Goal: the density stays positive where the smallest amplitude above −1 leaves the least of
    // it. Method: the cells of a fine mesh around x = 1/2, where φ is within 1e-9 of 1.
    #[test]
    fn the_wave_keeps_a_positive_density_at_the_smallest_amplitude() {
        let least = (-1.0_f64).next_up();
        for (cells, middle) in FINE_MESHES.into_iter().zip([414_403, 1_000_000, 2_097_152]) {
            for cell in middle - 3..middle + 3 {
                let found = wave_density(least, edges(axis_of(cells), cell));
                assert!(found > 0.0, "cell {cell} of {cells}: {found}");
                assert!(found <= 1.0e-9, "φ is near 1 in cell {cell} of {cells}: {found}");
            }
        }
    }

    // Goal: Shu and Osher's averages are those of the module doc's formula: the left state to
    // x = 0.1, and ahead of it a gas at rest whose density is 1 + 0.2 sin(50x − 25). Method: the
    // density behind, bit for bit, and its momentum and energy up to rounding; the density in
    // narrow cells at a crest, a trough and a zero of the sine, where its average is near the
    // value there; and the cell that holds the jump.
    #[test]
    fn shu_and_osher_s_averages_are_the_formula_s() {
        let parameters = EulerParameters::new(1.4);
        let average = |low: f64, high: f64| {
            values_of(Profile::ShuOsher.average(Edges { low, high }, parameters))
        };
        let [density, momentum, _, _, energy] = average(0.05, 0.1);
        assert_eq!(density.to_bits(), 3.857_143_f64.to_bits(), "the density behind");
        assert!((momentum - 3.857_143 * 2.629_369).abs() <= 1.0e-14, "the momentum: {momentum}");
        let kinetic = 0.5 * 3.857_143 * 2.629_369 * 2.629_369;
        assert!((energy - (10.333_33 / 0.4 + kinetic)).abs() <= 1.0e-13, "the energy: {energy}");
        // sin(50x − 25) is 0 at x = ½, 1 at ½ + π/100 and −1 at ½ − π/100.
        let quarter = PI / 100.0;
        for (middle, expected) in [(0.5, 1.0), (0.5 + quarter, 1.2), (0.5 - quarter, 0.8)] {
            let [ahead, along, across, upward, total] = average(middle - 1.0e-5, middle + 1.0e-5);
            assert!((ahead - expected).abs() <= 1.0e-7, "the density at {middle}: {ahead}");
            assert_eq!([along, across, upward].map(f64::to_bits), [0; 3], "a gas at rest");
            assert!((total - 2.5).abs() <= 1.0e-15, "its energy: {total}");
        }
        let [mixed, ..] = average(0.09, 0.11);
        let [above, ..] = average(0.1, 0.11);
        let expected = 0.5 * 3.857_143 + 0.5 * above;
        assert!((mixed - expected).abs() <= 1.0e-14, "the cell of the jump: {mixed}");
    }

    // Goal: two cells, the fewest of an active axis, are set along whichever axis is active, with u
    // along it and v and w along the next two in cyclic order, and no ghost cell is. Method: the
    // two sides of a shock tube, in a block with one ghost cell on each side of them.
    #[test]
    fn two_cells_along_any_axis_take_the_two_states() {
        let (parameters, profile) = read(&["euler.jump=0.5"]).expect("the problem takes a half");
        let (left, right) = ([6.0, 10.0, 14.0], [221.0, 247.0, 299.0]);
        // The momenta along x, y and z of a state whose momenta in the frame of the axis are given.
        let turned = |cells: [u32; 3], [normal, first, second]: [f64; 3]| match cells {
            [2, 1, 1] => [normal, first, second],
            [1, 2, 1] => [second, normal, first],
            _ => [first, second, normal],
        };
        for cells in [[2, 1, 1], [1, 2, 1], [1, 1, 2]] {
            let interior = {
                let [row, along_y, along_z] = cells.map(CellCount::new);
                InteriorCells { row, along_y, along_z }
            };
            let layout = BlockLayout::new(interior, CellCount::new(1), Euler::COUNT);
            let geometry = {
                let axis = |count| AxisGeometry { origin: 0.0, spacing: 1.0 / f64::from(count) };
                let [row, along_y, along_z] = cells.map(axis);
                Geometry { row, along_y, along_z }
            };
            let mut values = [-7.0_f64; 5 * 4];
            let mut block = BlockMut::new(layout, geometry, &mut values);
            let problem = Chosen::<EulerDonorCellHllc>(PhantomData);
            problem.initial_conditions(&parameters, &profile, &mut block);
            let [left_x, left_y, left_z] = turned(cells, left);
            let [right_x, right_y, right_z] = turned(cells, right);
            let pairs = [
                [2.0, 13.0],
                [left_x, right_x],
                [left_y, right_y],
                [left_z, right_z],
                [105.0, 58.0 + 6.5 * 1179.0],
            ];
            let expected = pairs.map(|[first, second]| [-7.0, first, second, -7.0]);
            let bits = |averages: &[f64]| -> Vec<u64> {
                averages.iter().map(|average| average.to_bits()).collect()
            };
            assert_eq!(bits(&values), bits(expected.as_flattened()), "{cells:?}: {values:?}");
        }
    }
}
