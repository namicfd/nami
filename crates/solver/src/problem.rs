//! The `Problem` trait and the combination type that a problem selects (ADR-0037).
//!
//! A run is a compiled combination of extension points (ADR-0037, point 1). A problem names its
//! combination as a type that implements [`Combination`], lists the keys of its configuration,
//! turns the configuration into the equation system's parameters and its own settings, and sets
//! the initial conditions from them. Each combination lists the boundary conditions that a run may
//! choose, of those that nami has ([`Boundary`]). User boundary conditions come later.
//!
//! Two small traits tie the extension points of `kernels` to the solver:
//!
//! - [`Variables`] maps an equation system's named state structs onto the variables of a block's
//!   rows, one accessor per system (ADR-0043). The solver reads a cell's state through it, one
//!   variable at a time, with typed gathers. It runs once per face or per cell, so it checks no
//!   value: per-face checks belong in `kernels`, as `debug_assert!` and a flag that the face loop
//!   asserts once per row (ADR-0043, ADR-20261215-1518), and the kernels' assertions on every row
//!   they write and the solver's per-block backstop cover finiteness.
//! - [`BlockCoordinates`] builds a coordinate system from a block's geometry.
//!
//! [`AdvectionDonorCellLlf`] is M0's combination: linear advection, donor cell, LLF, forward
//! Euler, Cartesian coordinates, periodic boundaries. M0b adds thirteen, one per row of its
//! table of combinations (`docs/exec-plans/active/m0b-higher-order/plan.md`, open question 2):
//! [`AdvectionDonorCellHlle`], and PLM with the minmod, van Leer or MC limiter, with LLF or HLLE,
//! under SSP-RK2 or SSP-RK3, such as [`AdvectionPlmMinmodLlfSspRk2`]. M1 adds twenty-one for
//! Burgers' equation, one per Burgers row of `reference::combinations::TABLE`
//! (`docs/exec-plans/active/m1-burgers/plan.md`, decision 1): donor cell under forward Euler with
//! LLF, HLLE or the exact Riemann solver, such as [`BurgersDonorCellExact`], and PLM with each
//! limiter and each of the three under SSP-RK2 or SSP-RK3, such as [`BurgersPlmMcExactSspRk3`].
//! M2 adds twenty-one for the Euler equations of gas dynamics, one per Euler row of that table
//! (`docs/exec-plans/active/m2-euler/plan.md`, `m2-reference-rows`), paired as Burgers' are with
//! HLLC in place of the exact solver, such as [`EulerDonorCellHllc`] and [`EulerPlmMcHllcSspRk3`],
//! each with periodic or outflow boundaries.
//! M3 adds fourteen for the shallow water equations over a bed, one per shallow water row of
//! that table (`docs/exec-plans/active/m3-shallow-water/plan.md`, `m3-reference-rows`): donor
//! cell and PLM as before, with hydrostatic reconstruction over LLF or HLLE and the source of
//! the bed, such as [`ShallowWaterDonorCellLlf`] and [`ShallowWaterPlmMcHlleSspRk3`], along x,
//! y or both, each with periodic or outflow boundaries.
//! [`COMBINATIONS`] lists them all, as it lists every combination declared here.
//!
//! A problem binary may compile several combinations and run the one that its configuration
//! chooses at init (ADR-0035, point 2; ADR-0037, point 1): `crate::cli` reads the [`Scheme`] of
//! the configuration and runs the combination whose [`Selectable::SCHEME`] it is. A
//! reconstruction's and a Riemann solver's names come from [`Named`], an integrator's from its
//! table, each spelt as `reference::combinations::TABLE` spells it.

use core::fmt;

use base::rows::{VariableCount, VariableIndex};
use kernels::advection::{Advection, Scalar};
use kernels::burgers::{Burgers, ExactBurgers};
use kernels::coordinates::{Cartesian, Coordinates};
use kernels::euler::hllc::Hllc;
use kernels::euler::{Euler, EulerConserved, EulerPrimitive};
use kernels::integrator::{FORWARD_EULER, SSP_RK2, SSP_RK3, Table};
use kernels::limiter::{Minmod, MonotonizedCentral, VanLeer};
use kernels::reconstruct::{DonorCell, Plm, Reconstruction};
use kernels::riemann::{Hlle, LocalLaxFriedrichs, RiemannSolver};
use kernels::shallow_water::hydrostatic::{BedSource, Hydrostatic};
use kernels::shallow_water::{ShallowWater, ShallowWaterConserved, ShallowWaterPrimitive};
use kernels::source::{NoSource, SourceTerm};
use kernels::system::{AdmissibleStates, Direction, EquationSystem, WaveSpeedBounds};
use mesh::block::{BlockMut, Geometry};

use crate::config::{Config, Key};
use crate::output::FieldOutput;
use crate::reduction::NoOwn;
use crate::time_loop::InitError;

/// The extension points that a run is compiled with (ADR-0037, point 2), named as types.
///
/// The boundary condition of a run is not part of it: the configuration chooses it at init, for
/// each block face, among those that the combination allows ([`Combination::BOUNDARIES`]).
pub trait Combination {
    /// The equation system, with the bounds on its Riemann fan, its admissible states, which the
    /// solver holds every state it converts to, and its variables.
    type System: WaveSpeedBounds + AdmissibleStates + Variables;
    /// The reconstruction of face states from cell averages; its ghost width sets the block's.
    type Reconstruction: Reconstruction;
    /// The numerical flux at a face.
    type Riemann: RiemannSolver<Self::System>;
    /// The source term, which the solver adds in every stage. [`NoSource`] where there is none: the
    /// solver then allocates nothing for it and skips it. It has no default, so that each
    /// combination states its own.
    type Source: SourceTerm<Self::System>;
    /// The face areas and cell volumes.
    type Coordinates: BlockCoordinates;
    /// The boundary conditions that a run may choose, at least one: those of the combination's row
    /// in `reference::combinations::TABLE`, whose checks run it with each. `Solver::init` refuses
    /// another. It has no default, so that each combination states its own.
    const BOUNDARIES: &'static [Boundary];
    /// The time integrator: a table of stages in the 3S* form.
    const INTEGRATOR: Table;
    /// The largest Courant number ν at which the scheme keeps the claims of its row in
    /// `reference::combinations::TABLE` along one axis, in (0, 1]: the row's `courant_limit`,
    /// which the row's doc comment derives. For linear advection it is 1 for donor cell under
    /// forward Euler, which is monotone for ν ≤ 1, and ½ for PLM under SSP-RK2 or SSP-RK3,
    /// which is TVD for ν ≤ ½ (the M0b plan, Numerics); Burgers' rows derive theirs per Riemann
    /// solver (the M1 plan, Courant limits), and Euler's and shallow water's on the linearised
    /// system. A run with d active axes may use at most this divided by d, the row's
    /// `courant_limit_for` (the M4 plan, Several axes): `Solver::init` refuses a larger
    /// `time.courant`. It has no default, so that each combination states its own.
    const COURANT_MAX: f64;
}

/// A boundary condition of a block's face. `crate::time_loop` fills the face's ghost cells by it
/// at every stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Boundary {
    /// The face joins the opposite one: its ghost cells are the interior cells there.
    Periodic,
    /// Zero gradient: each ghost cell is a copy of the interior cell next to the face.
    Outflow,
}

impl Boundary {
    /// Every boundary condition of nami.
    pub const ALL: [Self; 2] = [Self::Periodic, Self::Outflow];

    /// The value of `mesh.boundary` that chooses it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Periodic => "periodic",
            Self::Outflow => "outflow",
        }
    }
}

/// The name of a component of a combination.
///
/// A reconstruction's or a Riemann solver's is the one that the configuration's `scheme` keys and
/// `reference::combinations::TABLE` spell, `PLM MC` for PLM with the MC limiter, say. An equation
/// system's is the one that an output's index records (`crate::output`).
pub trait Named {
    /// The component's name.
    const NAME: &'static str;
}

impl Named for DonorCell {
    const NAME: &'static str = "donor cell";
}

impl Named for Plm<Minmod> {
    const NAME: &'static str = "PLM minmod";
}

impl Named for Plm<VanLeer> {
    const NAME: &'static str = "PLM van Leer";
}

impl Named for Plm<MonotonizedCentral> {
    const NAME: &'static str = "PLM MC";
}

impl Named for LocalLaxFriedrichs {
    const NAME: &'static str = "LLF";
}

impl Named for Hlle {
    const NAME: &'static str = "HLLE";
}

impl Named for ExactBurgers {
    const NAME: &'static str = "exact";
}

impl Named for Hllc {
    const NAME: &'static str = "HLLC";
}

impl Named for Hydrostatic<LocalLaxFriedrichs> {
    const NAME: &'static str = "hydrostatic LLF";
}

impl Named for Hydrostatic<Hlle> {
    const NAME: &'static str = "hydrostatic HLLE";
}

impl Named for Advection {
    const NAME: &'static str = "advection";
}

impl Named for Burgers {
    const NAME: &'static str = "burgers";
}

impl Named for Euler {
    const NAME: &'static str = "euler";
}

impl Named for ShallowWater {
    const NAME: &'static str = "shallow";
}

/// The components of a combination that a configuration chooses (ADR-0035, point 2), each
/// spelt as `reference::combinations::TABLE` spells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scheme<'name> {
    /// The reconstruction, such as `PLM MC`.
    pub reconstruction: &'name str,
    /// The Riemann solver, such as `HLLE`.
    pub riemann_solver: &'name str,
    /// The time integrator, such as `SSP-RK3`.
    pub integrator: &'name str,
}

impl fmt::Display for Scheme<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { reconstruction, riemann_solver, integrator } = self;
        write!(f, "{reconstruction} / {riemann_solver} / {integrator}")
    }
}

/// A combination that a configuration can choose: one whose reconstruction and Riemann solver
/// are [`Named`]. Its integrator is named by its table.
pub trait Selectable: Combination {
    /// The components that choose the combination.
    const SCHEME: Scheme<'static>;
}

impl<C> Selectable for C
where
    C: Combination,
    C::Reconstruction: Named,
    C::Riemann: Named,
{
    const SCHEME: Scheme<'static> = {
        let scheme = Scheme {
            reconstruction: <C::Reconstruction as Named>::NAME,
            riemann_solver: <C::Riemann as Named>::NAME,
            integrator: C::INTEGRATOR.name(),
        };
        assert!(!scheme.reconstruction.is_empty(), "a scheme names its reconstruction");
        assert!(!scheme.riemann_solver.is_empty(), "a scheme names its Riemann solver");
        assert!(!scheme.integrator.is_empty(), "a scheme names its integrator");
        scheme
    };
}

/// The equation system of a combination.
pub type SystemOf<C> = <C as Combination>::System;

/// The parameters of a combination's equation system.
pub type ParametersOf<C> = <SystemOf<C> as EquationSystem>::Parameters;

/// A problem: its combination, its configuration and its initial conditions.
pub trait Problem {
    /// The extension points the problem runs with.
    type Combination: Combination;

    /// The problem's name, which every output's index records with the parameters that define the
    /// problem (`crate::config::Key::defines_problem`), so that a reader knows whether a solution
    /// it holds is this problem's (ADR-20261217-0001, point 5). One line, not empty.
    const NAME: &'static str;

    /// Every key of the problem's configuration: the solver's keys
    /// (`crate::time_loop::SOLVER_KEYS`) and the problem's own.
    const SCHEMA: &'static [Key];

    /// The problem's own settings, read from its keys of the configuration, that are not
    /// parameters of the equation system: a choice of initial profile, say. `()` for a problem
    /// without any.
    type Settings;

    /// The parameters of the equation system, in the global frame, and the problem's own
    /// settings, both from the configuration. The solver calls it once, at init, and hands both
    /// to [`Problem::initial_conditions`].
    ///
    /// # Errors
    ///
    /// An [`InitError`] whose reason is `InitReason::Configuration` and whose message names the
    /// key, for a value that the configuration's kinds allow but the problem cannot use
    /// (ADR-0037, point 1).
    fn parameters(
        &self,
        config: &Config,
    ) -> Result<(ParametersOf<Self::Combination>, Self::Settings), InitError>;

