//! The conservative update, and the template for every row kernel (ADR-0043).
//!
//! Copy this shape when you write a kernel:
//!
//! 1. a free function without `self`, over rows, primitives and small `Copy` structs that name its
//!    arguments, and generic over the coordinates, never a trait object;
//! 2. lengths and arguments asserted before the loop, which also lets the compiler drop the bounds
//!    checks;
//! 3. a branch-free loop over zipped rows, `array_windows` or `chunks_exact`, with no raw indexing;
//! 4. a per-row backstop after the loop: every value written is finite (ADR-0004), and the flag
//!    into which the loop folds its per-cell checks without a branch holds (ADR-20261215-1518).
//!
//! The tests show the matching pattern: exact expected bits, a check that the solution *moved*
//! correctly, the conservation identity, and one test per assertion (the negative space).
//!
//! [`update_row`] is the update of the 3D data model: one row of a block (ADR-0043), one sweep
//! direction at a time. Each cell's change is [`Coordinates::flux_change`]: by default the
//! area/volume form (ADR-0035), with an area at each face and a volume in each cell, and for
//! Cartesian coordinates the 1D form `(Δt/Δxₐ) (F_{i+½} − F_{i−½})` (ADR-0042, point 4). It updates
//! the row in place, so the sweeps along x, y and z add their flux differences to the same state.
//! With Cartesian coordinates, a sweep whose fluxes are uniform leaves the row bitwise unchanged.
//!
//! [`add_source_row`] adds a source term (`crate::source`) to such a row, by
//! [`Coordinates::source_change`], after the sweep whose face states gave it.

use base::index::{CellCount, CellIndex};

use crate::coordinates::{CellFluxes, CellPosition, CellSource, Coordinates};
use crate::reduce::all_finite;
use crate::system::Direction;

/// One sweep of [`update_row`] or [`add_source_row`]: the time step, and where the updated cells
/// lie in the block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sweep {
    /// The time step `Δt` that the fluxes or the source act over: positive and finite.
    pub time_step: f64,
    /// The position in the block of the first updated cell; the others follow it along x.
    pub cell_first: CellPosition,
}

/// The fluxes at the two faces of each cell of a row, normal to the sweep direction: one value
/// per cell on each side.
///
/// The constructors assert that every flux is finite, once per row and in every build: the
/// update's side of the pair with the Riemann solver's check on its flux (ADR-0004).
#[derive(Clone, Copy, Debug)]
pub struct FaceFluxes<'a> {
    /// The direction of the face normals: x for the faces within a row, y or z for the faces
    /// between neighbouring rows. The constructors tie it to the layout of the fluxes.
    direction: Direction,
    /// The flux at each cell's face on the side of lower i, j or k.
    low: &'a [f64],
    /// The flux at each cell's face on the side of higher i, j or k.
    high: &'a [f64],
}

impl<'a> FaceFluxes<'a> {
    /// The faces of a sweep along the row, x, from `flux`, which holds one value per face.
    ///
    /// A row of n cells has n + 1 faces along x. Each interior face is the high face of one cell
    /// and the low face of the next, read from the same value, so the fluxes telescope.
    #[must_use]
    pub fn along_row(flux: &'a [f64]) -> Self {
        assert!(flux.len() >= 2, "a row of at least one cell has at least two faces");
        // Neither split can fail: `flux` holds at least two faces, as just asserted.
        let (_, high) = flux.split_first().expect("a flux row of two or more has a first face");
        let (_, low) = flux.split_last().expect("a flux row of two or more has a last face");
        assert!(all_finite(flux), "the face fluxes must be finite; NaN is always a bug (ADR-0005)");
        Self { direction: Direction::AlongX, low, high }
    }

    /// The faces of a sweep across rows, along `direction`, y or z: `low` holds the fluxes at the
    /// faces of lower j or k, `high` those at the faces of higher j or k, one value per cell of
    /// the row.
    ///
    /// No face flux is shared within the row. For conservation over the block, the caller passes
    /// the same flux row as `high` for one row and as `low` for its neighbour.
    #[must_use]
    pub fn across_rows(direction: Direction, low: &'a [f64], high: &'a [f64]) -> Self {
        assert_ne!(direction, Direction::AlongX, "a sweep across rows is along y or z");
        assert!(!low.is_empty(), "a row has at least one cell, so one face on each side");
        assert_eq!(low.len(), high.len(), "each cell has a low and a high face");
        assert!(
            all_finite(low),
            "the face fluxes must be finite: a low face is not; NaN is always a bug (ADR-0005)"
        );
        assert!(
            all_finite(high),
            "the face fluxes must be finite: a high face is not; NaN is always a bug (ADR-0005)"
        );
        Self { direction, low, high }
    }
}

/// The source of one variable in each cell of a row, from the face states of a sweep, in units of
/// a flux difference (`crate::source`).
///
/// The constructor asserts that every value is finite, once per row and in every build.
#[derive(Clone, Copy, Debug)]
pub struct SourceRow<'a> {
    /// The direction of the sweep whose face states gave the source.
    direction: Direction,
    /// The source in each cell.
    values: &'a [f64],
}

impl<'a> SourceRow<'a> {
    /// The source `values`, one per cell of the row, of a sweep along `direction`.
    #[must_use]
    pub fn new(direction: Direction, values: &'a [f64]) -> Self {
        assert!(!values.is_empty(), "a row has at least one cell, so one source");
        assert!(all_finite(values), "the source must be finite; NaN is always a bug (ADR-0005)");
        Self { direction, values }
    }
}

