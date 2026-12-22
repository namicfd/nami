//! The `Problem` trait and the combination type that a problem selects (ADR-0037).
//!
//! A run is a compiled combination of extension points (ADR-0037, point 1). A problem names its
//! combination as a type that implements [`Combination`], lists the keys of its configuration,
//! turns the configuration into the equation system's parameters and its own settings, and sets
//! the initial conditions from them. User boundary conditions and source terms come later: M0 has
//! periodic boundaries only, and no sources.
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
//! under SSP-RK2 or SSP-RK3, such as [`AdvectionPlmMinmodLlfSspRk2`]. [`COMBINATIONS`] lists
//! them all, as it lists every combination declared here.
//!
//! A problem binary may compile several combinations and run the one that its configuration
//! chooses at init (ADR-0035, point 2; ADR-0037, point 1): `crate::cli` reads the [`Scheme`] of
//! the configuration and runs the combination whose [`Selectable::SCHEME`] it is. A
//! reconstruction's and a Riemann solver's names come from [`Named`], an integrator's from its
//! table, each spelt as `reference::combinations::TABLE` spells it.

use core::fmt;

use base::rows::{VariableCount, VariableIndex};
use kernels::advection::{Advection, Scalar};
use kernels::coordinates::{Cartesian, Coordinates};
use kernels::integrator::{FORWARD_EULER, SSP_RK2, SSP_RK3, Table};
use kernels::limiter::{Minmod, MonotonizedCentral, VanLeer};
use kernels::reconstruct::{DonorCell, Plm, Reconstruction};
use kernels::riemann::{Hlle, LocalLaxFriedrichs, RiemannSolver};
use kernels::system::{EquationSystem, WaveSpeedBounds};
use mesh::block::{BlockMut, Geometry};

use crate::config::{Config, Key};
use crate::time_loop::InitError;

/// The extension points that a run is compiled with (ADR-0037, point 2), named as types.
///
/// Boundary conditions are not part of it: they are chosen per block face at init, and M0 has
/// only periodic ones.
pub trait Combination {
    /// The equation system, with the bounds on its Riemann fan and its variables.
    type System: WaveSpeedBounds + Variables;
    /// The reconstruction of face states from cell averages; its ghost width sets the block's.
    type Reconstruction: Reconstruction;
    /// The numerical flux at a face.
    type Riemann: RiemannSolver<Self::System>;
    /// The face areas, cell volumes and geometric source terms.
    type Coordinates: BlockCoordinates;
    /// The time integrator: a table of stages in the 3S* form.
    const INTEGRATOR: Table;
    /// The largest Courant number ν at which the scheme keeps the claims of its row in
    /// `reference::combinations::TABLE`, in (0, 1]: 1 for donor cell under forward Euler, which
    /// is monotone for ν ≤ 1, and ½ for PLM under SSP-RK2 or SSP-RK3, which is TVD for ν ≤ ½
    /// (the M0b plan, Numerics). `Solver::init` refuses a larger `time.courant`. It has no
    /// default, so that each combination states its own.
    const COURANT_MAX: f64;
}

/// The name of a component of a combination, as the configuration's `scheme` keys and
/// `reference::combinations::TABLE` spell it: `PLM MC` for PLM with the MC limiter, say.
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
}

/// How an equation system's named state structs map onto the variables of a block's rows, one
/// accessor per system (ADR-0043).
///
/// Conserved and primitive states have the same variables, in the same order: variable `v` of a
/// block holds the `v`-th field of the conserved state, and the reconstruction's rows hold the
/// `v`-th field of the primitive state.
pub trait Variables: EquationSystem {
    /// The variables of a state: the rows that a block holds per cell.
    const COUNT: VariableCount;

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
/// not named here, and `tests/advection_reference.rs` fails an entry that has no line in its list
/// of the combinations it runs or no row in `reference::combinations::TABLE`, and runs the
/// checks of each entry's row on it. A row with no entry does not fail, since a reference lands
/// before the combination it tests.
pub const COMBINATIONS: [&str; 14] = [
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
];

/// The largest Courant number of donor cell under forward Euler, with LLF or HLLE: 1. Both
/// fluxes are the upwind flux for linear advection, and upwind's new average is the convex
/// combination (1 − ν) ūᵢ + ν ūᵢ₋₁ for a > 0, monotone for ν ≤ 1 (R. J. `LeVeque`, *Finite
/// Volume Methods for Hyperbolic Problems*, 2002, § 4.4).
const COURANT_MAX_DONOR_CELL: f64 = 1.0;

/// The largest Courant number of PLM with the minmod, van Leer or MC limiter, under SSP-RK2 or
/// SSP-RK3: ½. Each limiter lies in Sweby's TVD region, 0 ≤ φ(r) ≤ 2 and 0 ≤ φ(r)/r ≤ 2 (Sweby
/// 1984), so the incremental coefficient of Harten's lemma of one forward-Euler step lies in
/// [0, 2ν], and the step is TVD for ν ≤ ½ (Harten 1983). SSP-RK2 and SSP-RK3 are convex
/// combinations of forward-Euler steps, with SSP coefficient 1, so they keep that bound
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
    type System = Advection;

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
    type System = Advection;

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
    type System = Advection;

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
    type System = Advection;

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
    type System = Advection;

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
    type System = Advection;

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
    type System = Advection;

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
    type System = Advection;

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
    type System = Advection;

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
    type System = Advection;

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
    type System = Advection;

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
    type System = Advection;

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
    type System = Advection;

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
    type System = Advection;