    /// Writes the conserved cell averages of the interior of `block`, every variable, from the
    /// `parameters` and `settings` that [`Problem::parameters`] returned. The solver fills the
    /// ghost cells, and refuses a block whose interior is not finite afterwards.
    fn initial_conditions(
        &self,
        parameters: &ParametersOf<Self::Combination>,
        settings: &Self::Settings,
        block: &mut BlockMut<'_>,
    );

    /// Hands `taker` the type that writes the output kinds which the problem adds to nami's own
    /// (`crate::output::FieldOutput`; ADR-20261222-2149), and returns what it makes of it.
    ///
    /// A problem without such a kind keeps this body. One with kinds of its own declares them in
    /// its schema, with `crate::cli::key_outputs`, and writes `taker.take::<Kinds>()` here for its
    /// type `Kinds`. It is a method because an associated type has no default in Rust, and most
    /// problems add no kind.
    #[must_use]
    fn own_outputs<Taker: OwnOutputs>(taker: Taker) -> Taker::Taken {
        taker.take::<NoOwn>()
    }
}

/// What [`Problem::own_outputs`] hands the type of a problem's own output kinds to: the command
/// line, which then runs the problem with them.
pub trait OwnOutputs {
    /// What taking the type gives.
    type Taken;

    /// Takes the type `Own`.
    fn take<Own: FieldOutput>(self) -> Self::Taken;
}

/// How an equation system's named state structs map onto the variables of a block's rows, one
/// accessor per system (ADR-0043), the directions that it can run along, and along how many of
/// them at once.
///
/// Conserved and primitive states have the same variables, in the same order: variable `v` of a
/// block holds the `v`-th field of the conserved state, and the reconstruction's rows hold the
/// `v`-th field of the primitive state.
pub trait Variables: EquationSystem {
    /// The variables of a state: the rows that a block holds per cell.
    const COUNT: VariableCount;

    /// The directions that a run of the system may have as its active axes, at least one:
    /// those whose face frame the system has. `Solver::init` refuses another. It has no
    /// default, so that each system states its own.
    const DIRECTIONS: &'static [Direction];

    /// The most axes that a run of the system may have active at once, from 1 to the number of
    /// [`Variables::DIRECTIONS`]. `Solver::init` refuses more. It is 1 unless a system states
    /// more, which it may once `reference::multi_axis` has a contract for it that its combinations
    /// pass: a system that says nothing is refused several axes, never run along them unchecked.
    const ACTIVE_AXES_MAX: u32 = 1;

    /// The conserved state whose variable `v` has the value `value(v)`.
    fn conserved_load<Read: FnMut(VariableIndex) -> f64>(value: Read) -> Self::Conserved;

    /// The primitive state whose variable `v` has the value `value(v)`.
    fn primitive_load<Read: FnMut(VariableIndex) -> f64>(value: Read) -> Self::Primitive;

    /// Hands the value of each variable of `state` to `store`, in variable order.
    fn conserved_store<Write: FnMut(VariableIndex, f64)>(state: Self::Conserved, store: Write);

    /// Hands the value of each variable of `state` to `store`, in variable order.
    fn primitive_store<Write: FnMut(VariableIndex, f64)>(state: Self::Primitive, store: Write);
}

/// The one variable of linear advection: the scalar u.
const ADVECTED: VariableIndex = VariableIndex::new(0);

impl Variables for Advection {
    const COUNT: VariableCount = VariableCount::new(1);
    const DIRECTIONS: &'static [Direction] = &Direction::ALL;

    fn conserved_load<Read: FnMut(VariableIndex) -> f64>(mut value: Read) -> Scalar {
        Scalar { value: value(ADVECTED) }
    }

    fn primitive_load<Read: FnMut(VariableIndex) -> f64>(mut value: Read) -> Scalar {
        Scalar { value: value(ADVECTED) }
    }

    fn conserved_store<Write: FnMut(VariableIndex, f64)>(state: Scalar, mut store: Write) {
        store(ADVECTED, state.value);
    }

    fn primitive_store<Write: FnMut(VariableIndex, f64)>(state: Scalar, mut store: Write) {
        store(ADVECTED, state.value);
    }
}

/// The one variable of Burgers' equation: the scalar u.
const BURGERS_SCALAR: VariableIndex = VariableIndex::new(0);

impl Variables for Burgers {
    const COUNT: VariableCount = VariableCount::new(1);
    const DIRECTIONS: &'static [Direction] = &Direction::ALL;

    fn conserved_load<Read: FnMut(VariableIndex) -> f64>(mut value: Read) -> Scalar {
        Scalar { value: value(BURGERS_SCALAR) }
    }

    fn primitive_load<Read: FnMut(VariableIndex) -> f64>(mut value: Read) -> Scalar {
        Scalar { value: value(BURGERS_SCALAR) }
    }

    fn conserved_store<Write: FnMut(VariableIndex, f64)>(state: Scalar, mut store: Write) {
        store(BURGERS_SCALAR, state.value);
    }

    fn primitive_store<Write: FnMut(VariableIndex, f64)>(state: Scalar, mut store: Write) {
        store(BURGERS_SCALAR, state.value);
    }
}

/// The density of the Euler equations, conserved and primitive.
const EULER_DENSITY: VariableIndex = VariableIndex::new(0);

/// The components along x, y and z of the momentum of the Euler equations in a conserved state, and
/// of the velocity in a primitive one.
const EULER_VECTOR: [VariableIndex; 3] =
    [VariableIndex::new(1), VariableIndex::new(2), VariableIndex::new(3)];

/// The total energy of the Euler equations in a conserved state, and the pressure in a primitive
/// one.
const EULER_ENERGY: VariableIndex = VariableIndex::new(4);

/// The five values of a state of the Euler equations, in variable order: the density, the vector
/// and the energy or the pressure.
fn euler_load<Read: FnMut(VariableIndex) -> f64>(mut value: Read) -> (f64, [f64; 3], f64) {
    (value(EULER_DENSITY), EULER_VECTOR.map(&mut value), value(EULER_ENERGY))
}

/// Hands the five values of a state of the Euler equations to `store`, in variable order.
fn euler_store<Write: FnMut(VariableIndex, f64)>(state: (f64, [f64; 3], f64), mut store: Write) {
    store(EULER_DENSITY, state.0);
    EULER_VECTOR.into_iter().zip(state.1).for_each(|(index, value)| store(index, value));
    store(EULER_ENERGY, state.2);
}

impl Variables for Euler {
    const ACTIVE_AXES_MAX: u32 = 3;
    const COUNT: VariableCount = VariableCount::new(5);
    const DIRECTIONS: &'static [Direction] = &Direction::ALL;

    fn conserved_load<Read: FnMut(VariableIndex) -> f64>(value: Read) -> EulerConserved {
        let (density, momentum, energy) = euler_load(value);
        EulerConserved { density, momentum, energy }
    }

    fn primitive_load<Read: FnMut(VariableIndex) -> f64>(value: Read) -> EulerPrimitive {
        let (density, velocity, pressure) = euler_load(value);
        EulerPrimitive { density, velocity, pressure }
    }

    fn conserved_store<Write: FnMut(VariableIndex, f64)>(state: EulerConserved, store: Write) {
        euler_store((state.density, state.momentum, state.energy), store);
    }

    fn primitive_store<Write: FnMut(VariableIndex, f64)>(state: EulerPrimitive, store: Write) {
        euler_store((state.density, state.velocity, state.pressure), store);
    }
}

/// The depth of the shallow water equations, conserved and primitive.
const SHALLOW_WATER_DEPTH: VariableIndex = VariableIndex::new(0);

/// The components along x and y of the momentum of the shallow water equations in a conserved
/// state, and of the velocity in a primitive one.
const SHALLOW_WATER_VECTOR: [VariableIndex; 2] = [VariableIndex::new(1), VariableIndex::new(2)];

/// The height of the bed of the shallow water equations, conserved and primitive.
const SHALLOW_WATER_BED: VariableIndex = VariableIndex::new(3);

/// The four values of a state of the shallow water equations, in variable order: the depth, the
/// vector and the bed.
fn shallow_water_load<Read: FnMut(VariableIndex) -> f64>(mut value: Read) -> (f64, [f64; 2], f64) {
    (value(SHALLOW_WATER_DEPTH), SHALLOW_WATER_VECTOR.map(&mut value), value(SHALLOW_WATER_BED))
}

/// Hands the four values of a state of the shallow water equations to `store`, in variable order.
fn shallow_water_store<Write: FnMut(VariableIndex, f64)>(
    state: (f64, [f64; 2], f64),
    mut store: Write,
) {
    store(SHALLOW_WATER_DEPTH, state.0);
    SHALLOW_WATER_VECTOR.into_iter().zip(state.1).for_each(|(index, value)| store(index, value));
    store(SHALLOW_WATER_BED, state.2);
}

impl Variables for ShallowWater {
    const ACTIVE_AXES_MAX: u32 = 2;
    const COUNT: VariableCount = VariableCount::new(4);
    /// x and y: z is the vertical, along which the equations are integrated over the depth.
    const DIRECTIONS: &'static [Direction] = &[Direction::AlongX, Direction::AlongY];

    fn conserved_load<Read: FnMut(VariableIndex) -> f64>(value: Read) -> ShallowWaterConserved {
        let (depth, momentum, bed) = shallow_water_load(value);
        ShallowWaterConserved { depth, momentum, bed }
    }

    fn primitive_load<Read: FnMut(VariableIndex) -> f64>(value: Read) -> ShallowWaterPrimitive {
        let (depth, velocity, bed) = shallow_water_load(value);
        ShallowWaterPrimitive { depth, velocity, bed }
    }

    fn conserved_store<Write: FnMut(VariableIndex, f64)>(
        state: ShallowWaterConserved,
        store: Write,
    ) {
        shallow_water_store((state.depth, state.momentum, state.bed), store);
    }

    fn primitive_store<Write: FnMut(VariableIndex, f64)>(
        state: ShallowWaterPrimitive,
        store: Write,
    ) {
        shallow_water_store((state.depth, state.velocity, state.bed), store);
    }
}

/// A coordinate system that the solver builds for each block from its geometry.
pub trait BlockCoordinates: Coordinates + Sized {
    /// The coordinates of a block at `geometry`.
    fn of_block(geometry: &Geometry) -> Self;
}

impl BlockCoordinates for Cartesian {
    /// Cartesian coordinates with the block's spacing along x, y and z.
    fn of_block(geometry: &Geometry) -> Self {
        geometry.assert_admissible();
        Self::new([geometry.row.spacing, geometry.along_y.spacing, geometry.along_z.spacing])
    }
}

