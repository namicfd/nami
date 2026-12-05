//! Reconstruction of face states from cell averages (ADR-0037, ADR-0043).
//!
//! A reconstruction works on one variable at a time, independent of the equation system
//! (ADR-0037). It reads cell averages and writes, for each face, the state on its left (the side
//! of lower i, j or k) and the state on its right. The Riemann solver then takes the two states of
//! each face.
//!
//! Both kernels are row kernels (ADR-0043), free functions with no `self`:
//!
//! - **Along a row,** for a sweep along x: the row holds n interior cells and `GHOST_WIDTH` ghost
//!   cells on each side, and the kernel writes the states of the n + 1 faces of the interior, from
//!   the face before the first interior cell to the face after the last.
//! - **Across rows,** for a sweep along y or z: the `2 * GHOST_WIDTH` rows around one face, those
//!   at j − g to j + g − 1 for the face between rows j − 1 and j, and the kernel writes the states
//!   of that face at every i.
//!
//! Across rows, the stencil is centred on a face, so it has an even number of rows, which the
//! caller gathers with `base::rows::Rows::row`. That is a choice. A kernel centred on cell j could
//! instead write only the states inside that cell: the right state of the face between j − 1 and
//! j, and the left state of the face between j and j + 1. It would read the `2 * GHOST_WIDTH − 1`
//! rows around j with `base::rows::Rows::stencil`. The choice costs nothing for donor cell. For a
//! limited scheme such as PLM, a stencil centred on a face computes each cell's slope twice, once
//! for each of the cell's faces, where the kernel centred on a cell computes it once. Whoever adds
//! PLM in M0b decides which form to keep.

use base::index::CellCount;

use crate::reduce::all_finite;

/// A reconstruction of face states from cell averages, per variable over rows (ADR-0037).
pub trait Reconstruction {
    /// Ghost cells needed on each side of the interior: the cells the stencil of a face reaches on
    /// each side of it.
    const GHOST_WIDTH: CellCount;

    /// Writes the left and right states of the faces of the interior of `cells`, a row along x
    /// with `GHOST_WIDTH` ghost cells on each side: one state per face, so `left` and `right` hold
    /// `cells.len() - 2 * GHOST_WIDTH + 1` values each.
    fn faces_along_row(cells: &[f64], left: &mut [f64], right: &mut [f64]);

    /// Writes the left and right states, at every i, of the face in the middle of `rows`: the
    /// `2 * GHOST_WIDTH` rows around it along y or z, in order of increasing j or k. Each row,
    /// `left` and `right` hold one value per cell along x.
    fn faces_across_rows(rows: &[&[f64]], left: &mut [f64], right: &mut [f64]);
}

/// Donor cell: the state on each side of a face is the average of the cell on that side. First
/// order; its stencil reaches one cell on each side of a face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DonorCell;

impl Reconstruction for DonorCell {
    const GHOST_WIDTH: CellCount = CellCount::new(1);

    fn faces_along_row(cells: &[f64], left: &mut [f64], right: &mut [f64]) {
        let cell_count = CellCount::from_usize(cells.len());
        let ghosts = 2 * Self::GHOST_WIDTH.value();
        assert!(cell_count.value() > ghosts, "a row holds an interior cell and its ghost cells");
        let faces = CellCount::from_usize(left.len());
        let interior_faces = cell_count.value() - ghosts + 1;
        assert_eq!(faces.value(), interior_faces, "one face state per interior face");
        assert_eq!(right.len(), left.len(), "as many right states as left states");

        let face_states = left.iter_mut().zip(right.iter_mut());
        for ((left_state, right_state), &[before, after]) in face_states.zip(cells.array_windows())
        {
            *left_state = before;
            *right_state = after;
        }

        assert!(all_finite(left), "left face states must be finite; an unfilled ghost is NaN");
        assert!(all_finite(right), "right face states must be finite; an unfilled ghost is NaN");
    }