/// Applies the conservative update `ū_i ← ū_i − (Δt/V_i) (A_{i+½} F_{i+½} − A_{i−½} F_{i−½})`
/// to one row, in place, for the sweep direction of `fluxes`.
///
/// `state` holds the cells of the row that the sweep updates, from `sweep.cell_first` on along x,
/// and `fluxes` one face flux on each side of each of them. Each cell's change comes from
/// [`Coordinates::flux_change`]: in the area/volume form above, with `A` and `V` per unit of a
/// cross-section across the sweep, or in a form of the coordinates' own, as Cartesian's
/// `(Δt/Δxₐ) (F_{i+½} − F_{i−½})` (`crate::coordinates`). The flags that `flux_change` returns
/// with each change, the coordinates' checks on the cell's areas, volume and time step, are
/// folded with `&` and asserted once after the loop, in every build (ADR-20261211-1515).
///
/// Conservation (`TIGER_STYLE.md`, Conservation and form): in a sweep along the row, each
/// interior flux is shared by the two cells beside its face, so `Σ V_i ū_i` over the row changes
/// only by `Δt A F` at the row's two ends, to round-off; with Cartesian coordinates `V_i` is a
/// constant and this is the row total. In a sweep across rows no flux is shared within the row:
/// each cell changes by its own flux difference, and the block's total is conserved when
/// neighbouring rows share the flux row between them (`FaceFluxes::across_rows`).
pub fn update_row<C: Coordinates>(
    coordinates: &C,
    sweep: Sweep,
    fluxes: FaceFluxes<'_>,
    state: &mut [f64],
) {
    let (direction, first) = (fluxes.direction, sweep.cell_first);
    // `FaceFluxes` holds as many high faces as low ones.
    assert_eq!(fluxes.low.len(), state.len(), "one flux per face: a low face for each cell");
    assert!(sweep.time_step > 0.0, "time step must be positive");
    assert!(sweep.time_step.is_finite(), "time step must be finite");
    let count = CellCount::from_usize(state.len());
    let end = first.along_x.value().checked_add(count.value());
    assert!(end.is_some(), "the row's positions fit in u32 (ADR-0002): {first:?}, {count:?}");
    let positions = [first.along_x, first.row.along_y, first.row.along_z];
    let [position_normal, _, _] = direction.to_face_frame(positions);
    assert!(position_normal.value() < u32::MAX, "the row's high faces fit in u32: {first:?}");
    assert!(coordinates.face_area(direction, first) > 0.0, "a face area must be positive");
    assert!(coordinates.cell_volume(direction, first) > 0.0, "a cell volume must be positive");

    let cells = state.iter_mut().zip(fluxes.low).zip(fluxes.high).zip(count.indices());
    let mut checks_pass = true;
    for (((value, &flux_low), &flux_high), offset) in cells {
        let along_x = CellIndex::new(first.along_x.value() + offset.value());
        let cell = CellPosition { along_x, ..first };
        let cell_fluxes = CellFluxes { flux_low, flux_high, time_step: sweep.time_step };
        let cell_change = coordinates.flux_change(direction, cell, cell_fluxes);
        checks_pass &= cell_change.checks_pass;
        *value -= cell_change.change;
    }

    assert!(
        checks_pass,
        "{direction:?} sweep, row from {first:?}: a cell failed the coordinates' checks on its \
         face areas, volume and time step; a release-checked build names the check",
    );
    assert!(all_finite(state), "updated state must be finite; NaN is always a bug (ADR-0005)");
}

/// Adds the source term of one row, `ū_i ← ū_i + (Δt/V_i) S_i`, in place.
///
/// `state` holds the cells of the row from `sweep.cell_first` on along x, and `source` one value
/// for each of them, with the sign of the right-hand side. Each cell's change comes from
/// [`Coordinates::source_change`], with the factor by which [`update_row`] multiplies a flux
/// difference. Its flags are folded with `&` and asserted once after the loop, in every build
/// (ADR-20261215-1518).
pub fn add_source_row<C: Coordinates>(
    coordinates: &C,
    sweep: Sweep,
    source: SourceRow<'_>,
    state: &mut [f64],
) {
    let (direction, first) = (source.direction, sweep.cell_first);
    assert_eq!(source.values.len(), state.len(), "one source value for each cell");
    assert!(sweep.time_step > 0.0, "time step must be positive");
    assert!(sweep.time_step.is_finite(), "time step must be finite");
    let count = CellCount::from_usize(state.len());
    let end = first.along_x.value().checked_add(count.value());
    assert!(end.is_some(), "the row's positions fit in u32 (ADR-0002): {first:?}, {count:?}");
    assert!(coordinates.cell_volume(direction, first) > 0.0, "a cell volume must be positive");

    let mut checks_pass = true;
    for ((value, &cell_source), offset) in state.iter_mut().zip(source.values).zip(count.indices())
    {
        let along_x = CellIndex::new(first.along_x.value() + offset.value());
        let cell = CellPosition { along_x, ..first };
        let acting = CellSource { source: cell_source, time_step: sweep.time_step };
        let cell_change = coordinates.source_change(direction, cell, acting);
        checks_pass &= cell_change.checks_pass;
        *value += cell_change.change;
    }

    assert!(
        checks_pass,
        "{direction:?} sweep, source of the row from {first:?}: a cell failed the coordinates' \
         checks on its volume and time step; a release-checked build names the check",
    );
    assert!(all_finite(state), "updated state must be finite; NaN is always a bug (ADR-0005)");
}

#[cfg(test)]
mod tests {
    use std::panic::catch_unwind;

    use base::index::CellIndex;
    use base::rows::RowPosition;

    use super::{FaceFluxes, SourceRow, Sweep, add_source_row, update_row};
    use crate::coordinates::{
        Cartesian, CellFluxes, CellPosition, CellSource, CheckedChange, Coordinates,
    };
    use crate::reduce::sum_compensated;
    use crate::system::Direction;

    fn bits(values: &[f64]) -> Vec<u64> {
        values.iter().map(|value| value.to_bits()).collect()
    }

    /// One order of the operations of a cell's update: the change from its low and high fluxes.
    type CellUpdate<'a> = &'a dyn Fn(f64, f64) -> f64;

    /// The cell at positions `along_x`, `along_y` and `along_z` of a block.
    fn position([along_x, along_y, along_z]: [u32; 3]) -> CellPosition {
        let row =
            RowPosition { along_y: CellIndex::new(along_y), along_z: CellIndex::new(along_z) };
        CellPosition { row, along_x: CellIndex::new(along_x) }
    }

    /// Coordinates with one area and one volume that a test sets, to reach the update's own
    /// checks on them: `Cartesian::new` already refuses such values.
    #[derive(Debug)]
    struct Given {
        area: f64,
        volume: f64,
    }

    impl Coordinates for Given {
        fn face_area(&self, _direction: Direction, _cell: CellPosition) -> f64 {
            self.area
        }

        fn cell_volume(&self, _direction: Direction, _cell: CellPosition) -> f64 {
            self.volume
        }
    }

    /// Coordinates whose areas and volumes differ from face to face and from cell to cell, in
    /// small integers and powers of two, so that hand-computed updates are exact: the face on
    /// the low side of a cell at position p along the sweep has area p + 1, and a cell has volume
    /// 2 at an even position along x and 4 at an odd one.
    struct Graded;