/// The name of each type that implements [`Combination`] in this crate outside test code, one
/// entry per type.
///
/// Every selectable combination is verified (ADR-0042, point 1), and this is the list that a new
/// one cannot avoid: tidy's `combination-listed` rule fails an `impl Combination` in the `src`
/// of any crate under `crates/`, outside test code, that is not in this file or whose type is
/// not named here. Each entry's type name starts with its system's, `Advection`, `Burgers`,
/// `Euler` or `ShallowWater`, and that picks the one test file that runs it:
/// `tests/advection_reference.rs` for linear advection, `tests/burgers_reference.rs` for
/// Burgers' equation, `tests/euler_reference.rs` for the Euler equations and
/// `tests/shallow_water_reference.rs` for the shallow water equations. Each fails an entry of
/// its system that has no line in its list of the combinations it runs or no row in
/// `reference::combinations::TABLE`, and an entry that none of the files runs, and runs the checks
/// of each entry's row on it. A row with no entry does not fail, since a reference lands before the
/// combination it tests.
pub const COMBINATIONS: [&str; 70] = [
    "AdvectionDonorCellLlf",
    "AdvectionDonorCellHlle",
    "AdvectionPlmMinmodLlfSspRk2",
    "AdvectionPlmMinmodLlfSspRk3",
    "AdvectionPlmMinmodHlleSspRk2",
    "AdvectionPlmMinmodHlleSspRk3",
    "AdvectionPlmVanLeerLlfSspRk2",
    "AdvectionPlmVanLeerLlfSspRk3",
    "AdvectionPlmVanLeerHlleSspRk2",
    "AdvectionPlmVanLeerHlleSspRk3",
    "AdvectionPlmMcLlfSspRk2",
    "AdvectionPlmMcLlfSspRk3",
    "AdvectionPlmMcHlleSspRk2",
    "AdvectionPlmMcHlleSspRk3",
    "BurgersDonorCellLlf",
    "BurgersDonorCellHlle",
    "BurgersDonorCellExact",
    "BurgersPlmMinmodLlfSspRk2",
    "BurgersPlmMinmodLlfSspRk3",
    "BurgersPlmMinmodHlleSspRk2",
    "BurgersPlmMinmodHlleSspRk3",
    "BurgersPlmMinmodExactSspRk2",
    "BurgersPlmMinmodExactSspRk3",
    "BurgersPlmVanLeerLlfSspRk2",
    "BurgersPlmVanLeerLlfSspRk3",
    "BurgersPlmVanLeerHlleSspRk2",
    "BurgersPlmVanLeerHlleSspRk3",
    "BurgersPlmVanLeerExactSspRk2",
    "BurgersPlmVanLeerExactSspRk3",
    "BurgersPlmMcLlfSspRk2",
    "BurgersPlmMcLlfSspRk3",
    "BurgersPlmMcHlleSspRk2",
    "BurgersPlmMcHlleSspRk3",
    "BurgersPlmMcExactSspRk2",
    "BurgersPlmMcExactSspRk3",
    "EulerDonorCellLlf",
    "EulerDonorCellHlle",
    "EulerDonorCellHllc",
    "EulerPlmMinmodLlfSspRk2",
    "EulerPlmMinmodLlfSspRk3",
    "EulerPlmMinmodHlleSspRk2",
    "EulerPlmMinmodHlleSspRk3",
    "EulerPlmMinmodHllcSspRk2",
    "EulerPlmMinmodHllcSspRk3",
    "EulerPlmVanLeerLlfSspRk2",
    "EulerPlmVanLeerLlfSspRk3",
    "EulerPlmVanLeerHlleSspRk2",
    "EulerPlmVanLeerHlleSspRk3",
    "EulerPlmVanLeerHllcSspRk2",
    "EulerPlmVanLeerHllcSspRk3",
    "EulerPlmMcLlfSspRk2",
    "EulerPlmMcLlfSspRk3",
    "EulerPlmMcHlleSspRk2",
    "EulerPlmMcHlleSspRk3",
    "EulerPlmMcHllcSspRk2",
    "EulerPlmMcHllcSspRk3",
    "ShallowWaterDonorCellLlf",
    "ShallowWaterDonorCellHlle",
    "ShallowWaterPlmMinmodLlfSspRk2",
    "ShallowWaterPlmMinmodLlfSspRk3",
    "ShallowWaterPlmMinmodHlleSspRk2",
    "ShallowWaterPlmMinmodHlleSspRk3",
    "ShallowWaterPlmVanLeerLlfSspRk2",
    "ShallowWaterPlmVanLeerLlfSspRk3",
    "ShallowWaterPlmVanLeerHlleSspRk2",
    "ShallowWaterPlmVanLeerHlleSspRk3",
    "ShallowWaterPlmMcLlfSspRk2",
    "ShallowWaterPlmMcLlfSspRk3",
    "ShallowWaterPlmMcHlleSspRk2",
    "ShallowWaterPlmMcHlleSspRk3",
];

/// The boundary conditions of every combination of linear advection and of Burgers' equation: their
/// rows in `reference::combinations::TABLE` list the periodic one only.
const BOUNDARIES_PERIODIC: &[Boundary] = &[Boundary::Periodic];

/// The largest Courant number of linear advection's donor cell under forward Euler, with LLF or
/// HLLE: 1. Both fluxes are the upwind flux for linear advection, and upwind's new average is the
/// convex combination (1 − ν) ūᵢ + ν ūᵢ₋₁ for a > 0, monotone for ν ≤ 1 (R. J. `LeVeque`, *Finite
/// Volume Methods for Hyperbolic Problems*, 2002, § 4.4).
const COURANT_MAX_DONOR_CELL: f64 = 1.0;

/// The largest Courant number of linear advection's PLM with the minmod, van Leer or MC limiter,
/// under SSP-RK2 or SSP-RK3: ½. Each limiter lies in Sweby's TVD region, 0 ≤ φ(r) ≤ 2 and 0 ≤
/// φ(r)/r ≤ 2 (Sweby 1984), so the incremental coefficient of Harten's lemma of one forward-Euler
/// step lies in [0, 2ν], and the step is TVD for ν ≤ ½ (Harten 1983). SSP-RK2 and SSP-RK3 are
/// convex combinations of forward-Euler steps, with SSP coefficient 1, so they keep that bound
/// (Gottlieb and Shu 1998).
const COURANT_MAX_PLM: f64 = 0.5;

/// M0's combination: linear advection, donor cell, LLF, forward Euler and Cartesian coordinates,
/// with periodic boundaries (the M0 plan, `docs/exec-plans/active/m0-advection/plan.md`).
#[derive(Clone, Copy, Debug)]
pub struct AdvectionDonorCellLlf;

impl Combination for AdvectionDonorCellLlf {
    type Coordinates = Cartesian;
    type Reconstruction = DonorCell;
    type Riemann = LocalLaxFriedrichs;
    type Source = NoSource;
    type System = Advection;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_DONOR_CELL;
    const INTEGRATOR: Table = FORWARD_EULER;
}

/// M0's combination with the HLLE flux, which is the upwind flux for linear advection, as LLF
/// is: donor cell, HLLE, forward Euler and Cartesian coordinates, with periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct AdvectionDonorCellHlle;

impl Combination for AdvectionDonorCellHlle {
    type Coordinates = Cartesian;
    type Reconstruction = DonorCell;
    type Riemann = Hlle;
    type Source = NoSource;
    type System = Advection;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_DONOR_CELL;
    const INTEGRATOR: Table = FORWARD_EULER;
}

/// Linear advection with PLM and the minmod limiter, LLF and SSP-RK2, in Cartesian coordinates
/// with periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct AdvectionPlmMinmodLlfSspRk2;

impl Combination for AdvectionPlmMinmodLlfSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<Minmod>;
    type Riemann = LocalLaxFriedrichs;
    type Source = NoSource;
    type System = Advection;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_PLM;
    const INTEGRATOR: Table = SSP_RK2;
}

/// Linear advection with PLM and the minmod limiter, LLF and SSP-RK3, in Cartesian coordinates
/// with periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct AdvectionPlmMinmodLlfSspRk3;

impl Combination for AdvectionPlmMinmodLlfSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<Minmod>;
    type Riemann = LocalLaxFriedrichs;
    type Source = NoSource;
    type System = Advection;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_PLM;
    const INTEGRATOR: Table = SSP_RK3;
}

/// Linear advection with PLM and the minmod limiter, HLLE and SSP-RK2, in Cartesian coordinates
/// with periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct AdvectionPlmMinmodHlleSspRk2;

impl Combination for AdvectionPlmMinmodHlleSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<Minmod>;
    type Riemann = Hlle;
    type Source = NoSource;
    type System = Advection;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_PLM;
    const INTEGRATOR: Table = SSP_RK2;
}

/// Linear advection with PLM and the minmod limiter, HLLE and SSP-RK3, in Cartesian coordinates
/// with periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct AdvectionPlmMinmodHlleSspRk3;

impl Combination for AdvectionPlmMinmodHlleSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<Minmod>;
    type Riemann = Hlle;
    type Source = NoSource;
    type System = Advection;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_PLM;
    const INTEGRATOR: Table = SSP_RK3;
}

/// Linear advection with PLM and the van Leer limiter, LLF and SSP-RK2, in Cartesian
/// coordinates with periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct AdvectionPlmVanLeerLlfSspRk2;

impl Combination for AdvectionPlmVanLeerLlfSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<VanLeer>;
    type Riemann = LocalLaxFriedrichs;
    type Source = NoSource;
    type System = Advection;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_PLM;
    const INTEGRATOR: Table = SSP_RK2;
}

/// Linear advection with PLM and the van Leer limiter, LLF and SSP-RK3, in Cartesian
/// coordinates with periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct AdvectionPlmVanLeerLlfSspRk3;

impl Combination for AdvectionPlmVanLeerLlfSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<VanLeer>;
    type Riemann = LocalLaxFriedrichs;
    type Source = NoSource;
    type System = Advection;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_PLM;
    const INTEGRATOR: Table = SSP_RK3;
}

/// Linear advection with PLM and the van Leer limiter, HLLE and SSP-RK2, in Cartesian
/// coordinates with periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct AdvectionPlmVanLeerHlleSspRk2;

impl Combination for AdvectionPlmVanLeerHlleSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<VanLeer>;
    type Riemann = Hlle;
    type Source = NoSource;
    type System = Advection;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_PLM;
    const INTEGRATOR: Table = SSP_RK2;
}

/// Linear advection with PLM and the van Leer limiter, HLLE and SSP-RK3, in Cartesian
/// coordinates with periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct AdvectionPlmVanLeerHlleSspRk3;

impl Combination for AdvectionPlmVanLeerHlleSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<VanLeer>;
    type Riemann = Hlle;
    type Source = NoSource;
    type System = Advection;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_PLM;
    const INTEGRATOR: Table = SSP_RK3;
}

/// Linear advection with PLM and the MC limiter, LLF and SSP-RK2, in Cartesian coordinates with
/// periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct AdvectionPlmMcLlfSspRk2;

impl Combination for AdvectionPlmMcLlfSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<MonotonizedCentral>;
    type Riemann = LocalLaxFriedrichs;
    type Source = NoSource;
    type System = Advection;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_PLM;
    const INTEGRATOR: Table = SSP_RK2;
}

/// Linear advection with PLM and the MC limiter, LLF and SSP-RK3, in Cartesian coordinates with
/// periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct AdvectionPlmMcLlfSspRk3;

impl Combination for AdvectionPlmMcLlfSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<MonotonizedCentral>;
    type Riemann = LocalLaxFriedrichs;
    type Source = NoSource;
    type System = Advection;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_PLM;
    const INTEGRATOR: Table = SSP_RK3;
}

/// Linear advection with PLM and the MC limiter, HLLE and SSP-RK2, in Cartesian coordinates with
/// periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct AdvectionPlmMcHlleSspRk2;

impl Combination for AdvectionPlmMcHlleSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<MonotonizedCentral>;
    type Riemann = Hlle;
    type Source = NoSource;
    type System = Advection;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_PLM;
    const INTEGRATOR: Table = SSP_RK2;
}

/// Linear advection with PLM and the MC limiter, HLLE and SSP-RK3, in Cartesian coordinates with
/// periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct AdvectionPlmMcHlleSspRk3;

impl Combination for AdvectionPlmMcHlleSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<MonotonizedCentral>;
    type Riemann = Hlle;
    type Source = NoSource;
    type System = Advection;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_PLM;
    const INTEGRATOR: Table = SSP_RK3;
}

/// The largest Courant number of Burgers' equation with donor cell, LLF and forward Euler: ⅓,
/// the `courant_limit` of its row in `reference::combinations::TABLE`, whose doc comment derives
/// it. LLF's speed, the larger magnitude of the two states, moves with them, so the update's
/// derivative in a cell's own average falls toward 1 − 3ν at a cell near max |ū| between two
/// neighbours near −max |ū|: the scheme is monotone for ν ≤ ⅓ and not above.
const COURANT_MAX_BURGERS_DONOR_CELL_LLF: f64 = 1.0 / 3.0;