    fn faces_across_rows(rows: &[&[f64]], left: &mut [f64], right: &mut [f64]) {
        let &[below, above] = rows else {
            panic!("donor cell reads one row on each side of a face, not {} rows", rows.len());
        };
        assert_eq!(below.len(), above.len(), "the rows around a face have the same length");
        assert_eq!(left.len(), below.len(), "one left state per cell along x");
        assert_eq!(right.len(), below.len(), "one right state per cell along x");

        left.copy_from_slice(below);
        right.copy_from_slice(above);

        assert!(all_finite(left), "left face states must be finite; an unfilled ghost is NaN");
        assert!(all_finite(right), "right face states must be finite; an unfilled ghost is NaN");
    }
}

#[cfg(test)]
mod tests {
    use base::index::CellCount;

    use super::{DonorCell, Reconstruction};

    /// The bits of `values`, so that comparisons are exact.
    fn bits(values: &[f64]) -> Vec<u64> {
        values.iter().map(|value| value.to_bits()).collect()
    }

    // Goal: donor cell's face states are the averages of the cells beside the face, bit for bit,
    // along a row and across rows. Method: a row of 3 interior cells and 2 ghosts gives 4 faces,
    // whose left states are cells 0 to 3 and right states cells 1 to 4; two rows give their
    // values unchanged.
    #[test]
    fn donor_cell_copies_cell_values_to_faces() {
        let cells = [-1.5, 0.25, 3.0, 1.0e300, 7.0];
        let (mut left, mut right) = ([f64::NAN; 4], [f64::NAN; 4]);
        DonorCell::faces_along_row(&cells, &mut left, &mut right);
        assert_eq!(bits(&left), bits(&[-1.5, 0.25, 3.0, 1.0e300]));
        assert_eq!(bits(&right), bits(&[0.25, 3.0, 1.0e300, 7.0]));

        let (below, above) = ([2.0, -0.0, 5.5], [0.125, 9.0, -4.0]);
        let (mut left_across, mut right_across) = ([f64::NAN; 3], [f64::NAN; 3]);
        DonorCell::faces_across_rows(&[&below, &above], &mut left_across, &mut right_across);
        assert_eq!(bits(&left_across), bits(&below));
        assert_eq!(bits(&right_across), bits(&above));
    }

    // Goal: donor cell asks for one ghost cell on each side, the width the plan gives it, and its
    // across-rows kernel takes twice that many rows, one on each side of the face. Method: two
    // rows of different values give one state each. The kernel's `let &[below, above] = rows`
    // refuses any other number of rows, which `a_stencil_of_three_rows_is_rejected` checks for
    // three.
    #[test]
    fn donor_cell_ghost_width_is_one() {
        assert_eq!(DonorCell::GHOST_WIDTH, CellCount::new(1));
        let (below, above) = ([1.0], [2.0]);
        let (mut left, mut right) = ([f64::NAN], [f64::NAN]);
        DonorCell::faces_across_rows(&[&below, &above], &mut left, &mut right);
        assert_eq!(bits(&left), bits(&below));
        assert_eq!(bits(&right), bits(&above));
    }

    // Goal: face-state rows that do not hold one state per interior face are refused before the
    // loop, not filled in part.
    #[test]
    #[should_panic(expected = "one face state per interior face")]
    fn row_lengths_are_asserted() {
        let cells = [1.0, 2.0, 3.0, 4.0];
        let (mut left, mut right) = ([0.0; 4], [0.0; 4]);
        DonorCell::faces_along_row(&cells, &mut left, &mut right);
    }

    // Goal: as `row_lengths_are_asserted`, for right states of the wrong length.
    #[test]
    #[should_panic(expected = "as many right states as left states")]
    fn right_row_length_is_asserted() {
        let cells = [1.0, 2.0, 3.0, 4.0];
        let (mut left, mut right) = ([0.0; 3], [0.0; 2]);
        DonorCell::faces_along_row(&cells, &mut left, &mut right);
    }