    impl Coordinates for Graded {
        fn face_area(&self, direction: Direction, cell: CellPosition) -> f64 {
            let positions = [cell.along_x, cell.row.along_y, cell.row.along_z];
            let [along_normal, _, _] = direction.to_face_frame(positions);
            f64::from(along_normal.value()) + 1.0
        }

        fn cell_volume(&self, _direction: Direction, cell: CellPosition) -> f64 {
            if cell.along_x.value().is_multiple_of(2) { 2.0 } else { 4.0 }
        }
    }

    /// Runs one sweep of `update_row` along x on a copy of `state`, starting at `cell_first`,
    /// and returns the result.
    fn along_x(
        coordinates: &impl Coordinates,
        sweep: Sweep,
        flux: &[f64],
        state: &[f64],
    ) -> Vec<f64> {
        let mut row = state.to_vec();
        update_row(coordinates, sweep, FaceFluxes::along_row(flux), &mut row);
        row
    }

    /// `count` values in [-1, 1) from a fixed linear congruential sequence started at `seed`, so
    /// that a test sees the same data on every run and platform.
    fn sequence(seed: u64, count: u32) -> Vec<f64> {
        let mut generator = seed;
        let draw = |_| {
            generator = generator.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let high = u32::try_from(generator >> 32).expect("the high half of a u64 fits in u32");
            f64::from(high) / 2_147_483_648.0 - 1.0
        };
        (0..count).map(draw).collect()
    }

    /// A sweep of `time_step` over the row that starts at the block's first cell.
    fn from_origin(time_step: f64) -> Sweep {
        Sweep { time_step, cell_first: position([0, 0, 0]) }
    }

    // Goal: the row update matches hand-computed values bit for bit, uses each direction's own
    // spacing, and applies each face's own area and each cell's own volume. Method: one row
    // swept along x, y and z of a Cartesian block whose spacings differ, then along x and y with
    // `Graded` coordinates, starting at x = 1 so that the cells' positions matter; small
    // integers and powers of two, so every operation is exact. A kernel that ignores the areas,
    // mixes up the low and high face, or uses one volume for the row fails the `Graded` part.
    #[test]
    fn row_update_matches_hand_computed_values() {
        let coordinates = Cartesian::new([0.5, 0.25, 2.0]);
        let state = [1.0, 2.0, 4.0];
        let flux = [0.0, 2.0, 6.0, 8.0];
        // Δt/Δx = 0.5.
        let swept_x = along_x(&coordinates, from_origin(0.25), &flux, &state);
        assert_eq!(bits(&swept_x), bits(&[0.0, 0.0, 3.0]));
        // The same fluxes as the faces between rows: Δt/Δy = 1 and Δt/Δz = 0.125.
        let (low, high) = ([0.0, 2.0, 6.0], [2.0, 6.0, 8.0]);
        let expected =
            [(Direction::AlongY, [-1.0, -2.0, 2.0]), (Direction::AlongZ, [0.75, 1.5, 3.75])];
        for (direction, values) in expected {
            let mut row = state;
            let fluxes = FaceFluxes::across_rows(direction, &low, &high);
            update_row(&coordinates, from_origin(0.25), fluxes, &mut row);
            assert_eq!(bits(&row), bits(&values), "swept along {direction:?}");
        }
        // Graded, along x from x = 1: areas 2, 3, 4, 5 at the faces, volumes 4, 2, 4.
        let sweep = Sweep { time_step: 1.0, cell_first: position([1, 2, 0]) };
        let graded_x = along_x(&Graded, sweep, &flux, &state);
        assert_eq!(bits(&graded_x), bits(&[-0.5, -7.0, 0.0]));
        // Graded, across rows at y = 2: areas 3 below and 4 above every cell.
        let mut graded_y = state;
        let fluxes = FaceFluxes::across_rows(Direction::AlongY, &low, &high);
        update_row(&Graded, sweep, fluxes, &mut graded_y);
        assert_eq!(bits(&graded_y), bits(&[-1.0, -7.0, 0.5]));
    }

    // Goal: the solution moves correctly. A step advected with upwind fluxes at a Courant
    // number of exactly one moves by exactly one cell; a kernel that does nothing fails this.
    #[test]
    fn row_step_moves_one_cell_at_unit_courant_number() {
        let coordinates = Cartesian::new([0.25, 1.0, 1.0]);
        // Upwind flux for unit speed: the value of the cell to the left, with inflow 1.
        let flux = [1.0, 1.0, 1.0, 0.0, 0.0];
        let swept = along_x(&coordinates, from_origin(0.25), &flux, &[1.0, 1.0, 0.0, 0.0]);
        assert_eq!(bits(&swept), bits(&[1.0, 1.0, 1.0, 0.0]));
    }

    // Goal: conservation along the row. The interior fluxes telescope, so the total changes by
    // exactly `-(Δt/Δx) (F_last - F_first)`. The data are integers, so the identity holds
    // bitwise.
    #[test]
    fn row_total_changes_only_by_the_boundary_fluxes() {
        let coordinates = Cartesian::new([4.0, 1.0, 1.0]);
        let state = [3.0, 1.0, 4.0, 1.0, 5.0];
        let flux = [2.0, 7.0, 1.0, 8.0, 2.0, 8.0];
        let swept = along_x(&coordinates, from_origin(1.0), &flux, &state);
        let change = sum_compensated(&swept) - sum_compensated(&state);
        assert_eq!(change.to_bits(), (-0.25_f64 * (8.0 - 2.0)).to_bits());
    }

    // Goal: conservation along the row where areas and volumes vary: the volume-weighted total
    // `Σ V_i ū_i` changes by exactly `−Δt (A_last F_last − A_first F_first)`. Method: `Graded`
    // from x = 1 (areas 2 and 5 at the row's ends, volumes 4, 2, 4), integer data and Δt = 1,
    // so the identity holds bitwise.
    #[test]
    fn graded_row_conserves_the_volume_weighted_total() {
        let sweep = Sweep { time_step: 1.0, cell_first: position([1, 2, 0]) };
        let state = [1.0, 2.0, 4.0];
        let swept = along_x(&Graded, sweep, &[0.0, 2.0, 6.0, 8.0], &state);
        let weighted = |values: &[f64]| -> f64 {
            let volumes = [4.0, 2.0, 4.0];
            let products: Vec<f64> =
                values.iter().zip(volumes).map(|(value, volume)| value * volume).collect();
            sum_compensated(&products)
        };
        let change = weighted(&swept) - weighted(&state);
        assert_eq!(change.to_bits(), (-(5.0_f64 * 8.0 - 2.0 * 0.0)).to_bits());
    }

