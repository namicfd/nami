//! The conservative update, and the template for every pencil kernel (ADR-0003).
//!
//! Copy this shape when you write a kernel:
//!
//! 1. a free function over slices and primitives, without `self`;
//! 2. lengths and arguments asserted before the loop, which also lets the compiler drop the bounds
//!    checks;
//! 3. a branch-free loop over `array_windows` or `chunks_exact`, with no raw indexing;
//! 4. a per-pencil backstop after the loop: every value written is finite (ADR-0004).
//!
//! The tests show the matching pattern: exact expected bits, a check that the solution *moved*
//! correctly, the conservation identity, and one test per assertion (the negative space).
//!
//! [`update_row`] is the update of the 3D data model: one row of a block (ADR-0043), one sweep
//! direction at a time, in the area/volume form of [`Coordinates`] (ADR-0035). It updates the row
//! in place, so the sweeps along x, y and z add their flux differences to the same state, and a
//! sweep whose fluxes are uniform leaves it bitwise unchanged.

use crate::coordinates::Coordinates;
use crate::reduce::all_finite;
use crate::system::Direction;

/// One sweep of [`update_row`]: the direction of the faces whose fluxes it applies, and the time
/// step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sweep {
    /// The direction of the face normals: x for the faces within a row, y or z for the faces
    /// between neighbouring rows.
    pub direction: Direction,
    /// The time step `Δt` that the fluxes act over: positive and finite.
    pub time_step: f64,
}

/// The fluxes at the two faces of each cell of a row, normal to the sweep: one value per cell on
/// each side.
#[derive(Clone, Copy, Debug)]
pub struct FaceFluxes<'a> {
    /// The flux at each cell's face on the side of lower i, j or k.
    low: &'a [f64],
    /// The flux at each cell's face on the side of higher i, j or k.
    high: &'a [f64],
}

impl<'a> FaceFluxes<'a> {
    /// The faces of a sweep along the row, from `flux`, which holds one value per face.
    ///
    /// A row of n cells has n + 1 faces along x. Each interior face is the high face of one cell
    /// and the low face of the next, read from the same value, so the fluxes telescope and the
    /// update is conservative.
    #[must_use]
    pub fn along_row(flux: &'a [f64]) -> Self {
        assert!(flux.len() >= 2, "a row of at least one cell has at least two faces");
        let (_, high) = flux.split_first().expect("a row has a first face");
        let (_, low) = flux.split_last().expect("a row has a last face");
        assert_eq!(low.len(), high.len(), "each cell has a low and a high face");
        Self { low, high }
    }

    /// The faces of a sweep across rows, along y or z: `low` holds the fluxes at the faces of
    /// lower j or k, `high` those at the faces of higher j or k, one value per cell of the row.
    ///
    /// For conservation the caller passes the same flux row as `high` for one row and as `low`
    /// for its neighbour.
    #[must_use]
    pub fn across_rows(low: &'a [f64], high: &'a [f64]) -> Self {
        assert!(!low.is_empty(), "a row has at least one cell, so one face on each side");
        assert_eq!(low.len(), high.len(), "each cell has a low and a high face");
        Self { low, high }
    }
}

/// Applies the conservative update `ū ← ū − (Δt/V) (A_high F_high − A_low F_low)` to one row,
/// in place, for one sweep direction.
///
/// `state` holds the cells of the row that the sweep updates, and `fluxes` one face flux on each
/// side of each of them. `A` and `V` come from `coordinates`, per unit of the cells'
/// cross-section, with one area for every face normal to the sweep (`A_high = A_low`), so that
/// Cartesian coordinates give exactly `ū − (Δt/Δxₐ) (F_high − F_low)` (`crate::coordinates`). Each
/// flux is shared by the two cells beside its face, so the total of the row changes only by the
/// fluxes at its two ends: discrete conservation holds to round-off (`TIGER_STYLE.md`, Conservation
/// and form).
pub fn update_row<C: Coordinates>(
    coordinates: &C,
    sweep: Sweep,
    fluxes: FaceFluxes<'_>,
    state: &mut [f64],
) {
    // `FaceFluxes` holds as many high faces as low ones.
    assert_eq!(fluxes.low.len(), state.len(), "one flux per face: a low face for each cell");
    assert!(sweep.time_step > 0.0, "time step must be positive");
    assert!(sweep.time_step.is_finite(), "time step must be finite");
    assert!(coordinates.face_area(sweep.direction) > 0.0, "a face area must be positive");
    assert!(coordinates.cell_volume(sweep.direction) > 0.0, "a cell volume must be positive");
    let area = coordinates.face_area(sweep.direction);
    let volume = coordinates.cell_volume(sweep.direction);
    assert!(area.is_finite(), "a face area must be finite: {sweep:?}");
    assert!(volume.is_finite(), "a cell volume must be finite: {sweep:?}");
    let time_step_over_volume = sweep.time_step / volume;
    assert!(time_step_over_volume.is_finite(), "Δt/V must be finite: {sweep:?}, V = {volume}");

    let cells = state.iter_mut().zip(fluxes.low).zip(fluxes.high);
    for ((cell, &flux_low), &flux_high) in cells {
        *cell -= time_step_over_volume * (area * flux_high - area * flux_low);
    }

    assert!(all_finite(state), "updated state must be finite; NaN is always a bug (ADR-0005)");
}

