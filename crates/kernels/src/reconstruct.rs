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
//! caller gathers with `base::rows::Rows::row`. A kernel centred on cell j could instead write
//! only the states inside that cell: the right state of the face between j − 1 and j, and the
//! left state of the face between j and j + 1, from the `2 * GHOST_WIDTH − 1` rows around j. For
//! a limited scheme such as [`Plm`], the face-centred form computes each cell's slope twice, once
//! for each of the cell's faces, where the cell-centred form computes it once. nami keeps the
//! face-centred form, for PLM too: the cell-centred one would change the contract of
//! [`Reconstruction::faces_across_rows`], one face per call, and its caller in the solver, which
//! writes one row of face states per call. PLM reads 4 rows for each face.
//!
//! [`Plm`] computes each face's states along a row and across rows with the same function, on
//! the same four cell averages in the same order, so the two give the same bits. The reference's
//! rotation check needs that.

use core::marker::PhantomData;

use base::index::CellCount;
use base::rows::{RowPosition, VariableIndex};

use crate::limiter::{Differences, Limiter, in_tvd_region};
use crate::reduce::all_finite;
use crate::system::Direction;

/// Where the row of face states that a kernel writes lies in its block.
///
/// A check folded over the row's faces names its sweep and its row when it fails
/// (ADR-20261215-1518), as the solver's assertion of the Riemann solvers' flags does. The kernels
/// read it only for their assertions, so it changes no state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FaceRow {
    /// The direction of the sweep, normal to the faces: x along a row, y or z across rows.
    pub direction: Direction,
    /// The variable whose states the row holds.
    pub variable: VariableIndex,
    /// The row of the faces: along x, the row of cells that holds them; across rows, the row of
    /// cells above the face, at j for the face between rows j − 1 and j.
    pub row: RowPosition,
}

/// A reconstruction of face states from cell averages, per variable over rows (ADR-0037).
pub trait Reconstruction {
    /// Ghost cells needed on each side of the interior: the cells the stencil of a face reaches on
    /// each side of it.
    const GHOST_WIDTH: CellCount;

    /// Writes the left and right states of the faces of the interior of `cells`, a row along x
    /// with `GHOST_WIDTH` ghost cells on each side: one state per face, so `left` and `right` hold
    /// `cells.len() - 2 * GHOST_WIDTH + 1` values each. `face_row` says where the row lies, for
    /// the messages of the kernel's assertions; its direction is x.
    fn faces_along_row(cells: &[f64], left: &mut [f64], right: &mut [f64], face_row: FaceRow);

    /// Writes the left and right states, at every i, of the face in the middle of `rows`: the
    /// `2 * GHOST_WIDTH` rows around it along y or z, in order of increasing j or k. Each row,
    /// `left` and `right` hold one value per cell along x. `face_row` says where the face's row
    /// lies, for the messages of the kernel's assertions; its direction is y or z.
    fn faces_across_rows(rows: &[&[f64]], left: &mut [f64], right: &mut [f64], face_row: FaceRow);
}

/// Donor cell: the state on each side of a face is the average of the cell on that side. First
/// order; its stencil reaches one cell on each side of a face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DonorCell;

impl Reconstruction for DonorCell {
    const GHOST_WIDTH: CellCount = CellCount::new(1);