    // Goal: conservation across rows. Two neighbouring rows share the flux row between them, so
    // each column's total changes by exactly `-(Δt/Δy) (F_top - F_bottom)`. Integer data and
    // Δt/Δy = 0.25, so the identity holds bitwise.
    #[test]
    fn rows_sharing_a_flux_row_conserve_each_column() {
        let coordinates = Cartesian::new([1.0, 4.0, 1.0]);
        let (bottom, shared, top) = ([2.0, 7.0, 1.0], [8.0, 2.0, 8.0], [1.0, 8.0, 2.0]);
        let (state_lower, state_upper) = ([3.0, 1.0, 4.0], [1.0, 5.0, 9.0]);
        let (mut lower, mut upper) = (state_lower, state_upper);
        let sweep_lower = Sweep { time_step: 1.0, cell_first: position([0, 0, 0]) };
        let sweep_upper = Sweep { time_step: 1.0, cell_first: position([0, 1, 0]) };
        let fluxes_lower = FaceFluxes::across_rows(Direction::AlongY, &bottom, &shared);
        let fluxes_upper = FaceFluxes::across_rows(Direction::AlongY, &shared, &top);
        update_row(&coordinates, sweep_lower, fluxes_lower, &mut lower);
        update_row(&coordinates, sweep_upper, fluxes_upper, &mut upper);
        let after = lower.iter().zip(&upper);
        let before = state_lower.iter().zip(&state_upper);
        let boundary = bottom.iter().zip(&top);
        for (column, ((cells_after, cells_before), faces)) in
            after.zip(before).zip(boundary).enumerate()
        {
            let change = (cells_after.0 + cells_after.1) - (cells_before.0 + cells_before.1);
            let expected = -0.25 * (faces.1 - faces.0);
            assert_eq!(change.to_bits(), expected.to_bits(), "column {column}");
        }
    }

    // Goal: free-stream preservation. With Cartesian coordinates a uniform flux leaves every cell
    // bitwise unchanged, along the row and across rows, which is what makes a 1D problem
    // embedded in 3D give the 1D bits (ADR-0042, point 4). Method: inexact spacings and time
    // step on a row with a huge value; then a row with exact spacing and time step (Δt/Δx = 0.5)
    // and one interior face flux raised by 1, which must change exactly the two cells beside it,
    // so a kernel that does nothing fails.
    #[test]
    fn uniform_flux_leaves_the_row_unchanged() {
        let coordinates = Cartesian::new([0.1, 0.3, 0.7]);
        let state = [0.1, -2.5, 1.0e300];
        let swept_x = along_x(&coordinates, from_origin(0.09), &[7.25; 4], &state);
        assert_eq!(bits(&swept_x), bits(&state));
        for direction in [Direction::AlongY, Direction::AlongZ] {
            let mut row = state;
            let fluxes = FaceFluxes::across_rows(direction, &[7.25; 3], &[7.25; 3]);
            update_row(&coordinates, from_origin(0.09), fluxes, &mut row);
            assert_eq!(bits(&row), bits(&state), "swept along {direction:?}");
        }
        // Δt/Δx = 0.5: the face between the first two cells carries 1 more.
        let exact = Cartesian::new([0.5, 1.0, 1.0]);
        let raised =
            along_x(&exact, from_origin(0.25), &[7.25, 8.25, 7.25, 7.25], &[0.5, -2.5, 4.0]);
        assert_eq!(bits(&raised), bits(&[0.0, -2.0, 4.0]));
    }

    // Goal: with Cartesian coordinates the row update gives exactly the bits of the 1D form
    // `u − (Δt/Δxₐ) (F_high − F_low)` along x, y and z, each direction with its own spacing.
    // Method: a row of 1000 cells of pseudo-random data from a fixed sequence, inexact spacings
    // that differ per direction, and the 1D form with Δt/Δxₐ for each direction; the flux rows
    // across rows are the faces along the row without the last and without the first.
    #[test]
    fn cartesian_row_update_is_the_one_dimensional_form_along_each_direction() {
        let spacing = [0.7, 0.3, 0.1];
        let coordinates = Cartesian::new(spacing);
        let time_step = 0.045;
        let state = sequence(1, 1000);
        let flux = sequence(2, 1001);
        for (direction, spacing_normal) in Direction::ALL.into_iter().zip(spacing) {
            let ratio = time_step / spacing_normal;
            let cells = state.iter().zip(flux.array_windows::<2>());
            let one_dimensional: Vec<f64> =
                cells.map(|(value, &[low, high])| value - ratio * (high - low)).collect();
            let fluxes = match direction {
                Direction::AlongX => FaceFluxes::along_row(&flux),
                Direction::AlongY | Direction::AlongZ => {
                    FaceFluxes::across_rows(direction, &flux[..1000], &flux[1..])
                }
            };
            let mut row = state.clone();
            update_row(&coordinates, from_origin(time_step), fluxes, &mut row);
            assert_eq!(bits(&row), bits(&one_dimensional), "swept along {direction:?}");
        }
    }

    // Goal: the Cartesian row update rounds exactly as the 1D form `u − (Δt/Δx) (F_high −
    // F_low)` (ADR-0042, point 4), in that order of operations. Method: data that are not
    // exactly representable, with Δx = 0.7, whose `Δt/Δx` and `Δt (1/Δx)` round differently,
    // compared bit for bit with the 1D form. The data have teeth: the five other orders listed
    // in `others`, and the form with `A = Δy Δz` and `V = Δx Δy Δz`, each round differently in
    // at least one cell. Not every order does: `Δt F_h / V − Δt F_l / V` gives the 1D bits here.
    #[test]
    fn cartesian_row_update_is_the_one_dimensional_form() {
        let (spacing_x, spacing_y, spacing_z) = (0.7, 0.3, 0.1);
        let coordinates = Cartesian::new([spacing_x, spacing_y, spacing_z]);
        let time_step = 0.045;
        let state = [0.25, 0.48, 0.59, 0.88, 0.48, 0.84];
        let flux = [-0.94, -0.07, 0.89, 0.3, 0.8, -0.77, -0.06];
        let swept = along_x(&coordinates, from_origin(time_step), &flux, &state);
        let ratio = time_step / spacing_x;
        let (area, volume) = (spacing_y * spacing_z, spacing_x * spacing_y * spacing_z);
        let order = |update: CellUpdate<'_>| -> Vec<f64> {
            let cells = state.iter().zip(flux.array_windows::<2>());
            cells.map(|(value, &[low, high])| value - update(low, high)).collect()
        };
        let one_dimensional = order(&|low, high| ratio * (high - low));
        assert_eq!(bits(&swept), bits(&one_dimensional));
        let others: [(&str, CellUpdate<'_>); 6] = [
            ("Δt (F_h − F_l) / V", &|low, high| (time_step * (high - low)) / spacing_x),
            ("r F_h − r F_l", &|low, high| ratio * high - ratio * low),
            ("(Δt (1/V)) d", &|low, high| (time_step * (1.0 / spacing_x)) * (high - low)),
            ("Δt ((1/V) d)", &|low, high| time_step * ((1.0 / spacing_x) * (high - low))),
            ("Δt (d / V)", &|low, high| time_step * ((high - low) / spacing_x)),
            ("A = Δy Δz", &|low, high| (time_step / volume) * (area * high - area * low)),
        ];
        for (name, update) in others {
            assert_ne!(bits(&order(update)), bits(&one_dimensional), "the data tell apart {name}");
        }
    }