/// Applies the conservative update `u_next = u - (dt/dx) (F_right - F_left)` to one pencil.
///
/// `flux` holds one value per face, so it is one longer than `state`. Each face flux is used by
/// both of its neighbouring cells, so the total of `state_next` differs from the total of `state`
/// only by the two boundary fluxes: discrete conservation holds to round-off
/// (`TIGER_STYLE.md`, Conservation and form).
pub fn update_pencil(state: &[f64], flux: &[f64], dt_over_dx: f64, state_next: &mut [f64]) {
    assert_eq!(flux.len(), state.len() + 1, "one flux per face");
    assert_eq!(state_next.len(), state.len(), "state buffers must match");
    assert!(dt_over_dx > 0.0, "time step must be positive");
    assert!(dt_over_dx.is_finite(), "time step must be finite");

    let cells = state_next.iter_mut().zip(state).zip(flux.array_windows::<2>());
    for ((next, &current), &[flux_left, flux_right]) in cells {
        *next = current - dt_over_dx * (flux_right - flux_left);
    }

    assert!(all_finite(state_next), "updated state must be finite; NaN is always a bug (ADR-0005)");
}

#[cfg(test)]
mod tests {
    use super::{FaceFluxes, Sweep, update_pencil, update_row};
    use crate::coordinates::{Cartesian, Coordinates};
    use crate::reduce::sum_compensated;
    use crate::system::Direction;

    fn bits(values: &[f64]) -> Vec<u64> {
        values.iter().map(|value| value.to_bits()).collect()
    }

    /// Coordinates whose area and volume a test sets, to reach the update's own checks on them:
    /// `Cartesian::new` already refuses such values.
    #[derive(Debug)]
    struct Given {
        area: f64,
        volume: f64,
    }

    impl Coordinates for Given {
        fn face_area(&self, _direction: Direction) -> f64 {
            self.area
        }

        fn cell_volume(&self, _direction: Direction) -> f64 {
            self.volume
        }
    }

    /// Runs one sweep of `update_row` along x on a copy of `state` and returns the result.
    fn along_x(
        coordinates: &impl Coordinates,
        time_step: f64,
        flux: &[f64],
        state: &[f64],
    ) -> Vec<f64> {
        let mut row = state.to_vec();
        let sweep = Sweep { direction: Direction::AlongX, time_step };
        update_row(coordinates, sweep, FaceFluxes::along_row(flux), &mut row);
        row
    }

    // Goal: the row update matches hand-computed values bit for bit, and each direction uses
    // its own spacing. Method: one row and one time step, swept along x, y and z of a block whose
    // spacings differ; small integers and powers of two, so every operation is exact.
    #[test]
    fn row_update_matches_hand_computed_values() {
        let coordinates = Cartesian::new([0.5, 0.25, 2.0]);
        let state = [1.0, 2.0, 4.0];
        let flux = [0.0, 2.0, 6.0, 8.0];
        // Δt/Δx = 0.5.
        let swept_x = along_x(&coordinates, 0.25, &flux, &state);
        assert_eq!(bits(&swept_x), bits(&[0.0, 0.0, 3.0]));
        // The same fluxes as the faces between rows: Δt/Δy = 1 and Δt/Δz = 0.125.
        let (low, high) = ([0.0, 2.0, 6.0], [2.0, 6.0, 8.0]);
        let expected =
            [(Direction::AlongY, [-1.0, -2.0, 2.0]), (Direction::AlongZ, [0.75, 1.5, 3.75])];
        for (direction, values) in expected {
            let mut row = state;
            let sweep = Sweep { direction, time_step: 0.25 };
            update_row(&coordinates, sweep, FaceFluxes::across_rows(&low, &high), &mut row);
            assert_eq!(bits(&row), bits(&values), "swept along {direction:?}");
        }
    }

