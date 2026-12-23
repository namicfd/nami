//! Ghost cells and how they are filled (ADR-0038).
//!
//! [`PeriodicFill`] fills a block's ghost cells from its own interior, periodic along each active
//! axis: the block is its own neighbour on both sides. Along an axis of n interior cells and g
//! ghost cells per side, interior cell i sits at position g + i (`base::rows`), so the ghost at
//! position p < g is interior cell p − g + n, at position p + n, and the ghost at position
//! p ≥ g + n is interior cell p − g − n, at position p − n.
//!
//! The axes are filled in the order x, y, z, each over the rows the earlier axes completed: x
//! within the interior rows, y over the interior planes in k, and z over every row of a plane.
//! So the edge and corner ghost cells are copies too, and every ghost cell is written before the
//! step reads it (`TIGER_STYLE.md`, Ghost cells and buffer bleeds).
//!
//! Every position here is at most n + 2g along its axis. `BlockLayout::new` asserts that a
//! block's values fit in `u32`, and n + 2g is a factor of them, so the sums of interior and
//! ghost cells cannot overflow.

use base::index::{CellCount, CellIndex};
use base::rows::{AxisExtent, RowPosition, RowsMut, VariableCount, VariableIndex};

use crate::block::{BlockLayout, BlockMut};

/// Fills the ghost cells of blocks of one layout, periodic along every active axis.
///
/// It holds one row of scratch space, allocated at init, to copy a row of a block to another
/// row of the same block.
#[derive(Debug)]
pub struct PeriodicFill {
    /// The layout of the blocks it fills.
    layout: BlockLayout,
    /// A copy of the row being moved: one row length of values.
    scratch: Box<[f64]>,
}

/// Where the ghost cells of one side of an axis come from.
#[derive(Clone, Copy, Debug)]
struct Wrap {
    /// The first ghost cell on this side.
    target: CellIndex,
    /// The interior cell that the first ghost cell copies.
    source: CellIndex,
    /// The ghost cells on this side.
    ghosts: CellCount,
}

impl PeriodicFill {
    /// Builds the fill for blocks of `layout`, allocating its scratch row.
    #[must_use]
    pub fn new(layout: BlockLayout) -> Self {
        let row_length = layout.shape().row_length();
        assert!(row_length.value() > 0, "a row holds at least one cell");
        let extents = layout.shape().extents();
        for extent in [extents.row, extents.along_y, extents.along_z] {
            assert!(extent.interior >= extent.ghosts, "each ghost layer copies interior cells");
        }
        let scratch = vec![f64::NAN; row_length.to_usize()].into_boxed_slice();
        let fill = Self { layout, scratch };
        assert_eq!(CellCount::from_usize(fill.scratch.len()), row_length, "a row of scratch");
        fill
    }

    /// Writes every ghost cell of `block` from its interior, periodic along every active axis.
    /// Interior cells are not changed.
    pub fn fill(&mut self, block: &mut BlockMut<'_>) {
        assert_eq!(block.layout(), self.layout, "the block has the fill's layout");
        let extents = self.layout.shape().extents();
        let state = block.state_mut();
        assert_eq!(state.shape(), self.layout.shape(), "the state has the fill's shape");
        for variable in variable_indices(self.layout.variables()) {
            for along_z in interior_positions(extents.along_z) {
                self.fill_plane(state, variable, along_z);
            }
            for along_y in all_positions(extents.along_y) {
                self.fill_rows(state, variable, RowAxis::AlongZ { along_y });
            }
        }
    }

    /// Fills the ghost cells of `variable` in the interior plane at `along_z`: along x within
    /// its interior rows, then its ghost rows along y.
    fn fill_plane(
        &mut self,
        state: &mut RowsMut<'_, f64>,
        variable: VariableIndex,
        along_z: CellIndex,
    ) {
        let extents = self.layout.shape().extents();
        let (ghosts, interior) = (extents.along_z.ghosts.value(), extents.along_z.interior.value());
        assert!(along_z.value() >= ghosts, "the plane is not a low ghost plane");
        assert!(along_z.value() < ghosts + interior, "the plane is not a high ghost plane");
        for along_y in interior_positions(extents.along_y) {
            let row = state.row_mut(variable, RowPosition { along_y, along_z });
            // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
            fill_along_x(row, extents.row);
        }
        self.fill_rows(state, variable, RowAxis::AlongY { along_z });
    }