    const COURANT_MAX: f64 = COURANT_MAX_PLM;
    const INTEGRATOR: Table = SSP_RK3;
}

#[cfg(test)]
mod tests {
    use core::any::type_name;

    use base::index::CellIndex;
    use base::rows::{RowPosition, VariableIndex};
    use kernels::advection::{Advection, Scalar};
    use kernels::coordinates::{Cartesian, CellPosition, Coordinates as _};
    use kernels::system::Direction;
    use mesh::block::{AxisGeometry, Geometry};
    use reference::combinations::TABLE;

    use super::{
        AdvectionDonorCellHlle, AdvectionDonorCellLlf, AdvectionPlmMcHlleSspRk2,
        AdvectionPlmMcHlleSspRk3, AdvectionPlmMcLlfSspRk2, AdvectionPlmMcLlfSspRk3,
        AdvectionPlmMinmodHlleSspRk2, AdvectionPlmMinmodHlleSspRk3, AdvectionPlmMinmodLlfSspRk2,
        AdvectionPlmMinmodLlfSspRk3, AdvectionPlmVanLeerHlleSspRk2, AdvectionPlmVanLeerHlleSspRk3,
        AdvectionPlmVanLeerLlfSspRk2, AdvectionPlmVanLeerLlfSspRk3, BlockCoordinates as _,
        COMBINATIONS, Scheme, Selectable, Variables as _,
    };

    /// The type name of the combination `C` and its scheme, which it checks against `names`:
    /// the reconstruction, the Riemann solver and the integrator, as `C`'s type names them.
    fn entry<C: Selectable>(names: [&str; 3]) -> (&'static str, Scheme<'static>) {
        let name = type_name::<C>();
        assert!(name.starts_with("solver::problem::"), "a combination of this module: {name}");
        let [reconstruction, riemann_solver, integrator] = names;
        let expected = Scheme { reconstruction, riemann_solver, integrator };
        assert_eq!(C::SCHEME, expected, "{name}: its components are named as its type says");
        (name, C::SCHEME)
    }

    // Goal: the scheme of each entry of COMBINATIONS names the components its type names, and
    // spells them as one row of `reference::combinations::TABLE` does, so that a configuration
    // that spells them as the table does chooses it, and no two entries share a scheme. Method:
    // list the entries' types in the order of COMBINATIONS, each beside the scheme its type
    // names, so that swapped component names fail, check each name against its entry, and find
    // each scheme among the advection rows, since every entry advects and the Burgers rows spell
    // the same components, and among the others.
    #[test]
    fn each_combination_is_chosen_by_the_components_of_its_row() {
        let entries = [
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
        ];
        assert_eq!(entries.len(), COMBINATIONS.len(), "one entry per combination");
        for ((name, scheme), listed) in entries.iter().zip(COMBINATIONS) {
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
                spelt && combination.system == "advection"
            });
            assert_eq!(rows.count(), 1, "{listed}: {scheme} spells the components of one row");
            let same = entries.iter().filter(|(_, other)| other == scheme).count();
            assert_eq!(same, 1, "{listed}: no other combination has {scheme}");
        }
        let expected =
            Scheme { reconstruction: "PLM MC", riemann_solver: "HLLE", integrator: "SSP-RK3" };
        assert_eq!(AdvectionPlmMcHlleSspRk3::SCHEME, expected, "spelt as the table spells it");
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
}