    fn faces_along_row(cells: &[f64], left: &mut [f64], right: &mut [f64], face_row: FaceRow) {
        assert_eq!(face_row.direction, Direction::AlongX, "the faces within a row are normal to x");
        let cell_count = CellCount::from_usize(cells.len());
        // #[gamma::skip(arith.mul_to_div, reason = "the ghost width is 1, so both give 2")]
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

    fn faces_across_rows(rows: &[&[f64]], left: &mut [f64], right: &mut [f64], face_row: FaceRow) {
        assert_ne!(face_row.direction, Direction::AlongX, "faces across rows are normal to y or z");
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

/// Piecewise linear reconstruction (PLM) with the slope limiter `L` (van Leer 1979;
/// *Finite Volume Methods for Hyperbolic Problems*, 2002, § 6.8–6.12).
///
/// Cell i's profile is linear with the slope σᵢ = L(ūᵢ − ūᵢ₋₁, ūᵢ₊₁ − ūᵢ), so its face states
/// are ūᵢ − σᵢ/2 at its lower face and ūᵢ + σᵢ/2 at its upper face. Second order where the data
/// is smooth and away from extrema; at an extremum the limiter gives σᵢ = 0 and the face states
/// are donor cell's. A face's two states read the two cells on each side of it, so the ghost
/// width is 2.
///
/// The slopes are checked against Sweby's TVD region (`crate::limiter::in_tvd_region`) per
/// face, and the flags folded with `&` and asserted once per row in every build
/// (ADR-20261215-1518). The kernel asserts its row itself. Its message names the four cell
/// averages of the first face that failed, which it finds again only on failure, and the sweep
/// and the row of its [`FaceRow`], as the solver's assertion of the Riemann solvers' flags names
/// them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plm<L: Limiter> {
    /// The limiter, which is a type with no data.
    limiter: PhantomData<L>,
}

impl<L: Limiter> Reconstruction for Plm<L> {
    const GHOST_WIDTH: CellCount = CellCount::new(2);

    fn faces_along_row(cells: &[f64], left: &mut [f64], right: &mut [f64], face_row: FaceRow) {
        assert_eq!(face_row.direction, Direction::AlongX, "the faces within a row are normal to x");
        let cell_count = CellCount::from_usize(cells.len());
        // #[gamma::skip(arith.mul_to_add, reason = "the ghost width is 2, so both give 4")]
        let ghosts = 2 * Self::GHOST_WIDTH.value();
        assert!(cell_count.value() > ghosts, "a row holds an interior cell and its ghost cells");
        let faces = CellCount::from_usize(left.len());
        let interior_faces = cell_count.value() - ghosts + 1;
        assert_eq!(faces.value(), interior_faces, "one face state per interior face");
        assert_eq!(right.len(), left.len(), "as many right states as left states");
        assert!(all_finite(cells), "cell averages must be finite; an unfilled ghost is NaN");

        let states = FaceStatesMut { left: &mut *left, right: &mut *right };
        plm_faces::<L>(cells.array_windows().copied(), states, face_row);
        assert!(all_finite(left), "left face states must be finite; NaN is always a bug");
        assert!(all_finite(right), "right face states must be finite; NaN is always a bug");
    }

    fn faces_across_rows(rows: &[&[f64]], left: &mut [f64], right: &mut [f64], face_row: FaceRow) {
        assert_ne!(face_row.direction, Direction::AlongX, "faces across rows are normal to y or z");
        let &[far_below, below, above, far_above] = rows else {
            panic!("PLM reads two rows on each side of a face, not {} rows", rows.len());
        };
        let length = below.len();
        let rows_below_match = far_below.len() == length;
        let rows_above_match = (above.len() == length) & (far_above.len() == length);
        let rows_match = rows_below_match & rows_above_match;
        assert!(rows_match, "the rows around a face have the same length");
        assert_eq!(left.len(), length, "one left state per cell along x");
        assert_eq!(right.len(), length, "one right state per cell along x");
        let rows_below_finite = all_finite(far_below) & all_finite(below);
        let rows_above_finite = all_finite(above) & all_finite(far_above);
        let rows_finite = rows_below_finite & rows_above_finite;
        assert!(rows_finite, "cell averages must be finite; an unfilled ghost is NaN");

        let below_pairs = far_below.iter().zip(below);
        let windows = below_pairs.zip(above.iter().zip(far_above)).map(
            |((&cell_far_below, &cell_below), (&cell_above, &cell_far_above))| {
                [cell_far_below, cell_below, cell_above, cell_far_above]
            },
        );
        let states = FaceStatesMut { left: &mut *left, right: &mut *right };
        plm_faces::<L>(windows, states, face_row);
        assert!(all_finite(left), "left face states must be finite; NaN is always a bug");
        assert!(all_finite(right), "right face states must be finite; NaN is always a bug");
    }
}

/// The rows of face states that [`plm_faces`] writes, one value per face on each side.
struct FaceStatesMut<'a> {
    /// The states on the side of lower i, j or k.
    left: &'a mut [f64],
    /// The states on the side of higher i, j or k.
    right: &'a mut [f64],
}

/// Writes the states of one face per window of `windows`, four consecutive averages along the
/// face normal each, with the limiter `L`, and asserts the row's TVD flags.
///
/// Both of [`Plm`]'s kernels call it, so they share the loop and its checks. The flags are
/// folded with `&`, so no face stops the loop, and asserted once after it, in every build
/// (ADR-20261215-1518), with a message that names the sweep and the row of `face_row`. Only
/// when the assertion fails are `windows` walked again, to name the first face that failed.
fn plm_faces<L: Limiter>(
    windows: impl ExactSizeIterator<Item = [f64; 4]> + Clone,
    states: FaceStatesMut<'_>,
    face_row: FaceRow,
) {
    let FaceRow { direction, variable, row } = face_row;
    let FaceStatesMut { left, right } = states;
    assert_eq!(right.len(), left.len(), "as many right states as left states");
    assert_eq!(windows.len(), left.len(), "one window of four averages per face");
    let mut checks_pass = true;
    let face_states = left.iter_mut().zip(right.iter_mut());
    for ((left_state, right_state), window) in face_states.zip(windows.clone()) {
        let face = plm_face::<L>(window);
        *left_state = face.left;
        *right_state = face.right;
        checks_pass &= face.checks_pass;
    }

    assert!(
        checks_pass,
        "a PLM slope lies outside Sweby's TVD region, first at the averages {:?} in the \
         {direction:?} sweep, row {row:?} of {variable:?}",
        windows.into_iter().find(|&window| !plm_face::<L>(window).checks_pass),
    );
}

/// The two states of one face of [`Plm`], and whether both slopes they use passed the TVD check.
#[derive(Clone, Copy, Debug)]
struct PlmFace {
    /// The state on the side of lower i, j or k: the upper face state of the cell below.
    left: f64,
    /// The state on the side of higher i, j or k: the lower face state of the cell above.
    right: f64,
    /// True when the slopes of both cells beside the face lie in Sweby's TVD region.
    checks_pass: bool,
}

/// The states of the face between the middle two of `cells`, four consecutive averages along the
/// face normal, with the limiter `L`.
///
/// Both of [`Plm`]'s kernels call it, with the same four values in the same order, so they give
/// the same bits. The difference across the face is computed once and serves both slopes.
fn plm_face<L: Limiter>(cells: [f64; 4]) -> PlmFace {
    let [far_below, below, above, far_above] = cells;
    let backward = below - far_below;
    let across = above - below;
    let forward = far_above - above;
    debug_assert!(
        backward.is_finite() & across.is_finite() & forward.is_finite(),
        "the differences of finite averages must not overflow: {cells:?}",
    );
    let differences_below = Differences { backward, forward: across };
    let differences_above = Differences { backward: across, forward };
    let slope_below = L::slope(differences_below);
    let slope_above = L::slope(differences_above);
    let checks_pass = in_tvd_region(slope_below, differences_below)
        & in_tvd_region(slope_above, differences_above);
    let face =
        PlmFace { left: below + slope_below * 0.5, right: above - slope_above * 0.5, checks_pass };
    debug_assert!(
        face.left.is_finite() & face.right.is_finite(),
        "PLM's face states must be finite; NaN is always a bug: {cells:?}",
    );
    face
}

#[cfg(test)]
mod tests {
    use core::any::Any;
    use std::panic::catch_unwind;