    /// Fills the ghost rows of `variable` along y at one k, or along z at one j, by copying
    /// whole rows, the ghost cells along x included.
    fn fill_rows(&mut self, state: &mut RowsMut<'_, f64>, variable: VariableIndex, axis: RowAxis) {
        let extents = self.layout.shape().extents();
        let extent = match axis {
            RowAxis::AlongY { .. } => extents.along_y,
            RowAxis::AlongZ { .. } => extents.along_z,
        };
        let row_length = self.layout.shape().row_length();
        assert_eq!(CellCount::from_usize(self.scratch.len()), row_length, "the scratch is a row");
        for wrap in wraps(extent) {
            for offset in 0..wrap.ghosts.value() {
                let source_along = CellIndex::new(wrap.source.value() + offset);
                let target_along = CellIndex::new(wrap.target.value() + offset);
                assert!(is_interior(extent, source_along), "a ghost row copies an interior row");
                assert!(!is_interior(extent, target_along), "a ghost row is outside the interior");
                let (source, target) = (axis.position(source_along), axis.position(target_along));
                self.scratch.copy_from_slice(state.as_rows().row(variable, source));
                state.row_mut(variable, target).copy_from_slice(&self.scratch);
            }
        }
    }
}

/// The axis along which `PeriodicFill::fill_rows` copies rows, with the position along the other
/// axis that stays fixed.
#[derive(Clone, Copy, Debug)]
enum RowAxis {
    /// Rows at different j, at this k.
    AlongY {
        /// The fixed position along z.
        along_z: CellIndex,
    },
    /// Rows at different k, at this j.
    AlongZ {
        /// The fixed position along y.
        along_y: CellIndex,
    },
}

impl RowAxis {
    /// The row at `along` on this axis, at the fixed position along the other.
    const fn position(self, along: CellIndex) -> RowPosition {
        match self {
            Self::AlongY { along_z } => RowPosition { along_y: along, along_z },
            Self::AlongZ { along_y } => RowPosition { along_y, along_z: along },
        }
    }
}

/// Fills the ghost cells at both ends of one row, periodic along x. A row along an inactive
/// x axis has no ghost cells and is left as it is.
fn fill_along_x(row: &mut [f64], extent: AxisExtent) {
    let row_length = CellCount::from_usize(row.len());
    assert_eq!(row_length.value(), extent.interior.value() + 2 * extent.ghosts.value(), "a row");
    if extent.ghosts.value() == 0 {
        return;
    }
    for wrap in wraps(extent) {
        let source_end = CellIndex::new(wrap.source.value() + wrap.ghosts.value());
        assert!(is_interior(extent, wrap.source), "the ghosts copy interior cells");
        assert!(source_end.value() <= row_length.value(), "the source lies within the row");
        let target_end = wrap.target.value() + wrap.ghosts.value();
        assert!(target_end <= row_length.value(), "the ghosts lie within the row");
        row.copy_within(wrap.source.to_usize()..source_end.to_usize(), wrap.target.to_usize());
    }
}

/// The two sides of an axis: the low ghost cells, which copy the last interior cells, and the
/// high ones, which copy the first. An axis without ghost cells has nothing to copy.
fn wraps(extent: AxisExtent) -> [Wrap; 2] {
    let (interior, ghosts) = (extent.interior.value(), extent.ghosts.value());
    assert!(interior >= ghosts, "each ghost layer copies interior cells only");
    let low =
        Wrap { target: CellIndex::new(0), source: CellIndex::new(interior), ghosts: extent.ghosts };
    let high = Wrap {
        target: CellIndex::new(ghosts + interior),
        source: CellIndex::new(ghosts),
        ghosts: extent.ghosts,
    };
    [low, high]
}

/// Returns true if `position` along an axis of `extent` is an interior cell, not a ghost cell.
fn is_interior(extent: AxisExtent, position: CellIndex) -> bool {
    let (ghosts, interior) = (extent.ghosts.value(), extent.interior.value());
    position.value() >= ghosts && position.value() < ghosts + interior
}

