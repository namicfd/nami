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
//! [`AdvectionDonorCellLlf`] is M0's one combination: linear advection, donor cell, LLF, forward
//! Euler, Cartesian coordinates, periodic boundaries. [`COMBINATIONS`] lists it, as it lists
//! every combination declared here.

use base::rows::{VariableCount, VariableIndex};
use kernels::advection::{Advection, Scalar};
use kernels::coordinates::{Cartesian, Coordinates};
use kernels::integrator::{FORWARD_EULER, Table};
use kernels::reconstruct::{DonorCell, Reconstruction};
use kernels::riemann::{LocalLaxFriedrichs, RiemannSolver};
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
pub const COMBINATIONS: [&str; 1] = ["AdvectionDonorCellLlf"];

/// M0's combination: linear advection, donor cell, LLF, forward Euler and Cartesian coordinates,
/// with periodic boundaries (the M0 plan, `docs/exec-plans/active/m0-advection/plan.md`).
#[derive(Clone, Copy, Debug)]
pub struct AdvectionDonorCellLlf;

impl Combination for AdvectionDonorCellLlf {
    type Coordinates = Cartesian;
    type Reconstruction = DonorCell;
    type Riemann = LocalLaxFriedrichs;
    type System = Advection;

    const INTEGRATOR: Table = FORWARD_EULER;
}

#[cfg(test)]
mod tests {
    use base::index::CellIndex;
    use base::rows::{RowPosition, VariableIndex};
    use kernels::advection::{Advection, Scalar};
    use kernels::coordinates::{Cartesian, CellPosition, Coordinates as _};
    use kernels::system::Direction;
    use mesh::block::{AxisGeometry, Geometry};

    use super::{BlockCoordinates as _, Variables as _};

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