    // Goal: a row with no interior cell between its ghosts is refused.
    #[test]
    #[should_panic(expected = "a row holds an interior cell and its ghost cells")]
    fn a_row_without_interior_is_rejected() {
        let (mut left, mut right) = ([0.0; 1], [0.0; 1]);
        DonorCell::faces_along_row(&[1.0, 2.0], &mut left, &mut right);
    }

    // Goal: across rows, a stencil of other than two rows is refused.
    #[test]
    #[should_panic(expected = "donor cell reads one row on each side of a face, not 3 rows")]
    fn a_stencil_of_three_rows_is_rejected() {
        let row = [1.0];
        let (mut left, mut right) = ([0.0], [0.0]);
        DonorCell::faces_across_rows(&[&row, &row, &row], &mut left, &mut right);
    }

    // Goal: across rows, face-state rows of another length than the cell rows are refused.
    #[test]
    #[should_panic(expected = "one left state per cell along x")]
    fn across_rows_lengths_are_asserted() {
        let row = [1.0, 2.0];
        let (mut left, mut right) = ([0.0], [0.0, 0.0]);
        DonorCell::faces_across_rows(&[&row, &row], &mut left, &mut right);
    }

    // Goal: the backstop. A NaN in an unfilled ghost cell fails here, not in the Riemann solver.
    #[test]
    #[should_panic(expected = "left face states must be finite")]
    fn an_unfilled_ghost_trips_the_backstop() {
        let cells = [f64::NAN, 1.0, 2.0];
        let (mut left, mut right) = ([0.0; 2], [0.0; 2]);
        DonorCell::faces_along_row(&cells, &mut left, &mut right);
    }

    // Goal: as `an_unfilled_ghost_trips_the_backstop`, for the ghost cell at high i, which reaches
    // only the right state of the last face.
    #[test]
    #[should_panic(expected = "right face states must be finite")]
    fn an_unfilled_ghost_at_high_i_trips_the_backstop() {
        let cells = [1.0, 2.0, f64::NAN];
        let (mut left, mut right) = ([0.0; 2], [0.0; 2]);
        DonorCell::faces_along_row(&cells, &mut left, &mut right);
    }

    // Goal: across rows, a NaN in the row below the face fails in the backstop of the left states.
    #[test]
    #[should_panic(expected = "left face states must be finite")]
    fn an_unfilled_row_below_trips_the_backstop() {
        let (below, above) = ([f64::NAN], [1.0]);
        let (mut left, mut right) = ([0.0], [0.0]);
        DonorCell::faces_across_rows(&[&below, &above], &mut left, &mut right);
    }

    // Goal: across rows, a NaN in the row above the face fails in the backstop of the right
    // states.
    #[test]
    #[should_panic(expected = "right face states must be finite")]
    fn an_unfilled_row_above_trips_the_backstop() {
        let (below, above) = ([1.0], [f64::NAN]);
        let (mut left, mut right) = ([0.0], [0.0]);
        DonorCell::faces_across_rows(&[&below, &above], &mut left, &mut right);
    }

    // Goal: across rows, two rows of different lengths are refused before anything is copied.
    #[test]
    #[should_panic(expected = "the rows around a face have the same length")]
    fn rows_of_different_lengths_are_rejected() {
        let (below, above) = ([1.0, 2.0], [3.0]);
        let (mut left, mut right) = ([0.0; 2], [0.0; 2]);
        DonorCell::faces_across_rows(&[&below, &above], &mut left, &mut right);
    }

    // Goal: across rows, right states of another length than the cell rows are refused.
    #[test]
    #[should_panic(expected = "one right state per cell along x")]
    fn across_rows_right_length_is_asserted() {
        let row = [1.0, 2.0];
        let (mut left, mut right) = ([0.0; 2], [0.0]);
        DonorCell::faces_across_rows(&[&row, &row], &mut left, &mut right);
    }
}
