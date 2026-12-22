//! Linear advection along one axis of the unit cube, as a problem binary (ADR-0037, ADR-0041).
//!
//! The scalar u moves with the constant speed a along the one active axis, with periodic
//! boundaries, from one of the two initial profiles that the M0 plan gives this example
//! (`docs/exec-plans/active/m0-advection/plan.md`, task `m0-cli`):
//!
//! - `smooth`: u₀(x) = 16 x² (1 − x)², which is C² across the periodic wrap;
//! - `pulse`: 1 on [0.3, 0.45), and 0 elsewhere, the pulse that the plan moves by 0.3.
//!
//! Each cell starts from the exact average of the profile over the cell. Run it with
//! `cargo run --locked --example advection -- run <config>`, or `check <config>`, and a
//! configuration such as:
//!
//! ```toml
//! [mesh]
//! cells_x = 64
//! cells_y = 1
//! cells_z = 1
//!
//! [time]
//! courant = 0.8
//! end = 1.0
//!
//! [memory]
//! budget_bytes = 1048576
//!
//! [output]
//! directory = "advection-output"
//! time_interval = 0.25
//!
//! [diagnostics]
//! step_interval = 1
//!
//! [scheme]
//! reconstruction = "donor cell"
//! riemann_solver = "LLF"
//! integrator = "forward Euler"
//!
//! [advection]
//! speed = 1.0
//! profile = "smooth"
//! ```
//!
//! `advection.speed` is a along the active axis, of either sign and not zero.
//!
//! The example compiles every advection combination of `solver::problem::COMBINATIONS`, and the
//! `scheme` keys choose one (`solver::cli`, ADR-0035, point 2), spelt as the table of
//! combinations, `reference::combinations::TABLE`, spells its components: the reconstruction
//! `donor cell`, `PLM minmod`, `PLM van Leer` or `PLM MC`, the Riemann solver `LLF` or `HLLE`,
//! and the integrator `forward Euler` with donor cell, or `SSP-RK2` or `SSP-RK3` with PLM. PLM
//! takes `time.courant` up to ½, donor cell up to 1.

use core::marker::PhantomData;
use std::process::ExitCode;

use base::index::CellIndex;
use base::rows::{AxisExtent, RowPosition, VariableIndex};
use kernels::advection::{self as system, AdvectionParameters};
use kernels::math;
use mesh::block::{AxisGeometry, BlockMut};
use solver::cli::{
    self, Compiled, KEY_DIAGNOSTICS_INTERVAL, KEY_INTEGRATOR, KEY_OUTPUT_INTERVAL,
    KEY_RECONSTRUCTION, KEY_RIEMANN_SOLVER, Offer,
};
use solver::config::{Config, Key, Kind};
use solver::problem::{
    AdvectionDonorCellHlle, AdvectionDonorCellLlf, AdvectionPlmMcHlleSspRk2,
    AdvectionPlmMcHlleSspRk3, AdvectionPlmMcLlfSspRk2, AdvectionPlmMcLlfSspRk3,
    AdvectionPlmMinmodHlleSspRk2, AdvectionPlmMinmodHlleSspRk3, AdvectionPlmMinmodLlfSspRk2,
    AdvectionPlmMinmodLlfSspRk3, AdvectionPlmVanLeerHlleSspRk2, AdvectionPlmVanLeerHlleSspRk3,
    AdvectionPlmVanLeerLlfSspRk2, AdvectionPlmVanLeerLlfSspRk3, COMBINATIONS, Combination, Problem,
};
use solver::time_loop::{
    InitError, InitReason, KEY_BUDGET, KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z, KEY_COURANT, KEY_END,
    KEY_OUTPUT_DIRECTORY,
};

/// The speed a along the active axis.
const KEY_SPEED: Key =
    Key { name: "advection.speed", kind: Kind::Speed, meaning: "the speed along the active axis" };

/// The initial profile: `smooth` or `pulse`.
const KEY_PROFILE: Key = Key {
    name: "advection.profile",
    kind: Kind::Text,
    meaning: "the initial profile, `smooth` or `pulse`",
};