/// The positions of the interior cells along an axis.
fn interior_positions(extent: AxisExtent) -> impl Iterator<Item = CellIndex> {
    let ghosts = extent.ghosts.value();
    assert!(extent.interior.value() > 0, "every axis has an interior cell");
    extent.interior.indices().map(move |interior| CellIndex::new(ghosts + interior.value()))
}

/// The positions of every cell along an axis, ghost cells included.
fn all_positions(extent: AxisExtent) -> impl Iterator<Item = CellIndex> {
    let cells = extent.interior.value() + 2 * extent.ghosts.value();
    CellCount::new(cells).indices()
}

/// The indices of `variables` variables.
fn variable_indices(variables: VariableCount) -> impl Iterator<Item = VariableIndex> {
    assert!(variables.value() > 0, "a block holds at least one variable");
    (0..variables.value()).map(VariableIndex::new)
}

#[cfg(test)]
mod tests {
    use base::index::{CellCount, CellIndex};
    use base::rows::{RowPosition, Rows, VariableCount, VariableIndex};

    use super::PeriodicFill;
    use crate::block::{AxisGeometry, BlockLayout, BlockMut, Geometry, InteriorCells};

    /// Ghost cells on each side of an active axis.
    const GHOSTS: u32 = 2;

    /// Variables of every test block.
    const VARIABLES: u32 = 2;

    /// Blocks with `counts` interior cells along x, y and z.
    fn layout(counts: [u32; 3]) -> BlockLayout {
        let [along_x, along_y, along_z] = counts.map(CellCount::new);
        let interior = InteriorCells { row: along_x, along_y, along_z };
        BlockLayout::new(interior, CellCount::new(GHOSTS), VariableCount::new(VARIABLES))
    }

    /// Any valid geometry: the fill does not read it.
    fn geometry() -> Geometry {
        let axis = AxisGeometry { origin: 0.0, spacing: 0.2 };
        Geometry { row: axis, along_y: axis, along_z: axis }
    }

    /// Every variable and cell of a box of `counts` cells along x, y and z, i fastest.
    fn cells(counts: [u32; 3]) -> impl Iterator<Item = (u32, [u32; 3])> {
        let [along_x, along_y, along_z] = counts;
        let plane = along_x * along_y;
        (0..VARIABLES * plane * along_z).map(move |number| {
            let cell = [
                number.rem_euclid(along_x),
                number.div_euclid(along_x).rem_euclid(along_y),
                number.div_euclid(plane).rem_euclid(along_z),
            ];
            (number.div_euclid(plane * along_z), cell)
        })
    }

    /// The value of interior cell `cell` of `variable`, counted from the first interior cell:
    /// its digits are v, k, j and i, so that no two cells share it.
    fn label(variable: u32, cell: [u32; 3]) -> f64 {
        let [along_x, along_y, along_z] = cell;
        f64::from(((variable * 10 + along_z) * 10 + along_y) * 10 + along_x)
    }

    /// The value of `variable` at `position` along x, y and z, ghost cells included.
    fn value_at(rows: &Rows<'_, f64>, variable: u32, position: [u32; 3]) -> f64 {
        let [along_x, along_y, along_z] = position.map(CellIndex::new);
        let row = rows.row(VariableIndex::new(variable), RowPosition { along_y, along_z });
        row[along_x.to_usize()]
    }

    /// A block of `layout` that is NaN but for its interior, written with labels, after the
    /// periodic fill.
    fn filled(layout: BlockLayout) -> Vec<f64> {
        let mut values = vec![f64::NAN; layout.values().to_usize()];
        let extents = layout.shape().extents();
        let axes = [extents.row, extents.along_y, extents.along_z];
        let mut block = BlockMut::new(layout, geometry(), &mut values);
        for (variable, cell) in cells(axes.map(|extent| extent.interior.value())) {
            let [along_x, along_y, along_z] =
                [0, 1, 2].map(|axis| CellIndex::new(cell[axis] + axes[axis].ghosts.value()));
            let variable_index = VariableIndex::new(variable);
            let row = block.state_mut().row_mut(variable_index, RowPosition { along_y, along_z });
            row[along_x.to_usize()] = label(variable, cell);
        }
        PeriodicFill::new(layout).fill(&mut block);
        values
    }