    // Goal: the solution moves correctly. A step advected with upwind fluxes at a Courant
    // number of exactly one moves by exactly one cell; a kernel that does nothing fails this.
    #[test]
    fn row_step_moves_one_cell_at_unit_courant_number() {
        let coordinates = Cartesian::new([0.25, 1.0, 1.0]);
        // Upwind flux for unit speed: the value of the cell to the left, with inflow 1.
        let swept = along_x(&coordinates, 0.25, &[1.0, 1.0, 1.0, 0.0, 0.0], &[1.0, 1.0, 0.0, 0.0]);
        assert_eq!(bits(&swept), bits(&[1.0, 1.0, 1.0, 0.0]));
    }

    // Goal: conservation. The interior fluxes telescope, so the total changes by exactly
    // `-(Δt/Δx) (F_last - F_first)`. The data are integers, so the identity holds bitwise.
    #[test]
    fn row_total_changes_only_by_the_boundary_fluxes() {
        let coordinates = Cartesian::new([4.0, 1.0, 1.0]);
        let state = [3.0, 1.0, 4.0, 1.0, 5.0];
        let swept = along_x(&coordinates, 1.0, &[2.0, 7.0, 1.0, 8.0, 2.0, 8.0], &state);
        let change = sum_compensated(&swept) - sum_compensated(&state);
        assert_eq!(change.to_bits(), (-0.25_f64 * (8.0 - 2.0)).to_bits());
    }

    // Goal: free-stream preservation. A uniform flux leaves every cell bitwise unchanged, along
    // the row and across rows, which is what makes a 1D problem embedded in 3D give the 1D bits
    // (ADR-0042, point 4).
    #[test]
    fn uniform_flux_leaves_the_row_unchanged() {
        let coordinates = Cartesian::new([0.1, 0.3, 0.7]);
        let state = [0.1, -2.5, 1.0e300];
        let swept_x = along_x(&coordinates, 0.09, &[7.25; 4], &state);
        assert_eq!(bits(&swept_x), bits(&state));
        for direction in [Direction::AlongY, Direction::AlongZ] {
            let mut row = state;
            let sweep = Sweep { direction, time_step: 0.09 };
            update_row(
                &coordinates,
                sweep,
                FaceFluxes::across_rows(&[7.25; 3], &[7.25; 3]),
                &mut row,
            );
            assert_eq!(bits(&row), bits(&state), "swept along {direction:?}");
        }
    }

    // Goal: the Cartesian row update rounds exactly as the 1D form `u − (Δt/Δx) (F_high −
    // F_low)` (ADR-0042, point 4). Method: data that are not exactly representable, compared bit
    // for bit with the 1D form, and a check that the data have teeth: the form with
    // `A = Δy Δz` and `V = Δx Δy Δz` rounds differently in the last cell.
    #[test]
    fn cartesian_row_update_is_the_one_dimensional_form() {
        let (spacing_x, spacing_y, spacing_z) = (0.1, 0.3, 0.7);
        let coordinates = Cartesian::new([spacing_x, spacing_y, spacing_z]);
        let time_step = 0.045;
        let state = [0.3, 0.7, 1.1, -0.2, 0.9, 0.05];
        let flux = [0.11, 0.37, -0.53, 0.29, 0.61, 0.43, -0.17];
        let swept = along_x(&coordinates, time_step, &flux, &state);
        let faces = flux.windows(2);
        let one_dimensional: Vec<f64> = state
            .iter()
            .zip(faces.clone())
            .map(|(value, face)| value - (time_step / spacing_x) * (face[1] - face[0]))
            .collect();
        assert_eq!(bits(&swept), bits(&one_dimensional));
        let (area, volume) = (spacing_y * spacing_z, spacing_x * spacing_y * spacing_z);
        let (value_last, face_last) = (state[5], [flux[5], flux[6]]);
        let full = value_last - (time_step / volume) * (area * face_last[1] - area * face_last[0]);
        assert_ne!(full.to_bits(), one_dimensional[5].to_bits(), "the data tell the forms apart");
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
        let fluxes = FaceFluxes::across_rows(&[1.0, 2.0], &[1.0]);
        unreachable!("FaceFluxes::across_rows must panic, not return {fluxes:?}");
    }