/// The keys of the solver, of the command line, of the scheme, and of the problem.
const SCHEMA: [Key; 14] = [
    KEY_CELLS_X,
    KEY_CELLS_Y,
    KEY_CELLS_Z,
    KEY_COURANT,
    KEY_END,
    KEY_BUDGET,
    KEY_OUTPUT_DIRECTORY,
    KEY_OUTPUT_INTERVAL,
    KEY_DIAGNOSTICS_INTERVAL,
    KEY_RECONSTRUCTION,
    KEY_RIEMANN_SOLVER,
    KEY_INTEGRATOR,
    KEY_SPEED,
    KEY_PROFILE,
];

/// The lower edge of the pulse.
const PULSE_START: f64 = 0.3;

/// The upper edge of the pulse.
const PULSE_END: f64 = 0.45;

/// The edges of a cell along the active axis: it covers [`low`, `high`).
#[derive(Clone, Copy, Debug)]
struct Edges {
    /// The lower edge.
    low: f64,
    /// The upper edge, above the lower.
    high: f64,
}

/// An initial profile on [0, 1), extended with period 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Profile {
    /// The polynomial u₀(x) = 16 x² (1 − x)².
    Smooth,
    /// The value 1 on [[`PULSE_START`], [`PULSE_END`]), and 0 elsewhere.
    Pulse,
}

/// Linear advection along the active axis with the combination `C`, from the profile that the
/// configuration chooses.
#[derive(Debug)]
struct Advection<C>(PhantomData<C>);

/// Every advection combination of `solver::problem::COMBINATIONS`, of which the configuration
/// chooses one.
#[derive(Debug)]
struct Combinations;

impl Compiled for Combinations {
    const SCHEMA: &'static [Key] = &SCHEMA;

    fn offer_each<O: Offer>(&self, offer: &mut O) {
        // The offers below are one per advection entry of COMBINATIONS, whose type names start
        // with `Advection`: a new one needs one here too.
        let advection = COMBINATIONS.iter().filter(|name| name.starts_with("Advection")).count();
        assert_eq!(advection, 14, "the example offers every advection combination of the solver");
        assert!(cli::schema_holds_scheme_keys(&SCHEMA), "the configuration chooses the scheme");
        offer.offer(Advection::<AdvectionDonorCellLlf>(PhantomData));
        offer.offer(Advection::<AdvectionDonorCellHlle>(PhantomData));
        offer.offer(Advection::<AdvectionPlmMinmodLlfSspRk2>(PhantomData));
        offer.offer(Advection::<AdvectionPlmMinmodLlfSspRk3>(PhantomData));
        offer.offer(Advection::<AdvectionPlmMinmodHlleSspRk2>(PhantomData));
        offer.offer(Advection::<AdvectionPlmMinmodHlleSspRk3>(PhantomData));
        offer.offer(Advection::<AdvectionPlmVanLeerLlfSspRk2>(PhantomData));
        offer.offer(Advection::<AdvectionPlmVanLeerLlfSspRk3>(PhantomData));
        offer.offer(Advection::<AdvectionPlmVanLeerHlleSspRk2>(PhantomData));
        offer.offer(Advection::<AdvectionPlmVanLeerHlleSspRk3>(PhantomData));
        offer.offer(Advection::<AdvectionPlmMcLlfSspRk2>(PhantomData));
        offer.offer(Advection::<AdvectionPlmMcLlfSspRk3>(PhantomData));
        offer.offer(Advection::<AdvectionPlmMcHlleSspRk2>(PhantomData));
        offer.offer(Advection::<AdvectionPlmMcHlleSspRk3>(PhantomData));
    }
}

impl Profile {
    /// The average of the profile over `cell`, within [0, 1].
    fn average(self, cell: Edges) -> f64 {
        let Edges { low, high } = cell;
        assert!(low >= 0.0, "a cell of the unit cube starts at 0 or above: {low}");
        assert!(high > low, "a cell has a positive width: [{low}, {high})");
        assert!(high <= 1.0, "a cell of the unit cube ends at 1 or below: {high}");
        let average = match self {
            // The antiderivative of 16 x² (1 − x)² is 16 x³ (1/3 − x/2 + x²/5).
            Self::Smooth => {
                let antiderivative = |point: f64| {
                    16.0 * point * point * point * (1.0 / 3.0 - point / 2.0 + point * point / 5.0)
                };
                (antiderivative(high) - antiderivative(low)) / (high - low)
            }
            Self::Pulse => {
                let overlap = math::min(high, PULSE_END) - math::max(low, PULSE_START);
                if overlap > 0.0 { overlap / (high - low) } else { 0.0 }
            }
        };
        assert!(average.is_finite(), "an average of a bounded profile is finite");
        average
    }
}