/// The largest Courant number of Burgers' equation with donor cell, HLLE and forward Euler: ½,
/// the `courant_limit` of its row in `reference::combinations::TABLE`, whose doc comment derives
/// it: the update's derivative in a cell's own average falls to 1 − 2ν, so the scheme is
/// monotone for ν ≤ ½.
const COURANT_MAX_BURGERS_DONOR_CELL_HLLE: f64 = 0.5;

/// The largest Courant number of Burgers' equation with donor cell, the exact Riemann solver and
/// forward Euler, Godunov's method: 1, the `courant_limit` of its row in
/// `reference::combinations::TABLE`, whose doc comment derives it: the update's derivative in a
/// cell's own average is at least 1 − ν, so the scheme is monotone for ν ≤ 1.
const COURANT_MAX_BURGERS_DONOR_CELL_EXACT: f64 = 1.0;

/// The largest Courant number of Burgers' equation with PLM, any of the three limiters, LLF and
/// SSP-RK2 or SSP-RK3: ⅓, the `courant_limit` of its rows in `reference::combinations::TABLE`,
/// whose doc comment derives it: the difference quotients of LLF's flux that Harten's form of a
/// forward-Euler stage takes are at most 3/2 max |ū|, so Harten's lemma makes the stage TVD for
/// ν ≤ ⅓, which the SSP integrators keep. The row proves ⅓; it does not show it to be sharp.
const COURANT_MAX_BURGERS_PLM_LLF: f64 = 1.0 / 3.0;

/// The largest Courant number of Burgers' equation with PLM, any of the three limiters, HLLE or
/// the exact Riemann solver, and SSP-RK2 or SSP-RK3: ½, the `courant_limit` of their rows in
/// `reference::combinations::TABLE`, whose doc comment derives it: the difference quotients of
/// either flux that Harten's form of a forward-Euler stage takes are at most max |ū|, so the
/// stage is TVD for ν ≤ ½, and it keeps the range of its averages there, which the SSP
/// integrators keep.
const COURANT_MAX_BURGERS_PLM_HLLE_EXACT: f64 = 0.5;

/// Burgers' equation with donor cell, LLF and forward Euler, in Cartesian coordinates with periodic
/// boundaries.
#[derive(Clone, Copy, Debug)]
pub struct BurgersDonorCellLlf;

impl Combination for BurgersDonorCellLlf {
    type Coordinates = Cartesian;
    type Reconstruction = DonorCell;
    type Riemann = LocalLaxFriedrichs;
    type Source = NoSource;
    type System = Burgers;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_BURGERS_DONOR_CELL_LLF;
    const INTEGRATOR: Table = FORWARD_EULER;
}

/// Burgers' equation with donor cell, HLLE and forward Euler, in Cartesian coordinates with
/// periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct BurgersDonorCellHlle;

impl Combination for BurgersDonorCellHlle {
    type Coordinates = Cartesian;
    type Reconstruction = DonorCell;
    type Riemann = Hlle;
    type Source = NoSource;
    type System = Burgers;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_BURGERS_DONOR_CELL_HLLE;
    const INTEGRATOR: Table = FORWARD_EULER;
}

/// Burgers' equation with donor cell, the exact Riemann solver and forward Euler, in Cartesian
/// coordinates with periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct BurgersDonorCellExact;

impl Combination for BurgersDonorCellExact {
    type Coordinates = Cartesian;
    type Reconstruction = DonorCell;
    type Riemann = ExactBurgers;
    type Source = NoSource;
    type System = Burgers;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_BURGERS_DONOR_CELL_EXACT;
    const INTEGRATOR: Table = FORWARD_EULER;
}

/// Burgers' equation with PLM and the minmod limiter, LLF and SSP-RK2, in Cartesian coordinates
/// with periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct BurgersPlmMinmodLlfSspRk2;

impl Combination for BurgersPlmMinmodLlfSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<Minmod>;
    type Riemann = LocalLaxFriedrichs;
    type Source = NoSource;
    type System = Burgers;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_BURGERS_PLM_LLF;
    const INTEGRATOR: Table = SSP_RK2;
}

/// Burgers' equation with PLM and the minmod limiter, LLF and SSP-RK3, in Cartesian coordinates
/// with periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct BurgersPlmMinmodLlfSspRk3;

impl Combination for BurgersPlmMinmodLlfSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<Minmod>;
    type Riemann = LocalLaxFriedrichs;
    type Source = NoSource;
    type System = Burgers;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_BURGERS_PLM_LLF;
    const INTEGRATOR: Table = SSP_RK3;
}

/// Burgers' equation with PLM and the minmod limiter, HLLE and SSP-RK2, in Cartesian coordinates
/// with periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct BurgersPlmMinmodHlleSspRk2;

impl Combination for BurgersPlmMinmodHlleSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<Minmod>;
    type Riemann = Hlle;
    type Source = NoSource;
    type System = Burgers;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_BURGERS_PLM_HLLE_EXACT;
    const INTEGRATOR: Table = SSP_RK2;
}

/// Burgers' equation with PLM and the minmod limiter, HLLE and SSP-RK3, in Cartesian coordinates
/// with periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct BurgersPlmMinmodHlleSspRk3;

impl Combination for BurgersPlmMinmodHlleSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<Minmod>;
    type Riemann = Hlle;
    type Source = NoSource;
    type System = Burgers;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_BURGERS_PLM_HLLE_EXACT;
    const INTEGRATOR: Table = SSP_RK3;
}

/// Burgers' equation with PLM and the minmod limiter, the exact Riemann solver and SSP-RK2, in
/// Cartesian coordinates with periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct BurgersPlmMinmodExactSspRk2;

impl Combination for BurgersPlmMinmodExactSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<Minmod>;
    type Riemann = ExactBurgers;
    type Source = NoSource;
    type System = Burgers;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_BURGERS_PLM_HLLE_EXACT;
    const INTEGRATOR: Table = SSP_RK2;
}

/// Burgers' equation with PLM and the minmod limiter, the exact Riemann solver and SSP-RK3, in
/// Cartesian coordinates with periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct BurgersPlmMinmodExactSspRk3;

impl Combination for BurgersPlmMinmodExactSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<Minmod>;
    type Riemann = ExactBurgers;
    type Source = NoSource;
    type System = Burgers;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_BURGERS_PLM_HLLE_EXACT;
    const INTEGRATOR: Table = SSP_RK3;
}

/// Burgers' equation with PLM and the van Leer limiter, LLF and SSP-RK2, in Cartesian coordinates
/// with periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct BurgersPlmVanLeerLlfSspRk2;

impl Combination for BurgersPlmVanLeerLlfSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<VanLeer>;
    type Riemann = LocalLaxFriedrichs;
    type Source = NoSource;
    type System = Burgers;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_BURGERS_PLM_LLF;
    const INTEGRATOR: Table = SSP_RK2;
}

/// Burgers' equation with PLM and the van Leer limiter, LLF and SSP-RK3, in Cartesian coordinates
/// with periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct BurgersPlmVanLeerLlfSspRk3;

impl Combination for BurgersPlmVanLeerLlfSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<VanLeer>;
    type Riemann = LocalLaxFriedrichs;
    type Source = NoSource;
    type System = Burgers;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_BURGERS_PLM_LLF;
    const INTEGRATOR: Table = SSP_RK3;
}

/// Burgers' equation with PLM and the van Leer limiter, HLLE and SSP-RK2, in Cartesian coordinates
/// with periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct BurgersPlmVanLeerHlleSspRk2;

impl Combination for BurgersPlmVanLeerHlleSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<VanLeer>;
    type Riemann = Hlle;
    type Source = NoSource;
    type System = Burgers;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_BURGERS_PLM_HLLE_EXACT;
    const INTEGRATOR: Table = SSP_RK2;
}

/// Burgers' equation with PLM and the van Leer limiter, HLLE and SSP-RK3, in Cartesian coordinates
/// with periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct BurgersPlmVanLeerHlleSspRk3;

impl Combination for BurgersPlmVanLeerHlleSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<VanLeer>;
    type Riemann = Hlle;
    type Source = NoSource;
    type System = Burgers;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_BURGERS_PLM_HLLE_EXACT;
    const INTEGRATOR: Table = SSP_RK3;
}

/// Burgers' equation with PLM and the van Leer limiter, the exact Riemann solver and SSP-RK2, in
/// Cartesian coordinates with periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct BurgersPlmVanLeerExactSspRk2;

impl Combination for BurgersPlmVanLeerExactSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<VanLeer>;
    type Riemann = ExactBurgers;
    type Source = NoSource;
    type System = Burgers;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_BURGERS_PLM_HLLE_EXACT;
    const INTEGRATOR: Table = SSP_RK2;
}

/// Burgers' equation with PLM and the van Leer limiter, the exact Riemann solver and SSP-RK3, in
/// Cartesian coordinates with periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct BurgersPlmVanLeerExactSspRk3;

impl Combination for BurgersPlmVanLeerExactSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<VanLeer>;
    type Riemann = ExactBurgers;
    type Source = NoSource;
    type System = Burgers;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_BURGERS_PLM_HLLE_EXACT;
    const INTEGRATOR: Table = SSP_RK3;
}

/// Burgers' equation with PLM and the MC limiter, LLF and SSP-RK2, in Cartesian coordinates with
/// periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct BurgersPlmMcLlfSspRk2;

impl Combination for BurgersPlmMcLlfSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<MonotonizedCentral>;
    type Riemann = LocalLaxFriedrichs;
    type Source = NoSource;
    type System = Burgers;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_BURGERS_PLM_LLF;
    const INTEGRATOR: Table = SSP_RK2;
}

/// Burgers' equation with PLM and the MC limiter, LLF and SSP-RK3, in Cartesian coordinates with
/// periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct BurgersPlmMcLlfSspRk3;

impl Combination for BurgersPlmMcLlfSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<MonotonizedCentral>;
    type Riemann = LocalLaxFriedrichs;
    type Source = NoSource;
    type System = Burgers;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_BURGERS_PLM_LLF;
    const INTEGRATOR: Table = SSP_RK3;
}

/// Burgers' equation with PLM and the MC limiter, HLLE and SSP-RK2, in Cartesian coordinates with
/// periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct BurgersPlmMcHlleSspRk2;

impl Combination for BurgersPlmMcHlleSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<MonotonizedCentral>;
    type Riemann = Hlle;
    type Source = NoSource;
    type System = Burgers;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_BURGERS_PLM_HLLE_EXACT;
    const INTEGRATOR: Table = SSP_RK2;
}

/// Burgers' equation with PLM and the MC limiter, HLLE and SSP-RK3, in Cartesian coordinates with
/// periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct BurgersPlmMcHlleSspRk3;

impl Combination for BurgersPlmMcHlleSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<MonotonizedCentral>;
    type Riemann = Hlle;
    type Source = NoSource;
    type System = Burgers;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_BURGERS_PLM_HLLE_EXACT;
    const INTEGRATOR: Table = SSP_RK3;
}

/// Burgers' equation with PLM and the MC limiter, the exact Riemann solver and SSP-RK2, in
/// Cartesian coordinates with periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct BurgersPlmMcExactSspRk2;

impl Combination for BurgersPlmMcExactSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<MonotonizedCentral>;
    type Riemann = ExactBurgers;
    type Source = NoSource;
    type System = Burgers;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_BURGERS_PLM_HLLE_EXACT;
    const INTEGRATOR: Table = SSP_RK2;
}

/// Burgers' equation with PLM and the MC limiter, the exact Riemann solver and SSP-RK3, in
/// Cartesian coordinates with periodic boundaries.
#[derive(Clone, Copy, Debug)]
pub struct BurgersPlmMcExactSspRk3;

impl Combination for BurgersPlmMcExactSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<MonotonizedCentral>;
    type Riemann = ExactBurgers;
    type Source = NoSource;
    type System = Burgers;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC;
    const COURANT_MAX: f64 = COURANT_MAX_BURGERS_PLM_HLLE_EXACT;
    const INTEGRATOR: Table = SSP_RK3;
}