    // Goal: empty flux rows across rows, which would update no cell, are refused.
    #[test]
    #[should_panic(expected = "a row has at least one cell, so one face on each side")]
    fn empty_flux_rows_are_rejected() {
        let fluxes = FaceFluxes::across_rows(&[], &[]);
        unreachable!("FaceFluxes::across_rows must panic, not return {fluxes:?}");
    }

    // Goal: fluxes for another number of cells than the row holds are refused before the loop.
    #[test]
    #[should_panic(expected = "one flux per face: a low face for each cell")]
    fn row_flux_length_is_asserted() {
        let swept = along_x(&Cartesian::new([1.0; 3]), 0.5, &[0.0, 0.0, 0.0], &[1.0]);
        unreachable!("update_row must panic, not return {swept:?}");
    }

    // Goal: a zero time step is a programmer error, not a silent no-op.
    #[test]
    #[should_panic(expected = "time step must be positive")]
    fn row_zero_time_step_is_rejected() {
        let swept = along_x(&Cartesian::new([1.0; 3]), 0.0, &[0.0, 0.0], &[1.0]);
        unreachable!("update_row must panic, not return {swept:?}");
    }

    // Goal: an infinite time step is rejected at the call.
    #[test]
    #[should_panic(expected = "time step must be finite")]
    fn row_infinite_time_step_is_rejected() {
        let swept = along_x(&Cartesian::new([1.0; 3]), f64::INFINITY, &[0.0, 0.0], &[1.0]);
        unreachable!("update_row must panic, not return {swept:?}");
    }

    // Goal: coordinates that give a face no area are refused; NaN fails the comparison too.
    #[test]
    #[should_panic(expected = "a face area must be positive")]
    fn a_face_without_area_is_rejected() {
        let swept = along_x(&Given { area: f64::NAN, volume: 1.0 }, 0.5, &[0.0, 0.0], &[1.0]);
        unreachable!("update_row must panic, not return {swept:?}");
    }

    // Goal: coordinates that give a cell no volume, which the update divides by, are refused.
    #[test]
    #[should_panic(expected = "a cell volume must be positive")]
    fn a_cell_without_volume_is_rejected() {
        let swept = along_x(&Given { area: 1.0, volume: 0.0 }, 0.5, &[0.0, 0.0], &[1.0]);
        unreachable!("update_row must panic, not return {swept:?}");
    }

    // Goal: an infinite face area is refused before it multiplies a flux.
    #[test]
    #[should_panic(expected = "a face area must be finite")]
    fn an_infinite_face_area_is_rejected() {
        let swept = along_x(&Given { area: f64::INFINITY, volume: 1.0 }, 0.5, &[0.0, 0.0], &[1.0]);
        unreachable!("update_row must panic, not return {swept:?}");
    }

    // Goal: an infinite cell volume, which would turn every update into a silent no-op, is
    // refused.
    #[test]
    #[should_panic(expected = "a cell volume must be finite")]
    fn an_infinite_cell_volume_is_rejected() {
        let swept = along_x(&Given { area: 1.0, volume: f64::INFINITY }, 0.5, &[0.0, 0.0], &[1.0]);
        unreachable!("update_row must panic, not return {swept:?}");
    }

    // Goal: a time step that overflows when divided by a tiny volume is refused before the loop,
    // not turned into infinite states.
    #[test]
    #[should_panic(expected = "Δt/V must be finite")]
    fn an_overflowing_time_step_over_volume_is_rejected() {
        let swept = along_x(&Cartesian::new([1.0e-300, 1.0, 1.0]), 1.0e10, &[0.0, 0.0], &[1.0]);
        unreachable!("update_row must panic, not return {swept:?}");
    }

    // Goal: the per-row backstop. A NaN flux fails in this kernel, not three kernels later.
    #[test]
    #[should_panic(expected = "updated state must be finite")]
    fn row_nan_flux_trips_the_backstop() {
        let swept = along_x(&Cartesian::new([1.0; 3]), 0.5, &[0.0, f64::NAN, 0.0], &[1.0, 2.0]);
        unreachable!("update_row must panic, not return {swept:?}");
    }