    // Goal: a source is added with its sign, by each cell's own Δt/V and the spacing of its own
    // direction. Method: by hand, in powers of two: Cartesian with Δt/Δx = 0.5, 1 and 0.125, then
    // `Graded` from x = 1, whose volumes are 4, 2 and 4 at Δt = 1.
    #[test]
    fn a_source_row_matches_hand_computed_values() {
        let coordinates = Cartesian::new([0.5, 0.25, 2.0]);
        let (state, source) = ([1.0, 2.0, 4.0], [2.0, -4.0, 8.0]);
        let expected = [[2.0, 0.0, 8.0], [3.0, -2.0, 12.0], [1.25, 1.5, 5.0]];
        for (direction, values) in Direction::ALL.into_iter().zip(expected) {
            let mut row = state;
            let sourced = SourceRow::new(direction, &source);
            add_source_row(&coordinates, from_origin(0.25), sourced, &mut row);
            assert_eq!(bits(&row), bits(&values), "along {direction:?}");
        }
        let sweep = Sweep { time_step: 1.0, cell_first: position([1, 2, 0]) };
        let mut graded = state;
        add_source_row(&Graded, sweep, SourceRow::new(Direction::AlongX, &source), &mut graded);
        assert_eq!(bits(&graded), bits(&[1.5, 0.0, 6.0]), "each cell's own volume");
    }

    // Goal: a source that equals the flux difference undoes the update of a state of zero to the
    // bit, which is what a scheme that is balanced at rest needs. Method: 1001 pseudo-random fluxes
    // and inexact spacings, along x, y and z; the update alone moves the state.
    #[test]
    fn a_source_equal_to_the_flux_difference_balances_it_bitwise() {
        let coordinates = Cartesian::new([0.7, 0.3, 0.1]);
        let flux = sequence(3, 1001);
        let source: Vec<f64> = flux.array_windows::<2>().map(|&[low, high]| high - low).collect();
        for direction in Direction::ALL {
            let fluxes = match direction {
                Direction::AlongX => FaceFluxes::along_row(&flux),
                Direction::AlongY | Direction::AlongZ => {
                    FaceFluxes::across_rows(direction, &flux[..1000], &flux[1..])
                }
            };
            let mut row = vec![0.0; 1000];
            update_row(&coordinates, from_origin(0.045), fluxes, &mut row);
            assert!(row.iter().any(|value| value.abs() > 0.0), "the fluxes move the state");
            let sourced = SourceRow::new(direction, &source);
            add_source_row(&coordinates, from_origin(0.045), sourced, &mut row);
            assert_eq!(bits(&row), bits(&[0.0; 1000]), "{direction:?}");
        }
    }

    // Goal: a source that is not finite is refused before the update, in every build.
    #[test]
    #[should_panic(expected = "the source must be finite")]
    fn a_source_that_is_not_finite_is_rejected() {
        let source = SourceRow::new(Direction::AlongX, &[0.0, f64::NAN]);
        unreachable!("SourceRow::new must panic, not return {source:?}");
    }

    // Goal: an empty source row, which would change no cell, is refused.
    #[test]
    #[should_panic(expected = "a row has at least one cell, so one source")]
    fn an_empty_source_row_is_rejected() {
        let source = SourceRow::new(Direction::AlongX, &[]);
        unreachable!("SourceRow::new must panic, not return {source:?}");
    }

    // Goal: a source for another number of cells than the row holds is refused before the loop.
    #[test]
    #[should_panic(expected = "one source value for each cell")]
    fn source_row_length_is_asserted() {
        let mut row = [1.0];
        let source = SourceRow::new(Direction::AlongX, &[0.0, 0.0]);
        add_source_row(&Cartesian::new([1.0; 3]), from_origin(0.5), source, &mut row);
        unreachable!("add_source_row must panic, not leave {row:?}");
    }

    // Goal: a source whose change overflows the state stops at the row's assertion.
    #[test]
    #[should_panic(expected = "updated state must be finite")]
    fn a_source_that_overflows_the_state_is_rejected() {
        let mut row = [f64::MAX];
        let source = SourceRow::new(Direction::AlongX, &[f64::MAX]);
        add_source_row(&Cartesian::new([1.0; 3]), from_origin(1.0), source, &mut row);
        unreachable!("add_source_row must panic, not leave {row:?}");
    }