/// The boundary conditions of every combination of the Euler and of the shallow water equations:
/// their rows in `reference::combinations::TABLE` list both.
const BOUNDARIES_PERIODIC_OUTFLOW: &[Boundary] = &[Boundary::Periodic, Boundary::Outflow];

/// The largest Courant number of the Euler equations with donor cell, LLF, HLLE or HLLC, and
/// forward Euler: 1, the `courant_limit` of their rows in `reference::combinations::TABLE`, whose
/// doc comment derives it on the linearised system: no weight of a characteristic field's update
/// is negative for ν ≤ 1, and the scheme is unstable above. Nothing is proven of the nonlinear
/// scheme at a strong shock.
const COURANT_MAX_EULER_DONOR_CELL: f64 = 1.0;

/// The largest Courant number of the Euler equations with PLM, any of the three limiters, LLF, HLLE
/// or HLLC, and SSP-RK2 or SSP-RK3: ½, the `courant_limit` of their rows in
/// `reference::combinations::TABLE`, whose doc comment derives it on the linearised system: a
/// field's new average in a forward-Euler stage is a convex combination of its values in four face
/// states for ν ≤ ½, which the SSP integrators keep. The row proves ½; it does not show it to be
/// sharp.
const COURANT_MAX_EULER_PLM: f64 = 0.5;

/// The Euler equations with donor cell, LLF and forward Euler, in Cartesian coordinates with
/// periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct EulerDonorCellLlf;

impl Combination for EulerDonorCellLlf {
    type Coordinates = Cartesian;
    type Reconstruction = DonorCell;
    type Riemann = LocalLaxFriedrichs;
    type Source = NoSource;
    type System = Euler;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_EULER_DONOR_CELL;
    const INTEGRATOR: Table = FORWARD_EULER;
}

/// The Euler equations with donor cell, HLLE and forward Euler, in Cartesian coordinates with
/// periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct EulerDonorCellHlle;

impl Combination for EulerDonorCellHlle {
    type Coordinates = Cartesian;
    type Reconstruction = DonorCell;
    type Riemann = Hlle;
    type Source = NoSource;
    type System = Euler;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_EULER_DONOR_CELL;
    const INTEGRATOR: Table = FORWARD_EULER;
}

/// The Euler equations with donor cell, HLLC and forward Euler, in Cartesian coordinates with
/// periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct EulerDonorCellHllc;

impl Combination for EulerDonorCellHllc {
    type Coordinates = Cartesian;
    type Reconstruction = DonorCell;
    type Riemann = Hllc;
    type Source = NoSource;
    type System = Euler;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_EULER_DONOR_CELL;
    const INTEGRATOR: Table = FORWARD_EULER;
}

/// The Euler equations with PLM and the minmod limiter, LLF and SSP-RK2, in Cartesian coordinates
/// with periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct EulerPlmMinmodLlfSspRk2;

impl Combination for EulerPlmMinmodLlfSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<Minmod>;
    type Riemann = LocalLaxFriedrichs;
    type Source = NoSource;
    type System = Euler;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_EULER_PLM;
    const INTEGRATOR: Table = SSP_RK2;
}

/// The Euler equations with PLM and the minmod limiter, LLF and SSP-RK3, in Cartesian coordinates
/// with periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct EulerPlmMinmodLlfSspRk3;

impl Combination for EulerPlmMinmodLlfSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<Minmod>;
    type Riemann = LocalLaxFriedrichs;
    type Source = NoSource;
    type System = Euler;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_EULER_PLM;
    const INTEGRATOR: Table = SSP_RK3;
}

/// The Euler equations with PLM and the minmod limiter, HLLE and SSP-RK2, in Cartesian coordinates
/// with periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct EulerPlmMinmodHlleSspRk2;

impl Combination for EulerPlmMinmodHlleSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<Minmod>;
    type Riemann = Hlle;
    type Source = NoSource;
    type System = Euler;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_EULER_PLM;
    const INTEGRATOR: Table = SSP_RK2;
}

/// The Euler equations with PLM and the minmod limiter, HLLE and SSP-RK3, in Cartesian coordinates
/// with periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct EulerPlmMinmodHlleSspRk3;

impl Combination for EulerPlmMinmodHlleSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<Minmod>;
    type Riemann = Hlle;
    type Source = NoSource;
    type System = Euler;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_EULER_PLM;
    const INTEGRATOR: Table = SSP_RK3;
}

/// The Euler equations with PLM and the minmod limiter, HLLC and SSP-RK2, in Cartesian coordinates
/// with periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct EulerPlmMinmodHllcSspRk2;

impl Combination for EulerPlmMinmodHllcSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<Minmod>;
    type Riemann = Hllc;
    type Source = NoSource;
    type System = Euler;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_EULER_PLM;
    const INTEGRATOR: Table = SSP_RK2;
}

/// The Euler equations with PLM and the minmod limiter, HLLC and SSP-RK3, in Cartesian coordinates
/// with periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct EulerPlmMinmodHllcSspRk3;

impl Combination for EulerPlmMinmodHllcSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<Minmod>;
    type Riemann = Hllc;
    type Source = NoSource;
    type System = Euler;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_EULER_PLM;
    const INTEGRATOR: Table = SSP_RK3;
}

/// The Euler equations with PLM and the van Leer limiter, LLF and SSP-RK2, in Cartesian coordinates
/// with periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct EulerPlmVanLeerLlfSspRk2;

impl Combination for EulerPlmVanLeerLlfSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<VanLeer>;
    type Riemann = LocalLaxFriedrichs;
    type Source = NoSource;
    type System = Euler;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_EULER_PLM;
    const INTEGRATOR: Table = SSP_RK2;
}

/// The Euler equations with PLM and the van Leer limiter, LLF and SSP-RK3, in Cartesian coordinates
/// with periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct EulerPlmVanLeerLlfSspRk3;

impl Combination for EulerPlmVanLeerLlfSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<VanLeer>;
    type Riemann = LocalLaxFriedrichs;
    type Source = NoSource;
    type System = Euler;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_EULER_PLM;
    const INTEGRATOR: Table = SSP_RK3;
}

/// The Euler equations with PLM and the van Leer limiter, HLLE and SSP-RK2, in Cartesian
/// coordinates with periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct EulerPlmVanLeerHlleSspRk2;

impl Combination for EulerPlmVanLeerHlleSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<VanLeer>;
    type Riemann = Hlle;
    type Source = NoSource;
    type System = Euler;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_EULER_PLM;
    const INTEGRATOR: Table = SSP_RK2;
}

/// The Euler equations with PLM and the van Leer limiter, HLLE and SSP-RK3, in Cartesian
/// coordinates with periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct EulerPlmVanLeerHlleSspRk3;

impl Combination for EulerPlmVanLeerHlleSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<VanLeer>;
    type Riemann = Hlle;
    type Source = NoSource;
    type System = Euler;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_EULER_PLM;
    const INTEGRATOR: Table = SSP_RK3;
}

/// The Euler equations with PLM and the van Leer limiter, HLLC and SSP-RK2, in Cartesian
/// coordinates with periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct EulerPlmVanLeerHllcSspRk2;

impl Combination for EulerPlmVanLeerHllcSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<VanLeer>;
    type Riemann = Hllc;
    type Source = NoSource;
    type System = Euler;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_EULER_PLM;
    const INTEGRATOR: Table = SSP_RK2;
}

/// The Euler equations with PLM and the van Leer limiter, HLLC and SSP-RK3, in Cartesian
/// coordinates with periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct EulerPlmVanLeerHllcSspRk3;

impl Combination for EulerPlmVanLeerHllcSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<VanLeer>;
    type Riemann = Hllc;
    type Source = NoSource;
    type System = Euler;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_EULER_PLM;
    const INTEGRATOR: Table = SSP_RK3;
}

/// The Euler equations with PLM and the MC limiter, LLF and SSP-RK2, in Cartesian coordinates with
/// periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct EulerPlmMcLlfSspRk2;

impl Combination for EulerPlmMcLlfSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<MonotonizedCentral>;
    type Riemann = LocalLaxFriedrichs;
    type Source = NoSource;
    type System = Euler;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_EULER_PLM;
    const INTEGRATOR: Table = SSP_RK2;
}

/// The Euler equations with PLM and the MC limiter, LLF and SSP-RK3, in Cartesian coordinates with
/// periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct EulerPlmMcLlfSspRk3;

impl Combination for EulerPlmMcLlfSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<MonotonizedCentral>;
    type Riemann = LocalLaxFriedrichs;
    type Source = NoSource;
    type System = Euler;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_EULER_PLM;
    const INTEGRATOR: Table = SSP_RK3;
}

/// The Euler equations with PLM and the MC limiter, HLLE and SSP-RK2, in Cartesian coordinates with
/// periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct EulerPlmMcHlleSspRk2;

impl Combination for EulerPlmMcHlleSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<MonotonizedCentral>;
    type Riemann = Hlle;
    type Source = NoSource;
    type System = Euler;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_EULER_PLM;
    const INTEGRATOR: Table = SSP_RK2;
}

/// The Euler equations with PLM and the MC limiter, HLLE and SSP-RK3, in Cartesian coordinates with
/// periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct EulerPlmMcHlleSspRk3;

impl Combination for EulerPlmMcHlleSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<MonotonizedCentral>;
    type Riemann = Hlle;
    type Source = NoSource;
    type System = Euler;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_EULER_PLM;
    const INTEGRATOR: Table = SSP_RK3;
}

/// The Euler equations with PLM and the MC limiter, HLLC and SSP-RK2, in Cartesian coordinates with
/// periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct EulerPlmMcHllcSspRk2;

impl Combination for EulerPlmMcHllcSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<MonotonizedCentral>;
    type Riemann = Hllc;
    type Source = NoSource;
    type System = Euler;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_EULER_PLM;
    const INTEGRATOR: Table = SSP_RK2;
}

/// The Euler equations with PLM and the MC limiter, HLLC and SSP-RK3, in Cartesian coordinates with
/// periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct EulerPlmMcHllcSspRk3;

impl Combination for EulerPlmMcHllcSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<MonotonizedCentral>;
    type Riemann = Hllc;
    type Source = NoSource;
    type System = Euler;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_EULER_PLM;
    const INTEGRATOR: Table = SSP_RK3;
}

/// The largest Courant number of the shallow water equations with donor cell, hydrostatic LLF or
/// HLLE, and forward Euler: 1, the `courant_limit` of their rows in
/// `reference::combinations::TABLE`, whose doc comment derives it on the linearised system,
/// over a bed that differs little from a flat one. Nothing is proven of the nonlinear scheme at a
/// strong shock or a steep bed, where a step near the limit can leave a depth that is not positive,
/// which stops the run.
const COURANT_MAX_SHALLOW_WATER_DONOR_CELL: f64 = 1.0;

/// The largest Courant number of the shallow water equations with PLM, any of the three limiters,
/// hydrostatic LLF or HLLE, and SSP-RK2 or SSP-RK3: ½, the `courant_limit` of their rows in
/// `reference::combinations::TABLE`, whose doc comment derives it on the linearised system, as it
/// does for the Euler equations. The row proves ½; it does not show it to be sharp.
const COURANT_MAX_SHALLOW_WATER_PLM: f64 = 0.5;

/// The shallow water equations over a bed with donor cell, hydrostatic LLF and forward Euler, in
/// Cartesian coordinates with periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct ShallowWaterDonorCellLlf;

impl Combination for ShallowWaterDonorCellLlf {
    type Coordinates = Cartesian;
    type Reconstruction = DonorCell;
    type Riemann = Hydrostatic<LocalLaxFriedrichs>;
    type Source = BedSource;
    type System = ShallowWater;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_SHALLOW_WATER_DONOR_CELL;
    const INTEGRATOR: Table = FORWARD_EULER;
}

/// The shallow water equations over a bed with donor cell, hydrostatic HLLE and forward Euler, in
/// Cartesian coordinates with periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct ShallowWaterDonorCellHlle;