    // Goal: the update matches hand-computed values bit for bit. The data are small integers and
    // the factor is a power of two, so every operation is exact.
    #[test]
    fn update_matches_hand_computed_values() {
        let state = [1.0, 2.0, 4.0];
        let flux = [0.0, 2.0, 6.0, 8.0];
        let mut state_next = [f64::NAN; 3];
        update_pencil(&state, &flux, 0.5, &mut state_next);
        assert_eq!(bits(&state_next), bits(&[0.0, 0.0, 3.0]));
    }

    // Goal: the solution moves correctly. A step advected with upwind fluxes at a Courant
    // number of exactly one moves by exactly one cell; a kernel that does nothing fails this.
    #[test]
    fn step_moves_one_cell_at_unit_courant_number() {
        let state = [1.0, 1.0, 0.0, 0.0];
        // Upwind flux for unit speed: the value of the cell to the left, with inflow 1.
        let flux = [1.0, 1.0, 1.0, 0.0, 0.0];
        let mut state_next = [f64::NAN; 4];
        update_pencil(&state, &flux, 1.0, &mut state_next);
        assert_eq!(bits(&state_next), bits(&[1.0, 1.0, 1.0, 0.0]));
    }

    // Goal: conservation. The interior fluxes telescope, so the total changes by exactly
    // `-(dt/dx) (F_last - F_first)`. The data are integers, so the identity holds bitwise.
    #[test]
    fn total_changes_only_by_the_boundary_fluxes() {
        let state = [3.0, 1.0, 4.0, 1.0, 5.0];
        let flux = [2.0, 7.0, 1.0, 8.0, 2.0, 8.0];
        let mut state_next = [f64::NAN; 5];
        update_pencil(&state, &flux, 0.25, &mut state_next);
        let change = sum_compensated(&state_next) - sum_compensated(&state);
        assert_eq!(change.to_bits(), (-0.25_f64 * (8.0 - 2.0)).to_bits());
    }

    // Goal: free-stream preservation. A uniform flux leaves every cell bitwise unchanged.
    #[test]
    fn uniform_flux_leaves_the_state_unchanged() {
        let state = [0.1, -2.5, 1.0e300];
        let flux = [7.25; 4];
        let mut state_next = [f64::NAN; 3];
        update_pencil(&state, &flux, 0.9, &mut state_next);
        assert_eq!(bits(&state_next), bits(&state));
    }

    // Goal: a flux array that does not hold one value per face is rejected before the loop.
    #[test]
    #[should_panic(expected = "one flux per face")]
    fn flux_length_is_asserted() {
        let mut state_next = [0.0; 2];
        update_pencil(&[1.0, 2.0], &[0.0, 0.0], 0.5, &mut state_next);
    }

    // Goal: an output buffer of the wrong length is rejected before the loop.
    #[test]
    #[should_panic(expected = "state buffers must match")]
    fn output_length_is_asserted() {
        let mut state_next = [0.0; 3];
        update_pencil(&[1.0, 2.0], &[0.0, 0.0, 0.0], 0.5, &mut state_next);
    }

    // Goal: a zero time step is a programmer error, not a silent no-op.
    #[test]
    #[should_panic(expected = "time step must be positive")]
    fn zero_time_step_is_rejected() {
        let mut state_next = [0.0; 1];
        update_pencil(&[1.0], &[0.0, 0.0], 0.0, &mut state_next);
    }

    // Goal: an infinite time step is rejected at the call.
    #[test]
    #[should_panic(expected = "time step must be finite")]
    fn infinite_time_step_is_rejected() {
        let mut state_next = [0.0; 1];
        update_pencil(&[1.0], &[0.0, 0.0], f64::INFINITY, &mut state_next);
    }

    // Goal: the per-pencil backstop. A NaN flux fails in this kernel, not three kernels later.
    #[test]
    #[should_panic(expected = "updated state must be finite")]
    fn nan_flux_trips_the_backstop() {
        let mut state_next = [0.0; 2];
        update_pencil(&[1.0, 2.0], &[0.0, f64::NAN, 0.0], 0.5, &mut state_next);
    }
}