    // Goal: along each axis, the low ghost cells hold the last interior cells and the high ghost
    // cells the first, in order, and the interior is unchanged. Method: 1D blocks of 5 interior
    // cells and 2 ghost cells per side along x, y and z in turn, with 2 variables; along the
    // axis, the 9 cells hold the labels of interior cells 3, 4 | 0, 1, 2, 3, 4 | 0, 1.
    #[test]
    fn periodic_fill_wraps_both_ends() {
        let wrapped = [3, 4, 0, 1, 2, 3, 4, 0, 1];
        for axis in 0..3 {
            let (mut interior, mut total) = ([1; 3], [1; 3]);
            (interior[axis], total[axis]) = (5, 9);
            let layout = layout(interior);
            let values = filled(layout);
            let rows = Rows::new(layout.shape(), layout.variables(), &values);
            let mut checked = 0;
            for (variable, position) in cells(total) {
                let mut cell = [0; 3];
                cell[axis] = wrapped[CellIndex::new(position[axis]).to_usize()];
                let value = value_at(&rows, variable, position);
                assert_eq!(value, label(variable, cell), "axis {axis} at {position:?}");
                checked += 1;
            }
            assert_eq!(checked, VARIABLES * 9, "every cell along the axis is checked");
        }
    }

    /// Asserts that after the fill, every value of a block with `interior` cells is finite and
    /// is the label of its periodic image: along an axis of n interior cells and g ghost cells
    /// per side, the cell at position p holds interior cell (p + n − g) mod n.
    fn assert_periodic(interior: [u32; 3]) {
        let layout = layout(interior);
        let values = filled(layout);
        assert!(values.iter().all(|value| value.is_finite()), "every value is written");
        let extents = layout.shape().extents();
        let ghosts =
            [extents.row, extents.along_y, extents.along_z].map(|axis| axis.ghosts.value());
        let total = [0, 1, 2].map(|axis| interior[axis] + 2 * ghosts[axis]);
        let rows = Rows::new(layout.shape(), layout.variables(), &values);
        let mut checked = 0;
        for (variable, position) in cells(total) {
            let cell = [0, 1, 2].map(|axis| {
                (position[axis] + interior[axis] - ghosts[axis]).rem_euclid(interior[axis])
            });
            let value = value_at(&rows, variable, position);
            assert_eq!(value, label(variable, cell), "{interior:?} at {position:?}");
            checked += 1;
        }
        assert_eq!(checked, VARIABLES * total.iter().product::<u32>(), "every value is checked");
    }

    // Goal: every ghost cell, edges and corners included, is written, with the value of its
    // periodic image. Method: a 3D block of 3 × 4 × 5 interior cells with 2 ghost cells per
    // side, NaN before the fill, checked cell by cell by `assert_periodic`.
    #[test]
    fn every_ghost_cell_is_written() {
        assert_periodic([3, 4, 5]);
    }

    // Goal: as `every_ghost_cell_is_written`, where an axis has exactly as many interior cells
    // as ghost cells, the smallest that `BlockLayout::new` accepts: there the low ghosts copy
    // the whole interior, and so do the high ones. Method: a 2D block of 2 × 3 interior cells
    // and 2 ghost cells per side, and a 1D one of 2 cells along z.
    #[test]
    fn a_ghost_width_equal_to_the_interior_wraps() {
        assert_periodic([2, 3, 1]);
        assert_periodic([1, 1, 2]);
    }

    // Goal: a fill built for one layout refuses a block of another, whose extents it would
    // wrap wrongly. Method: a fill for 5 cells along x, and a block of 6.
    #[test]
    #[should_panic(expected = "the block has the fill's layout")]
    fn a_block_of_another_layout_is_rejected() {
        let mut fill = PeriodicFill::new(layout([5, 1, 1]));
        let other = layout([6, 1, 1]);
        let mut values = vec![0.0; other.values().to_usize()];
        let mut block = BlockMut::new(other, geometry(), &mut values);
        fill.fill(&mut block);
        unreachable!("fill must panic, not fill {block:?}");
    }
}