    use base::index::{CellCount, CellIndex};
    use base::rows::{RowPosition, VariableIndex};

    use super::{DonorCell, FaceRow, Plm, Reconstruction};
    use crate::limiter::{Differences, Limiter, Minmod, MonotonizedCentral, VanLeer};
    use crate::system::Direction;

    /// The row the tests' kernels along x write: each of its numbers differs from the others and
    /// from [`ACROSS`]'s, so that a message shows which one it names.
    const ALONG_X: FaceRow = FaceRow {
        direction: Direction::AlongX,
        variable: VariableIndex::new(3),
        row: RowPosition { along_y: CellIndex::new(1), along_z: CellIndex::new(2) },
    };

    /// The row the tests' kernels across rows write, in a sweep along y.
    const ACROSS: FaceRow = FaceRow {
        direction: Direction::AlongY,
        variable: VariableIndex::new(4),
        row: RowPosition { along_y: CellIndex::new(5), along_z: CellIndex::new(6) },
    };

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
        DonorCell::faces_along_row(&cells, &mut left, &mut right, ALONG_X);
        assert_eq!(bits(&left), bits(&[-1.5, 0.25, 3.0, 1.0e300]));
        assert_eq!(bits(&right), bits(&[0.25, 3.0, 1.0e300, 7.0]));

        let (below, above) = ([2.0, -0.0, 5.5], [0.125, 9.0, -4.0]);
        let (mut left_across, mut right_across) = ([f64::NAN; 3], [f64::NAN; 3]);
        DonorCell::faces_across_rows(
            &[&below, &above],
            &mut left_across,
            &mut right_across,
            ACROSS,
        );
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
        DonorCell::faces_across_rows(&[&below, &above], &mut left, &mut right, ACROSS);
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
        DonorCell::faces_along_row(&cells, &mut left, &mut right, ALONG_X);
    }

    // Goal: as `row_lengths_are_asserted`, for right states of the wrong length.
    #[test]
    #[should_panic(expected = "as many right states as left states")]
    fn right_row_length_is_asserted() {
        let cells = [1.0, 2.0, 3.0, 4.0];
        let (mut left, mut right) = ([0.0; 3], [0.0; 2]);
        DonorCell::faces_along_row(&cells, &mut left, &mut right, ALONG_X);
    }