    // Goal: a time step that underflows to zero over a huge volume, which would drop the source, is
    // refused. The check is a per-cell `debug_assert!`, off without debug assertions (ADR-0004);
    // there the assertion of the folded flag, which always runs, fires instead.
    #[test]
    #[cfg_attr(debug_assertions, should_panic(expected = "Δt/V must be positive"))]
    #[cfg_attr(
        not(debug_assertions),
        should_panic(expected = "a cell failed the coordinates' checks on its volume")
    )]
    fn an_underflowing_time_step_drops_no_source() {
        let mut row = [1.0];
        let source = SourceRow::new(Direction::AlongX, &[1.0]);
        let coordinates = Cartesian::new([1.0e300, 1.0, 1.0]);
        add_source_row(&coordinates, from_origin(1.0e-300), source, &mut row);
        unreachable!("add_source_row must panic, not leave {row:?}");
    }

    // Goal: a flux row too short to hold a face on each side of a cell is refused.
    #[test]
    #[should_panic(expected = "a row of at least one cell has at least two faces")]
    fn a_flux_row_of_one_face_is_rejected() {
        let fluxes = FaceFluxes::along_row(&[1.0]);
        unreachable!("FaceFluxes::along_row must panic, not return {fluxes:?}");
    }

    // Goal: flux rows of different lengths across rows are refused before the update.
    #[test]
    #[should_panic(expected = "each cell has a low and a high face")]
    fn flux_rows_of_different_lengths_are_rejected() {
        let fluxes = FaceFluxes::across_rows(Direction::AlongY, &[1.0, 2.0], &[1.0]);
        unreachable!("FaceFluxes::across_rows must panic, not return {fluxes:?}");
    }

    // Goal: empty flux rows across rows, which would update no cell, are refused.
    #[test]
    #[should_panic(expected = "a row has at least one cell, so one face on each side")]
    fn empty_flux_rows_are_rejected() {
        let fluxes = FaceFluxes::across_rows(Direction::AlongZ, &[], &[]);
        unreachable!("FaceFluxes::across_rows must panic, not return {fluxes:?}");
    }

    // Goal: flux rows between rows cannot be applied along x, where the faces lie within the
    // row: the layout of the fluxes and the sweep direction always agree.
    #[test]
    #[should_panic(expected = "a sweep across rows is along y or z")]
    fn rows_of_x_faces_across_rows_are_rejected() {
        let fluxes = FaceFluxes::across_rows(Direction::AlongX, &[1.0], &[2.0]);
        unreachable!("FaceFluxes::across_rows must panic, not return {fluxes:?}");
    }

    // Goal: fluxes for another number of cells than the row holds are refused before the loop.
    #[test]
    #[should_panic(expected = "one flux per face: a low face for each cell")]
    fn row_flux_length_is_asserted() {
        let swept = along_x(&Cartesian::new([1.0; 3]), from_origin(0.5), &[0.0, 0.0, 0.0], &[1.0]);
        unreachable!("update_row must panic, not return {swept:?}");
    }

    // Goal: a zero time step is a programmer error, not a silent no-op.
    #[test]
    #[should_panic(expected = "time step must be positive")]
    fn row_zero_time_step_is_rejected() {
        let swept = along_x(&Cartesian::new([1.0; 3]), from_origin(0.0), &[0.0, 0.0], &[1.0]);
        unreachable!("update_row must panic, not return {swept:?}");
    }

    // Goal: an infinite time step is rejected at the call.
    #[test]
    #[should_panic(expected = "time step must be finite")]
    fn row_infinite_time_step_is_rejected() {
        let sweep = from_origin(f64::INFINITY);
        let swept = along_x(&Cartesian::new([1.0; 3]), sweep, &[0.0, 0.0], &[1.0]);
        unreachable!("update_row must panic, not return {swept:?}");
    }

    // Goal: a row whose positions would run past u32 is refused before the loop computes them.
    #[test]
    #[should_panic(expected = "the row's positions fit in u32")]
    fn a_row_past_u32_is_rejected() {
        let sweep = Sweep { time_step: 0.5, cell_first: position([u32::MAX, 0, 0]) };
        let swept = along_x(&Cartesian::new([1.0; 3]), sweep, &[0.0, 0.0], &[1.0]);
        unreachable!("update_row must panic, not return {swept:?}");
    }

    // Goal: a sweep across rows whose high faces would lie past u32 along y is refused before
    // the loop steps to them.
    #[test]
    #[should_panic(expected = "the row's high faces fit in u32")]
    fn a_row_whose_high_faces_pass_u32_is_rejected() {
        let mut row = [1.0];
        let sweep = Sweep { time_step: 0.5, cell_first: position([0, u32::MAX, 0]) };
        let fluxes = FaceFluxes::across_rows(Direction::AlongY, &[0.0], &[0.0]);
        // `Given` keeps the default `flux_change`, which reads the area of each cell's high face
        // at the next position along y: without the check before the loop, `CellPosition::next`
        // would fail there instead, with a message that does not name the row.
        update_row(&Given { area: 1.0, volume: 1.0 }, sweep, fluxes, &mut row);
        unreachable!("update_row must panic, not leave {row:?}");
    }

    // Goal: coordinates that give a face no area are refused; NaN fails the comparison too.
    #[test]
    #[should_panic(expected = "a face area must be positive")]
    fn a_face_without_area_is_rejected() {
        let coordinates = Given { area: f64::NAN, volume: 1.0 };
        let swept = along_x(&coordinates, from_origin(0.5), &[0.0, 0.0], &[1.0]);
        unreachable!("update_row must panic, not return {swept:?}");
    }

    // Goal: coordinates that give a cell no volume, which the update divides by, are refused.
    #[test]
    #[should_panic(expected = "a cell volume must be positive")]
    fn a_cell_without_volume_is_rejected() {
        let coordinates = Given { area: 1.0, volume: 0.0 };
        let swept = along_x(&coordinates, from_origin(0.5), &[0.0, 0.0], &[1.0]);
        unreachable!("update_row must panic, not return {swept:?}");
    }

    // Goal: an infinite face area is refused before it multiplies a flux.
    // The check is a per-cell `debug_assert!`, off without debug assertions (ADR-0004); there the
    // update's assertion of the folded flag, which always runs, fires instead.
    #[test]
    #[cfg_attr(debug_assertions, should_panic(expected = "a face area must be finite"))]
    #[cfg_attr(
        not(debug_assertions),
        should_panic(expected = "a cell failed the coordinates' checks")
    )]
    fn an_infinite_face_area_is_rejected() {
        let coordinates = Given { area: f64::INFINITY, volume: 1.0 };
        let swept = along_x(&coordinates, from_origin(0.5), &[0.0, 0.0], &[1.0]);
        unreachable!("update_row must panic, not return {swept:?}");
    }

    // Goal: in the default `flux_change`, a time step that underflows to zero over a huge volume,
    // which would make the sweep a silent no-op, is refused. `Given` keeps the default.
    // The check is a per-cell `debug_assert!`, off without debug assertions (ADR-0004); there the
    // update's assertion of the folded flag, which always runs, fires instead.
    #[test]
    #[cfg_attr(debug_assertions, should_panic(expected = "Δt/V must be positive"))]
    #[cfg_attr(
        not(debug_assertions),
        should_panic(expected = "a cell failed the coordinates' checks")
    )]
    fn an_underflowing_time_step_over_volume_is_rejected() {
        let coordinates = Given { area: 1.0, volume: 1.0e300 };
        let swept = along_x(&coordinates, from_origin(1.0e-300), &[0.0, 0.0], &[1.0]);
        unreachable!("update_row must panic, not return {swept:?}");
    }

    // Goal: in the default `flux_change`, a time step that overflows when divided by a tiny
    // volume is refused, not turned into infinite states.
    // The check is a per-cell `debug_assert!`, off without debug assertions (ADR-0004); there the
    // update's assertion of the folded flag, which always runs, fires instead.
    #[test]
    #[cfg_attr(debug_assertions, should_panic(expected = "Δt/V must be finite"))]
    #[cfg_attr(
        not(debug_assertions),
        should_panic(expected = "a cell failed the coordinates' checks")
    )]
    fn an_overflowing_time_step_over_volume_is_rejected() {
        let coordinates = Given { area: 1.0, volume: 1.0e-300 };
        let swept = along_x(&coordinates, from_origin(1.0e10), &[0.0, 0.0], &[1.0]);
        unreachable!("update_row must panic, not return {swept:?}");
    }

    // Goal: as `an_underflowing_time_step_over_volume_is_rejected`, in Cartesian's own
    // `flux_change`: Δt/Δx that underflows to zero is refused.
    // The check is a per-cell `debug_assert!`, off without debug assertions (ADR-0004); there the
    // update's assertion of the folded flag, which always runs, fires instead.
    #[test]
    #[cfg_attr(debug_assertions, should_panic(expected = "Δt/Δx must be positive"))]
    #[cfg_attr(
        not(debug_assertions),
        should_panic(expected = "a cell failed the coordinates' checks")
    )]
    fn an_underflowing_cartesian_time_step_over_spacing_is_rejected() {
        let coordinates = Cartesian::new([1.0e300, 1.0, 1.0]);
        let swept = along_x(&coordinates, from_origin(1.0e-300), &[0.0, 0.0], &[1.0]);
        unreachable!("update_row must panic, not return {swept:?}");
    }

    // Goal: as `an_overflowing_time_step_over_volume_is_rejected`, in Cartesian's own
    // `flux_change`: Δt/Δx that overflows is refused.
    // The check is a per-cell `debug_assert!`, off without debug assertions (ADR-0004); there the
    // update's assertion of the folded flag, which always runs, fires instead.
    #[test]
    #[cfg_attr(debug_assertions, should_panic(expected = "Δt/Δx must be finite"))]
    #[cfg_attr(
        not(debug_assertions),
        should_panic(expected = "a cell failed the coordinates' checks")
    )]
    fn an_overflowing_cartesian_time_step_over_spacing_is_rejected() {
        let coordinates = Cartesian::new([1.0e-300, 1.0, 1.0]);
        let swept = along_x(&coordinates, from_origin(1.0e10), &[0.0, 0.0], &[1.0]);
        unreachable!("update_row must panic, not return {swept:?}");
    }

    // Goal: the per-row backstop on the fluxes. A NaN flux fails when the update takes it in,
    // before the loop reads it, not three kernels later: the update's side of the pair with the
    // Riemann solver's check on its flux (ADR-0004).
    #[test]
    #[should_panic(expected = "the face fluxes must be finite")]
    fn row_nan_flux_trips_the_backstop() {
        let flux = [0.0, f64::NAN, 0.0];
        let swept = along_x(&Cartesian::new([1.0; 3]), from_origin(0.5), &flux, &[1.0, 2.0]);
        unreachable!("update_row must panic, not return {swept:?}");
    }

    // Goal: the check on the fluxes reads the low faces: an infinite flux at the row's first
    // face, which is only a low face, is refused.
    #[test]
    #[should_panic(expected = "the face fluxes must be finite")]
    fn an_infinite_first_face_flux_is_rejected() {
        let flux = [f64::INFINITY, 0.0, 0.0];
        let swept = along_x(&Cartesian::new([1.0; 3]), from_origin(0.5), &flux, &[1.0, 2.0]);
        unreachable!("update_row must panic, not return {swept:?}");
    }

    // Goal: the check on the fluxes reads the high faces: an infinite flux at the row's last
    // face, which is only a high face, is refused.
    #[test]
    #[should_panic(expected = "the face fluxes must be finite")]
    fn an_infinite_last_face_flux_is_rejected() {
        let flux = [0.0, 0.0, f64::NEG_INFINITY];
        let swept = along_x(&Cartesian::new([1.0; 3]), from_origin(0.5), &flux, &[1.0, 2.0]);
        unreachable!("update_row must panic, not return {swept:?}");
    }

    // Goal: the same check across rows reads the low faces.
    #[test]
    #[should_panic(expected = "the face fluxes must be finite: a low face is not")]
    fn a_nan_low_flux_across_rows_is_rejected() {
        let fluxes = FaceFluxes::across_rows(Direction::AlongY, &[0.0, f64::NAN], &[0.0, 0.0]);
        unreachable!("FaceFluxes::across_rows must panic, not return {fluxes:?}");
    }

    // Goal: the same check across rows reads the high faces.
    #[test]
    #[should_panic(expected = "the face fluxes must be finite: a high face is not")]
    fn an_infinite_high_flux_across_rows_is_rejected() {
        let fluxes = FaceFluxes::across_rows(Direction::AlongZ, &[0.0, 0.0], &[f64::INFINITY, 0.0]);
        unreachable!("FaceFluxes::across_rows must panic, not return {fluxes:?}");
    }

    // Goal: the per-row backstop. Finite fluxes whose change overflows the state fail in this
    // kernel, not three kernels later: the cell at −MAX changes by −½ MAX, to −∞.
    #[test]
    #[should_panic(expected = "updated state must be finite")]
    fn row_overflow_trips_the_backstop() {
        let flux = [-f64::MAX, 0.0];
        let swept = along_x(&Cartesian::new([1.0; 3]), from_origin(0.5), &flux, &[-f64::MAX]);
        unreachable!("update_row must panic, not return {swept:?}");
    }

    /// Cartesian coordinates whose flag is cleared in the cell at position `failing` along x:
    /// a stand-in for coordinates that fail their checks there, which the `debug_assert!`s of
    /// a real `flux_change` would stop first in the builds that tests run in.
    struct FailsAt {
        cartesian: Cartesian,
        failing: u32,
    }

    impl Coordinates for FailsAt {
        fn face_area(&self, direction: Direction, cell: CellPosition) -> f64 {
            self.cartesian.face_area(direction, cell)
        }

        fn cell_volume(&self, direction: Direction, cell: CellPosition) -> f64 {
            self.cartesian.cell_volume(direction, cell)
        }

        fn flux_change(
            &self,
            direction: Direction,
            cell: CellPosition,
            fluxes: CellFluxes,
        ) -> CheckedChange {
            let change = self.cartesian.flux_change(direction, cell, fluxes);
            let here = cell.along_x.value() == self.failing;
            CheckedChange { change: change.change, checks_pass: change.checks_pass && !here }
        }
    }

    // Goal: a cell whose coordinates fail their checks stops the row at the update's assertion
    // of the folded flag, in every build (ADR-20261215-1518), wherever the cell lies in the
    // row: the first, a middle and the last of three.
    #[test]
    fn a_cell_that_fails_its_checks_stops_the_row() {
        for failing in [0, 1, 2] {
            let coordinates = FailsAt { cartesian: Cartesian::new([1.0; 3]), failing };
            let result = catch_unwind(|| {
                along_x(&coordinates, from_origin(0.5), &[0.0; 4], &[1.0, 2.0, 3.0])
            });
            let payload = result.expect_err("a false flag must stop the row");
            let message = payload.downcast_ref::<String>().map_or("", String::as_str);
            let expected = "a cell failed the coordinates' checks";
            assert!(message.contains(expected), "cell {failing}: {message}");
        }
    }

    // Goal: cells that pass their checks update as Cartesian's coordinates do, bit for bit: the
    // stand-in that fails nowhere in the row gives Cartesian's bits.
    #[test]
    fn cells_that_pass_their_checks_update_as_cartesian_does() {
        let cartesian = Cartesian::new([0.1, 0.3, 0.7]);
        let flux = sequence(7, 9);
        let state = sequence(11, 8);
        let passing = FailsAt { cartesian, failing: u32::MAX };
        let expected = along_x(&cartesian, from_origin(0.03), &flux, &state);
        let flagged = along_x(&passing, from_origin(0.03), &flux, &state);
        assert_eq!(bits(&flagged), bits(&expected), "passing flags give Cartesian's bits");
    }

    // Goal: the row furthest along x whose positions fit in u32 is updated: its last cell is at
    // position u32::MAX − 1, whose high face is at u32::MAX. Method: two cells whose fluxes
    // differ by 1, with Δt = 0.5 and Δx = 1, so each loses 0.5.
    #[test]
    fn a_row_that_ends_at_the_last_position_is_updated() {
        let sweep = Sweep { time_step: 0.5, cell_first: position([u32::MAX - 2, 0, 0]) };
        let swept = along_x(&Cartesian::new([1.0; 3]), sweep, &[0.0, 1.0, 2.0], &[1.0, 3.0]);
        assert_eq!(bits(&swept), bits(&[0.5, 2.5]), "both cells lose half the flux difference");
    }

    // Goal: as `a_row_whose_high_faces_pass_u32_is_rejected`, for a sweep along z, whose high
    // faces are at the next position along z and not along another axis.
    #[test]
    #[should_panic(expected = "the row's high faces fit in u32")]
    fn a_row_whose_high_faces_pass_u32_along_z_is_rejected() {
        let mut row = [1.0];
        let sweep = Sweep { time_step: 0.5, cell_first: position([0, 0, u32::MAX]) };
        let fluxes = FaceFluxes::across_rows(Direction::AlongZ, &[0.0], &[0.0]);
        update_row(&Given { area: 1.0, volume: 1.0 }, sweep, fluxes, &mut row);
        unreachable!("update_row must panic, not leave {row:?}");
    }

    /// As [`FailsAt`], for the change that a source makes.
    struct SourceFailsAt {
        cartesian: Cartesian,
        failing: u32,
    }

    impl Coordinates for SourceFailsAt {
        fn face_area(&self, direction: Direction, cell: CellPosition) -> f64 {
            self.cartesian.face_area(direction, cell)
        }

        fn cell_volume(&self, direction: Direction, cell: CellPosition) -> f64 {
            self.cartesian.cell_volume(direction, cell)
        }

        fn source_change(
            &self,
            direction: Direction,
            cell: CellPosition,
            source: CellSource,
        ) -> CheckedChange {
            let change = self.cartesian.source_change(direction, cell, source);
            let here = cell.along_x.value() == self.failing;
            CheckedChange { change: change.change, checks_pass: change.checks_pass && !here }
        }
    }

    // Goal: as `a_cell_that_fails_its_checks_stops_the_row`, for a source: the assertion of the
    // folded flag stops the row, wherever in the row of three the cell lies. Where no cell of the
    // row fails, the source is added. Method: Δt/V = 0.5 and a source of 2 add 1 to each cell.
    #[test]
    fn a_cell_that_fails_its_checks_stops_the_source_row() {
        let sourced = |failing| {
            let coordinates = SourceFailsAt { cartesian: Cartesian::new([1.0; 3]), failing };
            catch_unwind(|| {
                let mut row = [1.0, 2.0, 3.0];
                let source = SourceRow::new(Direction::AlongX, &[2.0; 3]);
                add_source_row(&coordinates, from_origin(0.5), source, &mut row);
                row
            })
        };
        for failing in [0, 1, 2] {
            let payload = sourced(failing).expect_err("a false flag must stop the row");
            let message = payload.downcast_ref::<String>().map_or("", String::as_str);
            let expected = "a cell failed the coordinates' checks on its volume";
            assert!(message.contains(expected), "cell {failing}: {message}");
        }
        let row = sourced(3).expect("no cell of the row fails");
        assert_eq!(bits(&row), bits(&[2.0, 3.0, 4.0]), "the source is added to each cell");
    }

    // Goal: as `a_row_that_ends_at_the_last_position_is_updated`, for a source: the row furthest
    // along x whose end fits in u32 gets its source. Method: two cells, the last one at
    // position u32::MAX − 1, with Δt/V = 0.5, so each gains half its source.
    #[test]
    fn a_source_row_that_ends_at_the_last_position_is_updated() {
        let sweep = Sweep { time_step: 0.5, cell_first: position([u32::MAX - 2, 0, 0]) };
        let mut row = [1.0, 3.0];
        let source = SourceRow::new(Direction::AlongX, &[1.0, 2.0]);
        add_source_row(&Cartesian::new([1.0; 3]), sweep, source, &mut row);
        assert_eq!(bits(&row), bits(&[1.5, 4.0]), "both cells gain half their source");
    }
}