impl Combination for ShallowWaterDonorCellHlle {
    type Coordinates = Cartesian;
    type Reconstruction = DonorCell;
    type Riemann = Hydrostatic<Hlle>;
    type Source = BedSource;
    type System = ShallowWater;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_SHALLOW_WATER_DONOR_CELL;
    const INTEGRATOR: Table = FORWARD_EULER;
}

/// The shallow water equations over a bed with PLM and the minmod limiter, hydrostatic LLF and
/// SSP-RK2, in Cartesian coordinates with periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct ShallowWaterPlmMinmodLlfSspRk2;

impl Combination for ShallowWaterPlmMinmodLlfSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<Minmod>;
    type Riemann = Hydrostatic<LocalLaxFriedrichs>;
    type Source = BedSource;
    type System = ShallowWater;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_SHALLOW_WATER_PLM;
    const INTEGRATOR: Table = SSP_RK2;
}

/// The shallow water equations over a bed with PLM and the minmod limiter, hydrostatic LLF and
/// SSP-RK3, in Cartesian coordinates with periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct ShallowWaterPlmMinmodLlfSspRk3;

impl Combination for ShallowWaterPlmMinmodLlfSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<Minmod>;
    type Riemann = Hydrostatic<LocalLaxFriedrichs>;
    type Source = BedSource;
    type System = ShallowWater;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_SHALLOW_WATER_PLM;
    const INTEGRATOR: Table = SSP_RK3;
}

/// The shallow water equations over a bed with PLM and the minmod limiter, hydrostatic HLLE and
/// SSP-RK2, in Cartesian coordinates with periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct ShallowWaterPlmMinmodHlleSspRk2;

impl Combination for ShallowWaterPlmMinmodHlleSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<Minmod>;
    type Riemann = Hydrostatic<Hlle>;
    type Source = BedSource;
    type System = ShallowWater;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_SHALLOW_WATER_PLM;
    const INTEGRATOR: Table = SSP_RK2;
}

/// The shallow water equations over a bed with PLM and the minmod limiter, hydrostatic HLLE and
/// SSP-RK3, in Cartesian coordinates with periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct ShallowWaterPlmMinmodHlleSspRk3;

impl Combination for ShallowWaterPlmMinmodHlleSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<Minmod>;
    type Riemann = Hydrostatic<Hlle>;
    type Source = BedSource;
    type System = ShallowWater;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_SHALLOW_WATER_PLM;
    const INTEGRATOR: Table = SSP_RK3;
}

/// The shallow water equations over a bed with PLM and the van Leer limiter, hydrostatic LLF and
/// SSP-RK2, in Cartesian coordinates with periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct ShallowWaterPlmVanLeerLlfSspRk2;

impl Combination for ShallowWaterPlmVanLeerLlfSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<VanLeer>;
    type Riemann = Hydrostatic<LocalLaxFriedrichs>;
    type Source = BedSource;
    type System = ShallowWater;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_SHALLOW_WATER_PLM;
    const INTEGRATOR: Table = SSP_RK2;
}

/// The shallow water equations over a bed with PLM and the van Leer limiter, hydrostatic LLF and
/// SSP-RK3, in Cartesian coordinates with periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct ShallowWaterPlmVanLeerLlfSspRk3;

impl Combination for ShallowWaterPlmVanLeerLlfSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<VanLeer>;
    type Riemann = Hydrostatic<LocalLaxFriedrichs>;
    type Source = BedSource;
    type System = ShallowWater;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_SHALLOW_WATER_PLM;
    const INTEGRATOR: Table = SSP_RK3;
}

/// The shallow water equations over a bed with PLM and the van Leer limiter, hydrostatic HLLE and
/// SSP-RK2, in Cartesian coordinates with periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct ShallowWaterPlmVanLeerHlleSspRk2;

impl Combination for ShallowWaterPlmVanLeerHlleSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<VanLeer>;
    type Riemann = Hydrostatic<Hlle>;
    type Source = BedSource;
    type System = ShallowWater;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_SHALLOW_WATER_PLM;
    const INTEGRATOR: Table = SSP_RK2;
}

/// The shallow water equations over a bed with PLM and the van Leer limiter, hydrostatic HLLE and
/// SSP-RK3, in Cartesian coordinates with periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct ShallowWaterPlmVanLeerHlleSspRk3;

impl Combination for ShallowWaterPlmVanLeerHlleSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<VanLeer>;
    type Riemann = Hydrostatic<Hlle>;
    type Source = BedSource;
    type System = ShallowWater;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_SHALLOW_WATER_PLM;
    const INTEGRATOR: Table = SSP_RK3;
}

/// The shallow water equations over a bed with PLM and the MC limiter, hydrostatic LLF and SSP-RK2,
/// in Cartesian coordinates with periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct ShallowWaterPlmMcLlfSspRk2;

impl Combination for ShallowWaterPlmMcLlfSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<MonotonizedCentral>;
    type Riemann = Hydrostatic<LocalLaxFriedrichs>;
    type Source = BedSource;
    type System = ShallowWater;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_SHALLOW_WATER_PLM;
    const INTEGRATOR: Table = SSP_RK2;
}

/// The shallow water equations over a bed with PLM and the MC limiter, hydrostatic LLF and SSP-RK3,
/// in Cartesian coordinates with periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct ShallowWaterPlmMcLlfSspRk3;

impl Combination for ShallowWaterPlmMcLlfSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<MonotonizedCentral>;
    type Riemann = Hydrostatic<LocalLaxFriedrichs>;
    type Source = BedSource;
    type System = ShallowWater;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_SHALLOW_WATER_PLM;
    const INTEGRATOR: Table = SSP_RK3;
}

/// The shallow water equations over a bed with PLM and the MC limiter, hydrostatic HLLE and
/// SSP-RK2, in Cartesian coordinates with periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct ShallowWaterPlmMcHlleSspRk2;

impl Combination for ShallowWaterPlmMcHlleSspRk2 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<MonotonizedCentral>;
    type Riemann = Hydrostatic<Hlle>;
    type Source = BedSource;
    type System = ShallowWater;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_SHALLOW_WATER_PLM;
    const INTEGRATOR: Table = SSP_RK2;
}

/// The shallow water equations over a bed with PLM and the MC limiter, hydrostatic HLLE and
/// SSP-RK3, in Cartesian coordinates with periodic or outflow boundaries.
#[derive(Clone, Copy, Debug)]
pub struct ShallowWaterPlmMcHlleSspRk3;

impl Combination for ShallowWaterPlmMcHlleSspRk3 {
    type Coordinates = Cartesian;
    type Reconstruction = Plm<MonotonizedCentral>;
    type Riemann = Hydrostatic<Hlle>;
    type Source = BedSource;
    type System = ShallowWater;

    const BOUNDARIES: &'static [Boundary] = BOUNDARIES_PERIODIC_OUTFLOW;
    const COURANT_MAX: f64 = COURANT_MAX_SHALLOW_WATER_PLM;
    const INTEGRATOR: Table = SSP_RK3;
}

#[cfg(test)]
mod tests {
    use core::any::type_name;

    use base::index::CellIndex;
    use base::rows::{RowPosition, VariableIndex};
    use kernels::advection::{Advection, Scalar};
    use kernels::burgers::Burgers;
    use kernels::coordinates::{Cartesian, CellPosition, Coordinates as _};
    use kernels::euler::{Euler, EulerConserved, EulerPrimitive};
    use kernels::shallow_water::{ShallowWater, ShallowWaterConserved, ShallowWaterPrimitive};
    use kernels::system::Direction;
    use mesh::block::{AxisGeometry, Geometry};
    use reference::combinations::TABLE;

    use super::{
        AdvectionDonorCellHlle, AdvectionDonorCellLlf, AdvectionPlmMcHlleSspRk2,
        AdvectionPlmMcHlleSspRk3, AdvectionPlmMcLlfSspRk2, AdvectionPlmMcLlfSspRk3,
        AdvectionPlmMinmodHlleSspRk2, AdvectionPlmMinmodHlleSspRk3, AdvectionPlmMinmodLlfSspRk2,
        AdvectionPlmMinmodLlfSspRk3, AdvectionPlmVanLeerHlleSspRk2, AdvectionPlmVanLeerHlleSspRk3,
        AdvectionPlmVanLeerLlfSspRk2, AdvectionPlmVanLeerLlfSspRk3, BlockCoordinates as _,
        Boundary, BurgersDonorCellExact, BurgersDonorCellHlle, BurgersDonorCellLlf,
        BurgersPlmMcExactSspRk2, BurgersPlmMcExactSspRk3, BurgersPlmMcHlleSspRk2,
        BurgersPlmMcHlleSspRk3, BurgersPlmMcLlfSspRk2, BurgersPlmMcLlfSspRk3,
        BurgersPlmMinmodExactSspRk2, BurgersPlmMinmodExactSspRk3, BurgersPlmMinmodHlleSspRk2,
        BurgersPlmMinmodHlleSspRk3, BurgersPlmMinmodLlfSspRk2, BurgersPlmMinmodLlfSspRk3,
        BurgersPlmVanLeerExactSspRk2, BurgersPlmVanLeerExactSspRk3, BurgersPlmVanLeerHlleSspRk2,
        BurgersPlmVanLeerHlleSspRk3, BurgersPlmVanLeerLlfSspRk2, BurgersPlmVanLeerLlfSspRk3,
        COMBINATIONS, EulerDonorCellHllc, EulerDonorCellHlle, EulerDonorCellLlf,
        EulerPlmMcHllcSspRk2, EulerPlmMcHllcSspRk3, EulerPlmMcHlleSspRk2, EulerPlmMcHlleSspRk3,
        EulerPlmMcLlfSspRk2, EulerPlmMcLlfSspRk3, EulerPlmMinmodHllcSspRk2,
        EulerPlmMinmodHllcSspRk3, EulerPlmMinmodHlleSspRk2, EulerPlmMinmodHlleSspRk3,
        EulerPlmMinmodLlfSspRk2, EulerPlmMinmodLlfSspRk3, EulerPlmVanLeerHllcSspRk2,
        EulerPlmVanLeerHllcSspRk3, EulerPlmVanLeerHlleSspRk2, EulerPlmVanLeerHlleSspRk3,
        EulerPlmVanLeerLlfSspRk2, EulerPlmVanLeerLlfSspRk3, Scheme, Selectable,
        ShallowWaterDonorCellHlle, ShallowWaterDonorCellLlf, ShallowWaterPlmMcHlleSspRk2,
        ShallowWaterPlmMcHlleSspRk3, ShallowWaterPlmMcLlfSspRk2, ShallowWaterPlmMcLlfSspRk3,
        ShallowWaterPlmMinmodHlleSspRk2, ShallowWaterPlmMinmodHlleSspRk3,
        ShallowWaterPlmMinmodLlfSspRk2, ShallowWaterPlmMinmodLlfSspRk3,
        ShallowWaterPlmVanLeerHlleSspRk2, ShallowWaterPlmVanLeerHlleSspRk3,
        ShallowWaterPlmVanLeerLlfSspRk2, ShallowWaterPlmVanLeerLlfSspRk3, Variables as _,
    };

    /// The name of an equation system as `reference::combinations::TABLE` spells it.
    trait SystemName {
        /// The system's name in the table's `system` field.
        const NAME: &'static str;
    }

    impl SystemName for Advection {
        const NAME: &'static str = "advection";
    }

    impl SystemName for Burgers {
        const NAME: &'static str = "Burgers";
    }

    impl SystemName for Euler {
        const NAME: &'static str = "Euler";
    }

    impl SystemName for ShallowWater {
        const NAME: &'static str = "Shallow";
    }

    /// An entry of COMBINATIONS: its type's name, its system's name in the table, its scheme,
    /// its Courant limit and its boundaries.
    type Entry = (&'static str, &'static str, Scheme<'static>, f64, &'static [Boundary]);