    // Goal: a row with no interior cell between its ghosts is refused.
    #[test]
    #[should_panic(expected = "a row holds an interior cell and its ghost cells")]
    fn a_row_without_interior_is_rejected() {
        let (mut left, mut right) = ([0.0; 1], [0.0; 1]);
        DonorCell::faces_along_row(&[1.0, 2.0], &mut left, &mut right, ALONG_X);
    }

    // Goal: across rows, a stencil of other than two rows is refused.
    #[test]
    #[should_panic(expected = "donor cell reads one row on each side of a face, not 3 rows")]
    fn a_stencil_of_three_rows_is_rejected() {
        let row = [1.0];
        let (mut left, mut right) = ([0.0], [0.0]);
        DonorCell::faces_across_rows(&[&row, &row, &row], &mut left, &mut right, ACROSS);
    }

    // Goal: across rows, face-state rows of another length than the cell rows are refused.
    #[test]
    #[should_panic(expected = "one left state per cell along x")]
    fn across_rows_lengths_are_asserted() {
        let row = [1.0, 2.0];
        let (mut left, mut right) = ([0.0], [0.0, 0.0]);
        DonorCell::faces_across_rows(&[&row, &row], &mut left, &mut right, ACROSS);
    }

    // Goal: the backstop. A NaN in an unfilled ghost cell fails here, not in the Riemann solver.
    #[test]
    #[should_panic(expected = "left face states must be finite")]
    fn an_unfilled_ghost_trips_the_backstop() {
        let cells = [f64::NAN, 1.0, 2.0];
        let (mut left, mut right) = ([0.0; 2], [0.0; 2]);
        DonorCell::faces_along_row(&cells, &mut left, &mut right, ALONG_X);
    }

    // Goal: as `an_unfilled_ghost_trips_the_backstop`, for the ghost cell at high i, which reaches
    // only the right state of the last face.
    #[test]
    #[should_panic(expected = "right face states must be finite")]
    fn an_unfilled_ghost_at_high_i_trips_the_backstop() {
        let cells = [1.0, 2.0, f64::NAN];
        let (mut left, mut right) = ([0.0; 2], [0.0; 2]);
        DonorCell::faces_along_row(&cells, &mut left, &mut right, ALONG_X);
    }

    // Goal: across rows, a NaN in the row below the face fails in the backstop of the left states.
    #[test]
    #[should_panic(expected = "left face states must be finite")]
    fn an_unfilled_row_below_trips_the_backstop() {
        let (below, above) = ([f64::NAN], [1.0]);
        let (mut left, mut right) = ([0.0], [0.0]);
        DonorCell::faces_across_rows(&[&below, &above], &mut left, &mut right, ACROSS);
    }

    // Goal: across rows, a NaN in the row above the face fails in the backstop of the right
    // states.
    #[test]
    #[should_panic(expected = "right face states must be finite")]
    fn an_unfilled_row_above_trips_the_backstop() {
        let (below, above) = ([1.0], [f64::NAN]);
        let (mut left, mut right) = ([0.0], [0.0]);
        DonorCell::faces_across_rows(&[&below, &above], &mut left, &mut right, ACROSS);
    }

    // Goal: across rows, two rows of different lengths are refused before anything is copied.
    #[test]
    #[should_panic(expected = "the rows around a face have the same length")]
    fn rows_of_different_lengths_are_rejected() {
        let (below, above) = ([1.0, 2.0], [3.0]);
        let (mut left, mut right) = ([0.0; 2], [0.0; 2]);
        DonorCell::faces_across_rows(&[&below, &above], &mut left, &mut right, ACROSS);
    }

    // Goal: across rows, right states of another length than the cell rows are refused.
    #[test]
    #[should_panic(expected = "one right state per cell along x")]
    fn across_rows_right_length_is_asserted() {
        let row = [1.0, 2.0];
        let (mut left, mut right) = ([0.0; 2], [0.0]);
        DonorCell::faces_across_rows(&[&row, &row], &mut left, &mut right, ACROSS);
    }

    /// A limiter outside Sweby's TVD region: three times the forward difference, whatever the
    /// backward one.
    #[derive(Debug)]
    struct Steep;

    impl Limiter for Steep {
        fn slope(differences: Differences) -> f64 {
            3.0 * differences.forward
        }
    }

    /// The face states of `cells` along a row with PLM and the limiter `L`.
    fn plm_along<L: Limiter>(cells: &[f64]) -> (Vec<f64>, Vec<f64>) {
        let faces = cells.len() - 3;
        let (mut left, mut right) = (vec![f64::NAN; faces], vec![f64::NAN; faces]);
        Plm::<L>::faces_along_row(cells, &mut left, &mut right, ALONG_X);
        (left, right)
    }