/// The positions of the interior cells of an axis, each with its number counted from the
/// axis's first interior cell.
fn interior(extent: AxisExtent) -> impl Iterator<Item = (u32, CellIndex)> {
    let ghosts = extent.ghosts.value();
    assert!(ghosts <= extent.interior.value(), "an axis has as many interior cells as ghosts");
    assert!(extent.interior.value() > 0, "an axis has an interior cell");
    (0..extent.interior.value()).map(move |cell| (cell, CellIndex::new(ghosts + cell)))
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

impl<C: Combination<System = system::Advection>> Problem for Advection<C> {
    type Combination = C;
    type Settings = Profile;

    const SCHEMA: &'static [Key] = &SCHEMA;

    fn parameters(&self, config: &Config) -> Result<(AdvectionParameters, Profile), InitError> {
        let profile = match config.text(KEY_PROFILE.name) {
            "smooth" => Profile::Smooth,
            "pulse" => Profile::Pulse,
            other => {
                let message = format!(
                    "{} = {other:?} is not a profile; set it to \"smooth\" or \"pulse\"",
                    KEY_PROFILE.name
                );
                return Err(InitError {
                    reason: InitReason::Configuration,
                    message: message.into(),
                });
            }
        };
        let speed = config.float(KEY_SPEED.name);
        assert!(speed.is_finite(), "the configuration checked that the speed is finite");
        let cells = [KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z].map(|key| config.cells(key.name));
        let active = cells.map(|count| count.value() > 1);
        assert_eq!(
            active.iter().filter(|&&axis_active| axis_active).count(),
            1,
            "the solver checked one axis"
        );
        let velocity = active.map(|axis_active| if axis_active { speed } else { 0.0 });
        Ok((AdvectionParameters { velocity }, profile))
    }

    fn initial_conditions(
        &self,
        _parameters: &AdvectionParameters,
        settings: &Profile,
        block: &mut BlockMut<'_>,
    ) {
        assert_eq!(block.layout().variables().value(), 1, "advection has one variable");
        let extents = block.layout().shape().extents();
        let axes = [extents.row, extents.along_y, extents.along_z];
        let active = axes.map(|extent| extent.interior.value() > 1);
        let geometry = block.geometry();
        let geometries = [geometry.row, geometry.along_y, geometry.along_z];
        let found = geometries
            .into_iter()
            .zip(active)
            .find_map(|(axis, axis_active)| axis_active.then_some(axis));
        let axis = found.expect("the solver checked that one axis is active");
        let [along_x, along_y, along_z] = axes;
        let rows = interior(along_z).flat_map(|(cell_z, position_z)| {
            interior(along_y).map(move |(cell_y, position_y)| {
                ([cell_y, cell_z], RowPosition { along_y: position_y, along_z: position_z })
            })
        });
        let mut set = 0_u32;
        for ([cell_y, cell_z], position) in rows {
            let row = block.state_mut().row_mut(VariableIndex::new(0), position);
            for (cell_x, cell) in interior(along_x) {
                let mut numbers = [cell_x, cell_y, cell_z].into_iter().zip(active);
                let number = numbers
                    .find_map(|(number_along, axis_active)| axis_active.then_some(number_along));
                let cell_edges = edges(axis, number.expect("one axis is active"));
                let value = row.get_mut(cell.to_usize()).expect("the cell is in the row");
                *value = settings.average(cell_edges);
                set += 1;
            }
        }
        let cells = along_x.interior.value() * along_y.interior.value() * along_z.interior.value();
        assert_eq!(set, cells, "every interior cell is set");
    }
}

fn main() -> ExitCode {
    cli::main_compiled(Combinations)
}