    /// The entry of the combination `C`, whose scheme it checks against `names`: the
    /// reconstruction, the Riemann solver and the integrator, as `C`'s type names them.
    fn entry<C: Selectable>(names: [&str; 3]) -> Entry
    where
        C::System: SystemName,
    {
        let name = type_name::<C>();
        assert!(name.starts_with("solver::problem::"), "a combination of this module: {name}");
        let [reconstruction, riemann_solver, integrator] = names;
        let expected = Scheme { reconstruction, riemann_solver, integrator };
        assert_eq!(C::SCHEME, expected, "{name}: its components are named as its type says");
        let system = <C::System as SystemName>::NAME;
        assert!(!system.is_empty(), "{name}: its system has a name");
        (name, system, C::SCHEME, C::COURANT_MAX, C::BOUNDARIES)
    }

    /// The entries of the combinations of the Euler equations, as [`entries`] lists them.
    fn entries_euler() -> [Entry; 21] {
        let entries = [
            entry::<EulerDonorCellLlf>(["donor cell", "LLF", "forward Euler"]),
            entry::<EulerDonorCellHlle>(["donor cell", "HLLE", "forward Euler"]),
            entry::<EulerDonorCellHllc>(["donor cell", "HLLC", "forward Euler"]),
            entry::<EulerPlmMinmodLlfSspRk2>(["PLM minmod", "LLF", "SSP-RK2"]),
            entry::<EulerPlmMinmodLlfSspRk3>(["PLM minmod", "LLF", "SSP-RK3"]),
            entry::<EulerPlmMinmodHlleSspRk2>(["PLM minmod", "HLLE", "SSP-RK2"]),
            entry::<EulerPlmMinmodHlleSspRk3>(["PLM minmod", "HLLE", "SSP-RK3"]),
            entry::<EulerPlmMinmodHllcSspRk2>(["PLM minmod", "HLLC", "SSP-RK2"]),
            entry::<EulerPlmMinmodHllcSspRk3>(["PLM minmod", "HLLC", "SSP-RK3"]),
            entry::<EulerPlmVanLeerLlfSspRk2>(["PLM van Leer", "LLF", "SSP-RK2"]),
            entry::<EulerPlmVanLeerLlfSspRk3>(["PLM van Leer", "LLF", "SSP-RK3"]),
            entry::<EulerPlmVanLeerHlleSspRk2>(["PLM van Leer", "HLLE", "SSP-RK2"]),
            entry::<EulerPlmVanLeerHlleSspRk3>(["PLM van Leer", "HLLE", "SSP-RK3"]),
            entry::<EulerPlmVanLeerHllcSspRk2>(["PLM van Leer", "HLLC", "SSP-RK2"]),
            entry::<EulerPlmVanLeerHllcSspRk3>(["PLM van Leer", "HLLC", "SSP-RK3"]),
            entry::<EulerPlmMcLlfSspRk2>(["PLM MC", "LLF", "SSP-RK2"]),
            entry::<EulerPlmMcLlfSspRk3>(["PLM MC", "LLF", "SSP-RK3"]),
            entry::<EulerPlmMcHlleSspRk2>(["PLM MC", "HLLE", "SSP-RK2"]),
            entry::<EulerPlmMcHlleSspRk3>(["PLM MC", "HLLE", "SSP-RK3"]),
            entry::<EulerPlmMcHllcSspRk2>(["PLM MC", "HLLC", "SSP-RK2"]),
            entry::<EulerPlmMcHllcSspRk3>(["PLM MC", "HLLC", "SSP-RK3"]),
        ];
        let euler = entries.iter().filter(|(_, system, ..)| *system == "Euler").count();
        assert_eq!(euler, entries.len(), "every entry is of the Euler equations");
        entries
    }

    /// The entries of the combinations of the shallow water equations, as [`entries`] lists them.
    fn entries_shallow_water() -> [Entry; 14] {
        let entries = [
            entry::<ShallowWaterDonorCellLlf>(["donor cell", "hydrostatic LLF", "forward Euler"]),
            entry::<ShallowWaterDonorCellHlle>(["donor cell", "hydrostatic HLLE", "forward Euler"]),
            entry::<ShallowWaterPlmMinmodLlfSspRk2>(["PLM minmod", "hydrostatic LLF", "SSP-RK2"]),
            entry::<ShallowWaterPlmMinmodLlfSspRk3>(["PLM minmod", "hydrostatic LLF", "SSP-RK3"]),
            entry::<ShallowWaterPlmMinmodHlleSspRk2>(["PLM minmod", "hydrostatic HLLE", "SSP-RK2"]),
            entry::<ShallowWaterPlmMinmodHlleSspRk3>(["PLM minmod", "hydrostatic HLLE", "SSP-RK3"]),
            entry::<ShallowWaterPlmVanLeerLlfSspRk2>([
                "PLM van Leer",
                "hydrostatic LLF",
                "SSP-RK2",
            ]),
            entry::<ShallowWaterPlmVanLeerLlfSspRk3>([
                "PLM van Leer",
                "hydrostatic LLF",
                "SSP-RK3",
            ]),
            entry::<ShallowWaterPlmVanLeerHlleSspRk2>([
                "PLM van Leer",
                "hydrostatic HLLE",
                "SSP-RK2",
            ]),
            entry::<ShallowWaterPlmVanLeerHlleSspRk3>([
                "PLM van Leer",
                "hydrostatic HLLE",
                "SSP-RK3",
            ]),
            entry::<ShallowWaterPlmMcLlfSspRk2>(["PLM MC", "hydrostatic LLF", "SSP-RK2"]),
            entry::<ShallowWaterPlmMcLlfSspRk3>(["PLM MC", "hydrostatic LLF", "SSP-RK3"]),
            entry::<ShallowWaterPlmMcHlleSspRk2>(["PLM MC", "hydrostatic HLLE", "SSP-RK2"]),
            entry::<ShallowWaterPlmMcHlleSspRk3>(["PLM MC", "hydrostatic HLLE", "SSP-RK3"]),
        ];
        let shallow = entries.iter().filter(|(_, system, ..)| *system == "Shallow").count();
        assert_eq!(shallow, entries.len(), "every entry is of the shallow water equations");
        let both = entries.iter().all(|(.., boundaries)| *boundaries == Boundary::ALL);
        assert!(both, "every entry allows both boundaries");
        entries
    }

    /// The entries of every combination of this module, in the order of COMBINATIONS, each
    /// beside the scheme its type names, so that swapped component names fail.
    fn entries() -> Vec<Entry> {
        let scalar = [
            entry::<AdvectionDonorCellLlf>(["donor cell", "LLF", "forward Euler"]),
            entry::<AdvectionDonorCellHlle>(["donor cell", "HLLE", "forward Euler"]),
            entry::<AdvectionPlmMinmodLlfSspRk2>(["PLM minmod", "LLF", "SSP-RK2"]),
            entry::<AdvectionPlmMinmodLlfSspRk3>(["PLM minmod", "LLF", "SSP-RK3"]),
            entry::<AdvectionPlmMinmodHlleSspRk2>(["PLM minmod", "HLLE", "SSP-RK2"]),
            entry::<AdvectionPlmMinmodHlleSspRk3>(["PLM minmod", "HLLE", "SSP-RK3"]),
            entry::<AdvectionPlmVanLeerLlfSspRk2>(["PLM van Leer", "LLF", "SSP-RK2"]),
            entry::<AdvectionPlmVanLeerLlfSspRk3>(["PLM van Leer", "LLF", "SSP-RK3"]),
            entry::<AdvectionPlmVanLeerHlleSspRk2>(["PLM van Leer", "HLLE", "SSP-RK2"]),
            entry::<AdvectionPlmVanLeerHlleSspRk3>(["PLM van Leer", "HLLE", "SSP-RK3"]),
            entry::<AdvectionPlmMcLlfSspRk2>(["PLM MC", "LLF", "SSP-RK2"]),
            entry::<AdvectionPlmMcLlfSspRk3>(["PLM MC", "LLF", "SSP-RK3"]),
            entry::<AdvectionPlmMcHlleSspRk2>(["PLM MC", "HLLE", "SSP-RK2"]),
            entry::<AdvectionPlmMcHlleSspRk3>(["PLM MC", "HLLE", "SSP-RK3"]),
            entry::<BurgersDonorCellLlf>(["donor cell", "LLF", "forward Euler"]),
            entry::<BurgersDonorCellHlle>(["donor cell", "HLLE", "forward Euler"]),
            entry::<BurgersDonorCellExact>(["donor cell", "exact", "forward Euler"]),
            entry::<BurgersPlmMinmodLlfSspRk2>(["PLM minmod", "LLF", "SSP-RK2"]),
            entry::<BurgersPlmMinmodLlfSspRk3>(["PLM minmod", "LLF", "SSP-RK3"]),
            entry::<BurgersPlmMinmodHlleSspRk2>(["PLM minmod", "HLLE", "SSP-RK2"]),
            entry::<BurgersPlmMinmodHlleSspRk3>(["PLM minmod", "HLLE", "SSP-RK3"]),
            entry::<BurgersPlmMinmodExactSspRk2>(["PLM minmod", "exact", "SSP-RK2"]),
            entry::<BurgersPlmMinmodExactSspRk3>(["PLM minmod", "exact", "SSP-RK3"]),
            entry::<BurgersPlmVanLeerLlfSspRk2>(["PLM van Leer", "LLF", "SSP-RK2"]),
            entry::<BurgersPlmVanLeerLlfSspRk3>(["PLM van Leer", "LLF", "SSP-RK3"]),
            entry::<BurgersPlmVanLeerHlleSspRk2>(["PLM van Leer", "HLLE", "SSP-RK2"]),
            entry::<BurgersPlmVanLeerHlleSspRk3>(["PLM van Leer", "HLLE", "SSP-RK3"]),
            entry::<BurgersPlmVanLeerExactSspRk2>(["PLM van Leer", "exact", "SSP-RK2"]),
            entry::<BurgersPlmVanLeerExactSspRk3>(["PLM van Leer", "exact", "SSP-RK3"]),
            entry::<BurgersPlmMcLlfSspRk2>(["PLM MC", "LLF", "SSP-RK2"]),
            entry::<BurgersPlmMcLlfSspRk3>(["PLM MC", "LLF", "SSP-RK3"]),
            entry::<BurgersPlmMcHlleSspRk2>(["PLM MC", "HLLE", "SSP-RK2"]),
            entry::<BurgersPlmMcHlleSspRk3>(["PLM MC", "HLLE", "SSP-RK3"]),
            entry::<BurgersPlmMcExactSspRk2>(["PLM MC", "exact", "SSP-RK2"]),
            entry::<BurgersPlmMcExactSspRk3>(["PLM MC", "exact", "SSP-RK3"]),
        ];
        let systems = entries_euler().into_iter().chain(entries_shallow_water());
        let entries: Vec<Entry> = scalar.into_iter().chain(systems).collect();
        for (position, (name, ..)) in entries.iter().enumerate() {
            let repeated = entries.iter().take(position).any(|(earlier, ..)| earlier == name);
            assert!(!repeated, "{name} has one entry");
        }
        entries
    }

    // Goal: the scheme of each entry of COMBINATIONS names the components its type names, and
    // spells them as one row of its system in `reference::combinations::TABLE` does, so that a
    // configuration that spells them as the table does chooses it, and no two entries of one
    // system share a scheme. The systems share spellings of their schemes,
    // and a problem fixes its system, so the scheme chooses among one system's entries. Method:
    // list the entries' types in the order of COMBINATIONS, each beside the scheme its type
    // names, so that swapped component names fail, check each name against its entry, and find
    // each scheme among the rows of its entry's system, and among that system's other entries.
    #[test]
    fn each_combination_is_chosen_by_the_components_of_its_row() {
        let entries = entries();
        assert_eq!(entries.len(), COMBINATIONS.len(), "one entry per combination");
        for ((name, system, scheme, ..), listed) in entries.iter().zip(COMBINATIONS) {
            assert_eq!(name.rsplit("::").next(), Some(listed), "the entries follow COMBINATIONS");
            let rows = TABLE.iter().filter(|row| {
                let combination = row.combination;
                let components = [
                    combination.reconstruction,
                    combination.riemann_solver,
                    combination.integrator,
                ];
                let spelt =
                    components == [scheme.reconstruction, scheme.riemann_solver, scheme.integrator];
                spelt && combination.system == *system
            });
            assert_eq!(rows.count(), 1, "{listed}: {scheme} spells the components of one row");
            let same = entries
                .iter()
                .filter(|(_, other_system, other, ..)| other_system == system && other == scheme)
                .count();
            assert_eq!(same, 1, "{listed}: no other combination has {scheme}");
        }
        let expected =
            Scheme { reconstruction: "PLM MC", riemann_solver: "HLLE", integrator: "SSP-RK3" };
        assert_eq!(AdvectionPlmMcHlleSspRk3::SCHEME, expected, "spelt as the table spells it");
        let exact = Scheme {
            reconstruction: "donor cell",
            riemann_solver: "exact",
            integrator: "forward Euler",
        };
        assert_eq!(BurgersDonorCellExact::SCHEME, exact, "the exact solver as the table spells it");
    }