    /// The face states with PLM and the limiter `L` across four rows, each of which holds, at
    /// position i, the cell `offset + i` of `cells` for its offset 0 to 3, so that position i
    /// holds the stencil of face i along the row.
    fn plm_across<L: Limiter>(cells: &[f64]) -> (Vec<f64>, Vec<f64>) {
        let faces = cells.len() - 3;
        let rows: Vec<&[f64]> =
            (0..4).map(|offset| cells.get(offset..offset + faces).expect("in range")).collect();
        let (mut left, mut right) = (vec![f64::NAN; faces], vec![f64::NAN; faces]);
        Plm::<L>::faces_across_rows(&rows, &mut left, &mut right, ACROSS);
        (left, right)
    }

    // Goal: PLM asks for two ghost cells on each side, since the states of a face read two
    // cells on each side of it, and its across-rows kernel takes four rows.
    #[test]
    fn plm_ghost_width_is_two() {
        assert_eq!(Plm::<Minmod>::GHOST_WIDTH, CellCount::new(2));
        assert_eq!(Plm::<VanLeer>::GHOST_WIDTH, CellCount::new(2));
        assert_eq!(Plm::<MonotonizedCentral>::GHOST_WIDTH, CellCount::new(2));
        let (left, right) = plm_across::<Minmod>(&[1.0, 2.0, 3.0, 4.0]);
        assert_eq!(bits(&left), bits(&[2.5]), "four rows give the state of one face");
        assert_eq!(bits(&right), bits(&[2.5]), "four rows give the state of one face");
    }

    // Goal: on linear data every limiter returns the common difference, so PLM reproduces the
    // linear profile and both states of each face are its value there, bit for bit. Method:
    // dyadic averages ūᵢ = 0.75 + 0.125 i, where every operation is exact; face k lies between
    // cells k + 1 and k + 2, at 0.75 + 0.125 (k + 1.5). Rising and falling data, along a row
    // and across rows.
    #[test]
    fn plm_is_exact_on_linear_profiles() {
        for step in [0.125, -0.125] {
            let cells: Vec<f64> = (0..9).map(|cell| 0.75 + step * f64::from(cell)).collect();
            let faces: Vec<f64> =
                (0..6).map(|face| 0.75 + step * (f64::from(face) + 1.5)).collect();
            for (name, (left, right)) in [
                ("minmod", plm_along::<Minmod>(&cells)),
                ("van Leer", plm_along::<VanLeer>(&cells)),
                ("MC", plm_along::<MonotonizedCentral>(&cells)),
                ("minmod across", plm_across::<Minmod>(&cells)),
                ("van Leer across", plm_across::<VanLeer>(&cells)),
                ("MC across", plm_across::<MonotonizedCentral>(&cells)),
            ] {
                assert_eq!(bits(&left), bits(&faces), "{name}: left states, step {step}");
                assert_eq!(bits(&right), bits(&faces), "{name}: right states, step {step}");
            }
        }
    }

    // Goal: PLM's states at an extremum and beside it, by hand. Method: averages 0, 1, 3, 2, 0
    // with one interior cell, 3, a maximum, whose slope is 0 so both its face states are 3. The
    // other states: below face 0, the slope L(1, 2) is 1 (minmod) or 1.5 (MC), so the left state
    // is 1.5 or 1.75; above face 1, L(−1, −2) is −1 or −1.5, so the right state is 2.5 or 2.75.
    #[test]
    fn plm_matches_hand_computed_states() {
        let cells = [0.0, 1.0, 3.0, 2.0, 0.0];
        let (left, right) = plm_along::<Minmod>(&cells);
        assert_eq!(bits(&left), bits(&[1.5, 3.0]), "minmod: left states");
        assert_eq!(bits(&right), bits(&[3.0, 2.5]), "minmod: right states");
        let (left_mc, right_mc) = plm_along::<MonotonizedCentral>(&cells);
        assert_eq!(bits(&left_mc), bits(&[1.75, 3.0]), "MC: left states");
        assert_eq!(bits(&right_mc), bits(&[3.0, 2.75]), "MC: right states");
    }

    // Goal: the across-rows kernel gives the bits of the along-row kernel for the same stencil,
    // as the reference's rotation check needs. Method: non-dyadic averages with extrema, flat
    // stretches and steep jumps; position i of the four rows holds the stencil of face i along
    // the row. Every limiter.
    #[test]
    fn plm_along_and_across_rows_agree_bitwise() {
        let cells = [
            0.1,
            0.35,
            1.0 / 3.0,
            0.9,
            1.7,
            1.69,
            0.2,
            -0.4,
            -0.4,
            -0.41,
            0.05,
            2.0 / 7.0,
            0.3,
            1.0e-3,
            0.7,
        ];
        let pairs = [
            ("minmod", plm_along::<Minmod>(&cells), plm_across::<Minmod>(&cells)),
            ("van Leer", plm_along::<VanLeer>(&cells), plm_across::<VanLeer>(&cells)),
            (
                "MC",
                plm_along::<MonotonizedCentral>(&cells),
                plm_across::<MonotonizedCentral>(&cells),
            ),
        ];
        for (name, (left, right), (left_across, right_across)) in pairs {
            assert_eq!(bits(&left), bits(&left_across), "{name}: left states");
            assert_eq!(bits(&right), bits(&right_across), "{name}: right states");
        }
    }

    // Goal: in a profile's far tail, where the product Δ⁻Δ⁺ of a cell's differences would be
    // subnormal, every limiter's slopes stay in Sweby's region, so the row's assertion lets the
    // run go on. Method: four such averages, across rows. The cell above the face has
    // Δ⁻ ≈ 4.3e-147 and Δ⁺ ≈ 1.1e-172, whose product is about 4.5e-319; their ratio is below
    // ε/2, so van Leer's slope there is 2Δ⁺ and the face's right state ū₂ − Δ⁺, bit for bit.
    #[test]
    fn plm_stays_in_the_tvd_region_where_the_product_of_differences_is_subnormal() {
        let cells = [
            -1.218_427_101_360_413_4e-132,
            -4.293_529_762_716_884_3e-147,
            -2.580_603_274_909_191_8e-172,
            -1.521_219_816_949_044e-172,
        ];
        let _minmod = plm_across::<Minmod>(&cells);
        let _mc = plm_across::<MonotonizedCentral>(&cells);
        let (_left, right) = plm_across::<VanLeer>(&cells);
        let [_, _, above, far_above] = cells;
        let forward = far_above - above;
        assert_eq!(bits(&right), bits(&[above - forward]), "van Leer: the right state ū₂ − Δ⁺");
    }

    // Goal: as `plm_stays_in_the_tvd_region_where_the_product_of_differences_is_subnormal`, on
    // a window from the leading tail of the advection reference's pulse runs, where van Leer's
    // textbook form 2Δ⁻Δ⁺/(Δ⁻ + Δ⁺) lies outside the region. Method: the averages 1.07e-139,
    // 3.6e-150, 4.93e-169 and 0, and their negation, across rows. The cell above the face has
    // Δ⁻ = −3.6e-150 and Δ⁺ = −4.93e-169, whose product is about 1.8e-318, where the textbook
    // form lies a relative 1.3e-6 above the bound 2|Δ⁺|. Van Leer's slope is 2Δ⁺ = −2ū₂, so
    // the face's right state is 2ū₂, bit for bit.
    #[test]
    fn plm_stays_in_the_tvd_region_on_a_pulse_tail() {
        for sign in [1.0, -1.0] {
            let cells = [sign * 1.07e-139, sign * 3.6e-150, sign * 4.93e-169, 0.0];
            let _minmod = plm_across::<Minmod>(&cells);
            let _mc = plm_across::<MonotonizedCentral>(&cells);
            let (_left, right) = plm_across::<VanLeer>(&cells);
            let [_, _, above, _] = cells;
            let case = format!("van Leer: the right state 2ū₂, sign {sign}");
            assert_eq!(bits(&right), bits(&[2.0 * above]), "{case}");
        }
    }