    // Goal: every combination declares as its `COURANT_MAX` the Courant limit of its row in
    // `reference::combinations::TABLE`, bit for bit, so that `Solver::init` refuses a Courant
    // number above the one up to which the row proves its claims (the M1 plan, Courant limits:
    // each Burgers row derives its own). Method: find the one row of each entry's system and
    // scheme, and compare its `courant_limit` with the entry's limit, by their bits.
    #[test]
    fn each_combination_declares_the_courant_limit_of_its_row() {
        for (name, system, scheme, courant_max, _) in entries() {
            let mut rows = TABLE.iter().filter(|row| {
                let combination = row.combination;
                let components = [
                    combination.reconstruction,
                    combination.riemann_solver,
                    combination.integrator,
                ];
                combination.system == system
                    && components
                        == [scheme.reconstruction, scheme.riemann_solver, scheme.integrator]
            });
            let row = rows.next().expect("every combination has a row");
            assert!(rows.next().is_none(), "{name}: one row has its system and scheme");
            let limit = row.courant_limit;
            assert!(courant_max > 0.0, "{name}: steps forward at ν ≤ {courant_max}");
            assert!(courant_max <= 1.0, "{name}: claims no ν above 1, not {courant_max}");
            assert_eq!(
                courant_max.to_bits(),
                limit.to_bits(),
                "{name}: COURANT_MAX is {courant_max}, its row's limit {limit}"
            );
        }
    }

    // Goal: every combination allows the boundaries of its row in
    // `reference::combinations::TABLE`, in the row's order and no other, so that `Solver::init`
    // refuses a boundary that the row's checks do not run. Method: find the row of each entry's
    // system and scheme, and compare the names of the variants: a
    // boundary's variant has the same name in both enums.
    #[test]
    fn each_combination_allows_the_boundaries_of_its_row() {
        for (name, system, scheme, _, boundaries) in entries() {
            let mut rows = TABLE.iter().filter(|row| {
                let combination = row.combination;
                let components = [
                    combination.reconstruction,
                    combination.riemann_solver,
                    combination.integrator,
                ];
                combination.system == system
                    && components
                        == [scheme.reconstruction, scheme.riemann_solver, scheme.integrator]
            });
            let row = rows.next().expect("every combination has a row");
            assert!(rows.next().is_none(), "{name}: one row has its system and scheme");
            let allowed: Vec<String> =
                boundaries.iter().map(|boundary| format!("{boundary:?}")).collect();
            let listed: Vec<String> =
                row.properties.boundaries.iter().map(|boundary| format!("{boundary:?}")).collect();
            assert!(!allowed.is_empty(), "{name}: allows a boundary");
            assert_eq!(allowed, listed, "{name}: BOUNDARIES are its row's");
        }
    }

    // Goal: Burgers' one variable is the scalar, conserved and primitive alike, and loading
    // reads it from variable 0 while storing writes it there, bit for bit.
    #[test]
    fn burgers_maps_its_scalar_onto_variable_zero() {
        let mut read = Vec::new();
        let loaded = Burgers::conserved_load(|variable| {
            read.push(variable);
            -1.5
        });
        assert_eq!(loaded.value.to_bits(), (-1.5_f64).to_bits(), "the conserved value");
        let primitive = Burgers::primitive_load(|variable| {
            read.push(variable);
            2.0
        });
        assert_eq!(primitive.value.to_bits(), 2.0_f64.to_bits(), "the primitive value");
        let zero = VariableIndex::new(0);
        assert_eq!(read, [zero, zero], "one variable is read each time, variable 0");

        let mut stored = Vec::new();
        Burgers::conserved_store(Scalar { value: 0.25 }, |variable, value| {
            stored.push((variable, value.to_bits()));
        });
        Burgers::primitive_store(Scalar { value: -3.0 }, |variable, value| {
            stored.push((variable, value.to_bits()));
        });
        assert_eq!(stored, [(zero, 0.25_f64.to_bits()), (zero, (-3.0_f64).to_bits())]);
    }

    // Goal: advection's one variable is the scalar, conserved and primitive alike, and loading
    // reads it from variable 0 while storing writes it there, bit for bit.
    #[test]
    fn advection_maps_its_scalar_onto_variable_zero() {
        let mut read = Vec::new();
        let loaded = Advection::conserved_load(|variable| {
            read.push(variable);
            -0.3
        });
        assert_eq!(loaded.value.to_bits(), (-0.3_f64).to_bits(), "the conserved value");
        let primitive = Advection::primitive_load(|_| 2.5);
        assert_eq!(primitive.value.to_bits(), 2.5_f64.to_bits(), "the primitive value");
        assert_eq!(read, [VariableIndex::new(0)], "one variable is read, variable 0");

        let mut stored = Vec::new();
        Advection::conserved_store(Scalar { value: 0.1 }, |variable, value| {
            stored.push((variable, value.to_bits()));
        });
        Advection::primitive_store(Scalar { value: 7.0 }, |variable, value| {
            stored.push((variable, value.to_bits()));
        });
        let zero = VariableIndex::new(0);
        assert_eq!(stored, [(zero, 0.1_f64.to_bits()), (zero, 7.0_f64.to_bits())]);
    }

    // Goal: Euler's five variables are, in order, the density, the three components of the momentum
    // or the velocity along x, y and z, and the energy or the pressure. Loading reads each from its
    // own variable and storing writes it there, bit for bit. Method: load states whose variable v
    // is v + ½, and store states of five distinct values.
    #[test]
    fn euler_maps_its_state_onto_five_variables_in_order() {
        assert_eq!(<Euler as super::Variables>::COUNT.value(), 5, "five variables");
        let read = |variable: VariableIndex| f64::from(variable.value()) + 0.5;
        let conserved = Euler::conserved_load(read);
        assert_eq!(conserved.density.to_bits(), 0.5_f64.to_bits(), "the density");
        let vector = [1.5_f64, 2.5, 3.5].map(f64::to_bits);
        assert_eq!(conserved.momentum.map(f64::to_bits), vector, "the momentum along x, y and z");
        assert_eq!(conserved.energy.to_bits(), 4.5_f64.to_bits(), "the energy");
        let primitive = Euler::primitive_load(read);
        assert_eq!(primitive.density.to_bits(), 0.5_f64.to_bits(), "the density");
        assert_eq!(primitive.velocity.map(f64::to_bits), vector, "the velocity along x, y and z");
        assert_eq!(primitive.pressure.to_bits(), 4.5_f64.to_bits(), "the pressure");

        let expected = [(0, 2.0_f64), (1, -1.0), (2, 0.25), (3, 3.0), (4, 9.0)]
            .map(|(variable, value)| (VariableIndex::new(variable), value.to_bits()));
        let vector_stored = [-1.0, 0.25, 3.0];
        let mut stored = Vec::new();
        Euler::conserved_store(
            EulerConserved { density: 2.0, momentum: vector_stored, energy: 9.0 },
            |variable, value| stored.push((variable, value.to_bits())),
        );
        assert_eq!(stored, expected, "the conserved variables");
        stored.clear();
        Euler::primitive_store(
            EulerPrimitive { density: 2.0, velocity: vector_stored, pressure: 9.0 },
            |variable, value| stored.push((variable, value.to_bits())),
        );
        assert_eq!(stored, expected, "the primitive variables");
    }

    // Goal: shallow water's four variables are, in order, the depth, the momentum or the velocity
    // along x and y, and the bed. Loading reads each from its own variable and storing writes it
    // there, bit for bit. Method: as for Euler.
    #[test]
    fn shallow_water_maps_its_state_onto_four_variables_in_order() {
        assert_eq!(<ShallowWater as super::Variables>::COUNT.value(), 4, "four variables");
        let read = |variable: VariableIndex| f64::from(variable.value()) + 0.5;
        let conserved = ShallowWater::conserved_load(read);
        assert_eq!(conserved.depth.to_bits(), 0.5_f64.to_bits(), "the depth");
        let vector = [1.5_f64, 2.5].map(f64::to_bits);
        assert_eq!(conserved.momentum.map(f64::to_bits), vector, "the momentum along x and y");
        assert_eq!(conserved.bed.to_bits(), 3.5_f64.to_bits(), "the bed");
        let primitive = ShallowWater::primitive_load(read);
        assert_eq!(primitive.depth.to_bits(), 0.5_f64.to_bits(), "the depth");
        assert_eq!(primitive.velocity.map(f64::to_bits), vector, "the velocity along x and y");
        assert_eq!(primitive.bed.to_bits(), 3.5_f64.to_bits(), "the bed");

        let expected = [(0, 2.0_f64), (1, -1.0), (2, 0.25), (3, 9.0)]
            .map(|(variable, value)| (VariableIndex::new(variable), value.to_bits()));
        let vector_stored = [-1.0, 0.25];
        let mut stored = Vec::new();
        ShallowWater::conserved_store(
            ShallowWaterConserved { depth: 2.0, momentum: vector_stored, bed: 9.0 },
            |variable, value| stored.push((variable, value.to_bits())),
        );
        assert_eq!(stored, expected, "the conserved variables");
        stored.clear();
        ShallowWater::primitive_store(
            ShallowWaterPrimitive { depth: 2.0, velocity: vector_stored, bed: 9.0 },
            |variable, value| stored.push((variable, value.to_bits())),
        );
        assert_eq!(stored, expected, "the primitive variables");
    }

    // Goal: a block's Cartesian coordinates take the block's spacing along each axis, so the
    // volume per unit cross-section of a cell is its length along the sweep.
    #[test]
    fn cartesian_coordinates_take_the_block_spacing() {
        let axis = |spacing| AxisGeometry { origin: 0.0, spacing };
        let geometry = Geometry { row: axis(0.25), along_y: axis(0.5), along_z: axis(2.0) };
        let coordinates = Cartesian::of_block(&geometry);
        let origin = CellIndex::new(0);
        let row = RowPosition { along_y: origin, along_z: origin };
        let cell = CellPosition { row, along_x: origin };
        let lengths = Direction::ALL.map(|direction| coordinates.cell_volume(direction, cell));
        assert_eq!(lengths.map(f64::to_bits), [0.25_f64, 0.5, 2.0].map(f64::to_bits));
    }

    // Goal: a block whose origin is not finite gives no coordinates. The spacing alone, which is
    // all that the coordinates keep, does not show it.
    #[test]
    #[should_panic(expected = "the origin is finite")]
    fn a_block_at_no_finite_origin_has_no_coordinates() {
        let axis = |origin| AxisGeometry { origin, spacing: 0.25 };
        let geometry = Geometry { row: axis(f64::NAN), along_y: axis(0.0), along_z: axis(0.0) };
        let coordinates = Cartesian::of_block(&geometry);
        unreachable!("the geometry must be refused, not give {coordinates:?}");
    }

    // Goal: a scheme is shown as its three components, in the order of the `scheme` keys.
    #[test]
    fn a_scheme_is_shown_as_its_components() {
        let shown = AdvectionPlmMcHlleSspRk3::SCHEME.to_string();
        assert_eq!(shown, "PLM MC / HLLE / SSP-RK3");
    }
}