    // Goal: a slope outside Sweby's TVD region stops the row at its assertion of the folded
    // flags, the same in every build, and the message names the first face that failed and the
    // sweep and the row of the kernel's `FaceRow`, [`ALONG_X`]. Method: the `Steep` limiter,
    // three times the forward difference, on linear averages, where |σ| = 3|Δ| > 2|Δ| at both
    // faces; the first face reads the averages 0 to 3.
    #[test]
    #[should_panic(
        expected = "TVD region, first at the averages Some([0.0, 1.0, 2.0, 3.0]) in the AlongX \
                    sweep, row RowPosition { along_y: CellIndex(1), along_z: CellIndex(2) } of \
                    VariableIndex(3)"
    )]
    fn a_slope_outside_the_tvd_region_trips_the_row_backstop() {
        let _states = plm_along::<Steep>(&[0.0, 1.0, 2.0, 3.0, 4.0]);
    }

    // Goal: as `a_slope_outside_the_tvd_region_trips_the_row_backstop`, across rows, where the
    // message names the sweep and the row of [`ACROSS`].
    #[test]
    #[should_panic(
        expected = "TVD region, first at the averages Some([0.0, 1.0, 2.0, 3.0]) in the AlongY \
                    sweep, row RowPosition { along_y: CellIndex(5), along_z: CellIndex(6) } of \
                    VariableIndex(4)"
    )]
    fn a_slope_outside_the_tvd_region_trips_the_backstop_across_rows() {
        let _states = plm_across::<Steep>(&[0.0, 1.0, 2.0, 3.0, 4.0]);
    }

    // Goal: a kernel along a row refuses a `FaceRow` of a sweep across rows, so its messages
    // never name the wrong sweep: donor cell and PLM alike.
    #[test]
    fn a_kernel_along_a_row_refuses_a_sweep_across_rows() {
        let donor = catch_unwind(|| {
            let (mut left, mut right) = ([0.0; 2], [0.0; 2]);
            DonorCell::faces_along_row(&[1.0, 2.0, 3.0], &mut left, &mut right, ACROSS);
        });
        let plm = catch_unwind(|| {
            let (mut left, mut right) = ([0.0; 2], [0.0; 2]);
            let cells = [1.0, 2.0, 3.0, 4.0, 5.0];
            Plm::<Minmod>::faces_along_row(&cells, &mut left, &mut right, ACROSS);
        });
        for (name, result) in [("donor cell", donor), ("PLM", plm)] {
            let message = panic_text(result.expect_err("the kernel refuses the sweep"));
            let expected = "the faces within a row are normal to x";
            assert!(message.contains(expected), "{name}: {message}");
        }
    }

    // Goal: as `a_kernel_along_a_row_refuses_a_sweep_across_rows`, a kernel across rows refuses
    // a `FaceRow` of the sweep along x.
    #[test]
    fn a_kernel_across_rows_refuses_the_sweep_along_x() {
        let row = [1.0];
        let donor = catch_unwind(|| {
            let (mut left, mut right) = ([0.0], [0.0]);
            DonorCell::faces_across_rows(&[&row, &row], &mut left, &mut right, ALONG_X);
        });
        let plm = catch_unwind(|| {
            let (mut left, mut right) = ([0.0], [0.0]);
            let rows: [&[f64]; 4] = [&row, &row, &row, &row];
            Plm::<Minmod>::faces_across_rows(&rows, &mut left, &mut right, ALONG_X);
        });
        for (name, result) in [("donor cell", donor), ("PLM", plm)] {
            let message = panic_text(result.expect_err("the kernel refuses the sweep"));
            let expected = "faces across rows are normal to y or z";
            assert!(message.contains(expected), "{name}: {message}");
        }
    }

    // Goal: a NaN in an unfilled ghost cell fails before the limiter, with a message that names
    // it. Without that check a release build would still stop, at the row's assertion: the
    // limiter's comparisons turn the NaN into a zero slope, but `in_tvd_region` rejects its NaN
    // difference. The message would then be about Sweby's TVD region. Method: a NaN in the outer
    // ghost, which reaches only a slope, never a face state directly.
    #[test]
    #[should_panic(expected = "cell averages must be finite")]
    fn plm_rejects_an_unfilled_ghost() {
        let _states = plm_along::<Minmod>(&[f64::NAN, 1.0, 2.0, 3.0, 4.0]);
    }

    /// The message of the panic that PLM's across-rows kernel raises on `rows`, given as many
    /// left and right states as the row below the face has cells.
    fn plm_across_rows_panic(rows: [&[f64]; 4]) -> String {
        let [_, below, _, _] = rows;
        let result = catch_unwind(|| {
            let (mut left, mut right) = (vec![0.0; below.len()], vec![0.0; below.len()]);
            Plm::<Minmod>::faces_across_rows(&rows, &mut left, &mut right, ACROSS);
        });
        panic_text(result.expect_err("PLM's across-rows kernel must refuse the rows"))
    }

    /// The message of a panic, from its `payload`.
    fn panic_text(payload: Box<dyn Any + Send>) -> String {
        let formatted = payload.downcast::<String>().map(|text| *text);
        let message =
            formatted.or_else(|other| other.downcast::<&str>().map(|text| String::from(*text)));
        message.expect("a panic message is text")
    }

    // Goal: as `plm_rejects_an_unfilled_ghost`, across rows, whichever of the four rows holds
    // the NaN, since each row's finiteness is a clause of its own.
    #[test]
    fn plm_rejects_an_unfilled_ghost_row() {
        for unfilled in 0..4 {
            let mut rows: [&[f64]; 4] = [&[1.0], &[2.0], &[3.0], &[4.0]];
            *rows.get_mut(unfilled).expect("one of the four rows") = &[f64::NAN];
            let message = plm_across_rows_panic(rows);
            let expected = "cell averages must be finite";
            assert!(message.contains(expected), "NaN in row {unfilled}: {message}");
        }
    }

    // Goal: across rows, a stencil of other than four rows is refused.
    #[test]
    #[should_panic(expected = "PLM reads two rows on each side of a face, not 2 rows")]
    fn plm_rejects_a_stencil_of_two_rows() {
        let row = [1.0];
        let (mut left, mut right) = ([0.0], [0.0]);
        Plm::<Minmod>::faces_across_rows(&[&row, &row], &mut left, &mut right, ACROSS);
    }

    // Goal: across rows, rows of different lengths are refused before anything is written,
    // whichever of the four rows is longer than the others: the row below the face sets the
    // length, and each other row is compared with it on its own.
    #[test]
    fn plm_rejects_rows_of_different_lengths() {
        let (short, long): (&[f64], &[f64]) = (&[1.0], &[1.0, 2.0]);
        for longer in 0..4 {
            let mut rows = [short; 4];
            *rows.get_mut(longer).expect("one of the four rows") = long;
            let message = plm_across_rows_panic(rows);
            let expected = "the rows around a face have the same length";
            assert!(message.contains(expected), "longer row {longer}: {message}");
        }
    }

    // Goal: along a row, face-state rows that do not hold one state per interior face are
    // refused, with PLM's ghost width of 2.
    #[test]
    #[should_panic(expected = "one face state per interior face")]
    fn plm_row_lengths_are_asserted() {
        let cells = [1.0, 2.0, 3.0, 4.0, 5.0];
        let (mut left, mut right) = ([0.0; 3], [0.0; 3]);
        Plm::<Minmod>::faces_along_row(&cells, &mut left, &mut right, ALONG_X);
    }

    // Goal: along a row, four cells, the ghosts alone, are refused.
    #[test]
    #[should_panic(expected = "a row holds an interior cell and its ghost cells")]
    fn plm_rejects_a_row_without_interior() {
        let (mut left, mut right) = ([0.0], [0.0]);
        Plm::<Minmod>::faces_along_row(&[1.0, 2.0, 3.0, 4.0], &mut left, &mut right, ALONG_X);
    }

    // Goal: along a row, right states of another length than the left states are refused.
    #[test]
    #[should_panic(expected = "as many right states as left states")]
    fn plm_right_row_length_is_asserted() {
        let (mut left, mut right) = ([0.0; 2], [0.0; 1]);
        Plm::<Minmod>::faces_along_row(&[1.0, 2.0, 3.0, 4.0, 5.0], &mut left, &mut right, ALONG_X);
    }

    // Goal: across rows, left states of another length than the cell rows are refused.
    #[test]
    #[should_panic(expected = "one left state per cell along x")]
    fn plm_across_rows_left_length_is_asserted() {
        let row = [1.0, 2.0];
        let (mut left, mut right) = ([0.0], [0.0; 2]);
        Plm::<Minmod>::faces_across_rows(&[&row, &row, &row, &row], &mut left, &mut right, ACROSS);
    }

    // Goal: across rows, right states of another length than the cell rows are refused.
    #[test]
    #[should_panic(expected = "one right state per cell along x")]
    fn plm_across_rows_right_length_is_asserted() {
        let row = [1.0, 2.0];
        let (mut left, mut right) = ([0.0; 2], [0.0]);
        Plm::<Minmod>::faces_across_rows(&[&row, &row, &row, &row], &mut left, &mut right, ACROSS);
    }

    // Goal: one slope outside Sweby's TVD region is enough to stop the row, whichever side of the
    // face it is on. Method: the `Steep` limiter on averages that are flat on one side of the
    // face. On 0, 1, 2, 2 the slope of the cell below is 3, above the bound 2, and that of the
    // cell above is 0, inside the region; on 0, 1, 1, 2 the cell below has the slope 0, and the
    // cell above, whose backward difference is 0, the slope 3 where only 0 is allowed.
    #[test]
    fn one_slope_outside_the_tvd_region_trips_the_row_backstop() {
        for cells in [[0.0, 1.0, 2.0, 2.0], [0.0, 1.0, 1.0, 2.0]] {
            let result = catch_unwind(|| plm_across::<Steep>(&cells));
            let message = panic_text(result.expect_err("the row's assertion must fail"));
            let expected = format!("TVD region, first at the averages Some({cells:?})");
            assert!(message.contains(&expected), "{cells:?}: {message}");
        }
    }
}
