//! Ghost cells and how they are filled (ADR-0038).
//!
//! The ghost cells of a block belong to its six faces ([`Face`]), and each boundary has a fill
//! that writes one face's from the block's own interior. Along an axis of n interior cells and g
//! ghost cells per side, interior cell i sits at position g + i (`base::rows`):
//!
//! - [`PeriodicFill`] wraps: the block is its own neighbour on both sides. The ghost at position p
//!   < g is interior cell p − g + n, at position p + n, and the ghost at position p ≥ g + n is
//!   interior cell p − g − n, at position p − n.
//! - [`OutflowFill`] extends the state by zero gradient (R. J. `LeVeque`, *Finite Volume Methods
//!   for Hyperbolic Problems*, 2002, § 7.2): every ghost of a face is the interior cell next to it,
//!   at position g on the low side and g + n − 1 on the high one.
//!
//! The faces are filled in the order of [`Face::ALL`]: both along x, then y, then z, each over the
//! rows that the earlier axes completed: x within the interior rows, y over the interior planes in
//! k, and z over every row of a plane. So the edge and corner ghost cells are copies too, and once
//! every face is filled, by either fill, every ghost cell is written before the step reads it
//! (`TIGER_STYLE.md`, Ghost cells and buffer bleeds).
//!
//! A domain of several blocks is filled by [`Exchange`], in the same order of axes and over the
//! same rows: a block's ghost cells across a face are its neighbour's cells next to that face, the
//! neighbour's ghost cells along the earlier axes included.
//! [`PeriodicFill`] is for a single block, and [`OutflowFill`] fills the faces that have no
//! neighbour.
//!
//! Every position here is at most n + 2g along its axis. `BlockLayout::new` asserts that a
//! block's values fit in `u32`, and n + 2g is a factor of them, so the sums of interior and
//! ghost cells cannot overflow.

use base::index::{CellCount, CellIndex};
use base::rows::{AxisExtent, Extents, RowPosition, RowsMut, VariableCount, VariableIndex};

use crate::block::{BlockLayout, BlockMut};

mod exchange;

pub use exchange::{Exchange, layer_pack, layer_unpack, layer_values};

/// An axis of a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// The axis along a row, i.
    AlongX,
    /// The axis across the rows of a plane, j.
    AlongY,
    /// The axis across planes, k.
    AlongZ,
}

/// A side of a block along an axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// The side below the first interior cell.
    Low,
    /// The side above the last interior cell.
    High,
}

/// A face of a block. A face across an inactive axis has no ghost cells, and filling it changes
/// nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Face {
    /// The axis that the face lies across.
    pub axis: Axis,
    /// The side of the block that the face is on.
    pub side: Side,
}

impl Face {
    /// Every face, in the order in which a block's faces are filled: a fill along y copies the
    /// ghost cells along x of the rows it copies, and one along z those along x and y.
    pub const ALL: [Self; 6] = [
        Self { axis: Axis::AlongX, side: Side::Low },
        Self { axis: Axis::AlongX, side: Side::High },
        Self { axis: Axis::AlongY, side: Side::Low },
        Self { axis: Axis::AlongY, side: Side::High },
        Self { axis: Axis::AlongZ, side: Side::Low },
        Self { axis: Axis::AlongZ, side: Side::High },
    ];

    /// Returns the face on the other side of the block, which is also the face at which the
    /// neighbour across this one touches the block.
    #[must_use]
    pub const fn opposite(self) -> Self {
        let side = match self.side {
            Side::Low => Side::High,
            Side::High => Side::Low,
        };
        Self { axis: self.axis, side }
    }
}

/// Fills the ghost cells of blocks of one layout, periodic along the axis of the face.
#[derive(Debug)]
pub struct PeriodicFill {
    /// The copies within a block of the layout.
    copier: Copier,
}

impl PeriodicFill {
    /// Builds the fill for blocks of `layout`, allocating its scratch row.
    #[must_use]
    pub fn new(layout: BlockLayout) -> Self {
        Self { copier: Copier::new(layout) }
    }

    /// Writes the ghost cells of `face` of `block` from the interior cells at the opposite face.
    /// Every other cell is unchanged. The faces before `face` in [`Face::ALL`] are filled first.
    pub fn fill_face(&mut self, block: &mut BlockMut<'_>, face: Face) {
        let copies = periodic_copies(self.copier.extent(face.axis), face.side);
        self.copier.fill_face(block, face.axis, copies);
    }
}

/// Fills the ghost cells of blocks of one layout by zero gradient: each is a copy of the interior
/// cell next to the face, in every variable.
#[derive(Debug)]
pub struct OutflowFill {
    /// The copies within a block of the layout.
    copier: Copier,
}

impl OutflowFill {
    /// Builds the fill for blocks of `layout`, allocating its scratch row.
    #[must_use]
    pub fn new(layout: BlockLayout) -> Self {
        Self { copier: Copier::new(layout) }
    }

    /// Writes the ghost cells of `face` of `block` from the interior cells next to that face.
    /// Every other cell is unchanged. The faces before `face` in [`Face::ALL`] are filled first.
    pub fn fill_face(&mut self, block: &mut BlockMut<'_>, face: Face) {
        let copies = outflow_copies(self.copier.extent(face.axis), face.side);
        self.copier.fill_face(block, face.axis, copies);
    }
}

/// Where the ghost cells of one face come from, as positions along the face's axis: ghost
/// `target + q` copies interior cell `source + q source_step`, for q from 0 to `ghosts` − 1.
#[derive(Clone, Copy, Debug)]
struct GhostCopies {
    /// The first ghost cell on this side.
    target: CellIndex,
    /// The interior cell that the first ghost cell copies.
    source: CellIndex,
    /// The cells between the sources of two ghost cells next to each other: 1 to copy consecutive
    /// cells, 0 to copy one cell into every ghost cell.
    source_step: u32,
    /// The ghost cells on this side.
    ghosts: CellCount,
}

impl GhostCopies {
    /// The source and the target of ghost cell `offset` of this side of an axis of `extent`.
    fn positions(self, extent: AxisExtent, offset: u32) -> (CellIndex, CellIndex) {
        assert!(offset < self.ghosts.value(), "a side has {:?} ghost cells", self.ghosts);
        assert!(self.source_step <= 1, "ghost cells copy consecutive cells, or one cell");
        let source = CellIndex::new(self.source.value() + offset * self.source_step);
        let target = CellIndex::new(self.target.value() + offset);
        assert!(is_interior(extent, source), "a ghost cell copies an interior cell");
        assert!(!is_interior(extent, target), "a ghost cell is outside the interior");
        (source, target)
    }
}

/// Copies cells of blocks of one layout into their ghost cells, one face at a time.
///
/// It holds one row of scratch space, allocated at init, to copy a row of a block to another
/// row of the same block.
#[derive(Debug)]
struct Copier {
    /// The layout of the blocks it fills.
    layout: BlockLayout,
    /// A copy of the row being moved: one row length of values.
    scratch: Box<[f64]>,
}

impl Copier {
    /// Builds the copier for blocks of `layout`, allocating its scratch row.
    fn new(layout: BlockLayout) -> Self {
        let row_length = layout.shape().row_length();
        assert!(row_length.value() > 0, "a row holds at least one cell");
        let Extents { row, along_y, along_z } = layout.shape().extents();
        // #[gamma::skip(collection.reverse_array, reason = "`BlockLayout::new` ensures it")]
        for extent in [row, along_y, along_z] {
            assert!(extent.interior >= extent.ghosts, "each ghost layer copies interior cells");
        }
        let scratch = vec![f64::NAN; row_length.to_usize()].into_boxed_slice();
        let copier = Self { layout, scratch };
        assert_eq!(CellCount::from_usize(copier.scratch.len()), row_length, "a row of scratch");
        copier
    }

    /// The cells along `axis`.
    const fn extent(&self, axis: Axis) -> AxisExtent {
        let extents = self.layout.shape().extents();
        match axis {
            Axis::AlongX => extents.row,
            Axis::AlongY => extents.along_y,
            Axis::AlongZ => extents.along_z,
        }
    }

    /// Writes the ghost cells that `copies` names along `axis`, in every variable of `block`.
    fn fill_face(&mut self, block: &mut BlockMut<'_>, axis: Axis, copies: GhostCopies) {
        assert_eq!(block.layout(), self.layout, "the block has the fill's layout");
        let extents = self.layout.shape().extents();
        let state = block.state_mut();
        assert_eq!(state.shape(), self.layout.shape(), "the state has the fill's shape");
        assert_eq!(copies.ghosts, self.extent(axis).ghosts, "the copies are the axis's");
        match axis {
            Axis::AlongX => self.fill_cells(state, copies),
            Axis::AlongY => {
                for along_z in interior_positions(extents.along_z) {
                    self.fill_rows(state, RowAxis::AlongY { along_z }, copies);
                }
            }
            Axis::AlongZ => {
                for along_y in all_positions(extents.along_y) {
                    self.fill_rows(state, RowAxis::AlongZ { along_y }, copies);
                }
            }
        }
    }

    /// Fills the ghost cells along x of every variable, in every interior row.
    fn fill_cells(&self, state: &mut RowsMut<'_, f64>, copies: GhostCopies) {
        let row_length = self.layout.shape().row_length();
        let ghosts_end = copies.target.value() + copies.ghosts.value();
        assert!(ghosts_end <= row_length.value(), "the ghost cells lie within a row");
        let sources_end = copies.source.value() + copies.ghosts.value();
        assert!(sources_end <= row_length.value(), "the cells they copy lie within the row");
        for variable in variable_indices(self.layout.variables()) {
            // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
            fill_along_x(state, variable, copies);
        }
    }

    /// Fills the ghost rows of every variable along y at one k, or along z at one j, by copying
    /// whole rows, the ghost cells along x included.
    fn fill_rows(&mut self, state: &mut RowsMut<'_, f64>, axis: RowAxis, copies: GhostCopies) {
        let extent = match axis {
            RowAxis::AlongY { .. } => self.extent(Axis::AlongY),
            RowAxis::AlongZ { .. } => self.extent(Axis::AlongZ),
        };
        let row_length = self.layout.shape().row_length();
        assert_eq!(CellCount::from_usize(self.scratch.len()), row_length, "the scratch is a row");
        assert_eq!(copies.ghosts, extent.ghosts, "every ghost row of the side is copied");
        for variable in variable_indices(self.layout.variables()) {
            for offset in 0..copies.ghosts.value() {
                let (source, target) = copies.positions(extent, offset);
                self.scratch.copy_from_slice(state.as_rows().row(variable, axis.position(source)));
                state.row_mut(variable, axis.position(target)).copy_from_slice(&self.scratch);
            }
        }
    }
}

/// The axis along which `Copier::fill_rows` copies rows, with the position along the other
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

/// Fills the ghost cells of `variable` on one side of x, in every interior row. Rows along an
/// inactive x axis have no ghost cells and are left as they are.
fn fill_along_x(state: &mut RowsMut<'_, f64>, variable: VariableIndex, copies: GhostCopies) {
    let Extents { row: extent, along_y: extent_y, along_z: extent_z } = state.shape().extents();
    assert_eq!(copies.ghosts, extent.ghosts, "every ghost cell of the side is copied");
    for along_z in interior_positions(extent_z) {
        for along_y in interior_positions(extent_y) {
            let row = state.row_mut(variable, RowPosition { along_y, along_z });
            for offset in 0..copies.ghosts.value() {
                let (source, target) = copies.positions(extent, offset);
                row.copy_within(source.to_usize()..=source.to_usize(), target.to_usize());
            }
        }
    }
}

/// The periodic copies of one side of an axis: the low ghost cells copy the last interior cells,
/// and the high ones the first, in order.
fn periodic_copies(extent: AxisExtent, side: Side) -> GhostCopies {
    let (interior, ghosts) = (extent.interior.value(), extent.ghosts.value());
    assert!(interior >= ghosts, "each ghost layer copies interior cells only");
    let (target, source) = match side {
        Side::Low => (0, interior),
        Side::High => (ghosts + interior, ghosts),
    };
    assert!(source >= ghosts, "the first ghost cell copies an interior cell");
    assert!(source + ghosts <= ghosts + interior, "the last ghost cell copies an interior cell");
    GhostCopies {
        target: CellIndex::new(target),
        source: CellIndex::new(source),
        source_step: 1,
        ghosts: extent.ghosts,
    }
}

/// The outflow copies of one side of an axis: every ghost cell copies the interior cell next to
/// the face, the first of the axis on the low side and the last on the high one.
fn outflow_copies(extent: AxisExtent, side: Side) -> GhostCopies {
    let (interior, ghosts) = (extent.interior.value(), extent.ghosts.value());
    assert!(interior > 0, "every axis has an interior cell");
    let (ghost, nearest) = match side {
        Side::Low => (0, ghosts),
        Side::High => (ghosts + interior, ghosts + interior - 1),
    };
    let (target, source) = (CellIndex::new(ghost), CellIndex::new(nearest));
    assert!(is_interior(extent, source), "the cell next to the face is an interior cell");
    GhostCopies { target, source, source_step: 0, ghosts: extent.ghosts }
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

    use super::{
        Axis, Exchange, Face, OutflowFill, PeriodicFill, Side, layer_pack, layer_unpack,
        layer_values,
    };
    use crate::block::{AxisGeometry, Block, BlockLayout, BlockMut, Geometry, InteriorCells};
    use crate::pool::{MemoryBudget, Pool};
    use crate::tree::{BlockNumber, BlockTree, Neighbour, RootGrid, Share, Topology};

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

    /// A block of `layout` that is NaN but for its interior, written with labels, after `fill`
    /// has filled every face of it, in the order of [`Face::ALL`].
    fn filled_by<Fill: FnMut(&mut BlockMut<'_>, Face)>(
        layout: BlockLayout,
        mut fill: Fill,
    ) -> Vec<f64> {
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
        for face in Face::ALL {
            fill(&mut block, face);
        }
        values
    }

    /// The values of a block of `layout` after the periodic fill of every face.
    fn filled(layout: BlockLayout) -> Vec<f64> {
        let mut periodic = PeriodicFill::new(layout);
        filled_by(layout, |block, face| periodic.fill_face(block, face))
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
        fill.fill_face(&mut block, Face::ALL[0]);
        unreachable!("fill must panic, not fill {block:?}");
    }

    /// Asserts that every value of a block with `interior` cells, filled into `values`, is the
    /// label of the interior cell that `source` names. `source(axis, along)` gets the value's own
    /// position along the axis, counted from the first interior cell: below 0 in the low ghost
    /// cells, and at least the interior cells of the axis in the high ones.
    fn assert_sources<Source: Fn(usize, i64) -> u32>(
        interior: [u32; 3],
        values: &[f64],
        source: Source,
    ) {
        let layout = layout(interior);
        let extents = layout.shape().extents();
        let ghosts =
            [extents.row, extents.along_y, extents.along_z].map(|axis| axis.ghosts.value());
        let total = [0, 1, 2].map(|axis| interior[axis] + 2 * ghosts[axis]);
        let rows = Rows::new(layout.shape(), layout.variables(), values);
        let mut checked = 0;
        for (variable, position) in cells(total) {
            let cell = [0, 1, 2]
                .map(|axis| source(axis, i64::from(position[axis]) - i64::from(ghosts[axis])));
            let value = value_at(&rows, variable, position);
            assert_eq!(value, label(variable, cell), "{interior:?} at {position:?}");
            checked += 1;
        }
        assert_eq!(checked, VARIABLES * total.iter().product::<u32>(), "every value is checked");
    }

    /// The interior cell of an axis of `interior` cells that is nearest to position `along`,
    /// counted from the first interior cell: the one that an outflow face copies.
    fn nearest(interior: u32, along: i64) -> u32 {
        assert!(interior > 0, "an axis has an interior cell");
        let nearest = along.clamp(0, i64::from(interior) - 1);
        u32::try_from(nearest).expect("an interior cell is counted from 0")
    }

    // Goal: outflow fills every ghost cell of a face, in every variable, with the interior cell
    // next to that face, and keeps the interior. Method: blocks of 5 interior cells along x, y
    // and z in turn, a 3D block of 3 × 4 × 5, whose edge and corner ghost cells copy the nearest
    // interior edge and corner cells, and a 2D block of 2 × 3, whose x axis has as many interior
    // cells as ghost cells per side, each with 2 ghost cells per side and NaN before the fill.
    // Each position holds the label of the interior cell nearest to it along each axis.
    #[test]
    fn outflow_copies_the_interior_cell_next_to_each_face() {
        for interior in [[5, 1, 1], [1, 5, 1], [1, 1, 5], [3, 4, 5], [2, 3, 1]] {
            let mut outflow = OutflowFill::new(layout(interior));
            let values = filled_by(layout(interior), |block, face| outflow.fill_face(block, face));
            assert!(values.iter().all(|value| value.is_finite()), "every value is written");
            assert_sources(interior, &values, |axis, along| nearest(interior[axis], along));
        }
    }

    /// Fills a block with `interior` cells, `open` by outflow and the other faces periodic, and
    /// asserts that a ghost cell beyond `open` copies the nearest interior cell along its axis, and
    /// that every other position holds its periodic image along each axis.
    fn assert_open(interior: [u32; 3], open: Face) {
        let mut periodic = PeriodicFill::new(layout(interior));
        let mut outflow = OutflowFill::new(layout(interior));
        let values = filled_by(layout(interior), |block, face| {
            if face == open {
                outflow.fill_face(block, face);
            } else {
                periodic.fill_face(block, face);
            }
        });
        assert!(values.iter().all(|value| value.is_finite()), "every value is written");
        assert_sources(interior, &values, |axis, along| {
            let cells = i64::from(interior[axis]);
            let beyond = match open.side {
                Side::Low => along < 0,
                Side::High => along >= cells,
            };
            if [Axis::AlongX, Axis::AlongY, Axis::AlongZ][axis] == open.axis && beyond {
                nearest(interior[axis], along)
            } else {
                u32::try_from(along.rem_euclid(cells)).expect("a cell is counted from 0")
            }
        });
    }

    // Goal: a face is filled by its own boundary, whatever the others': each of the six faces in
    // turn is outflow while the other five are periodic. Method: a 3D block of 3 × 4 × 5, checked
    // cell by cell by `assert_open`. A fill that writes the other side of its axis, or reads the
    // other side's cells, fails.
    #[test]
    fn each_face_is_filled_by_its_own_boundary() {
        for open in Face::ALL {
            let same = Face::ALL.iter().filter(|face| **face == open).count();
            assert_eq!(same, 1, "each face is listed once: {open:?}");
            assert_open([3, 4, 5], open);
        }
    }

    // Goal: copies along x whose sources run past the end of the row are refused before the loop
    // over the rows, which would name the ghost cell and not the row. Method: rows of 5 interior
    // cells and 2 ghost cells on each side, and copies from position 8, the row's last, on.
    #[test]
    #[should_panic(expected = "the cells they copy lie within the row")]
    fn sources_past_the_end_of_the_row_are_rejected() {
        let layout = layout([5, 1, 1]);
        let mut values = vec![0.0; layout.values().to_usize()];
        let mut block = BlockMut::new(layout, geometry(), &mut values);
        let copies = super::GhostCopies {
            target: CellIndex::new(0),
            source: CellIndex::new(8),
            source_step: 1,
            ghosts: CellCount::new(GHOSTS),
        };
        super::Copier::new(layout).fill_cells(block.state_mut(), copies);
        unreachable!("fill_cells must panic, not fill {block:?}");
    }

    /// The axes, in the order in which they are filled.
    const AXES: [Axis; 3] = [Axis::AlongX, Axis::AlongY, Axis::AlongZ];

    /// Domains and blocks that divide them, in cells along x, y and z: along each axis alone, with
    /// blocks as narrow as the ghost width among them, in every plane, and in 3D, once with a
    /// single block along y.
    const SPLITS: [([u32; 3], [u32; 3]); 8] = [
        ([12, 1, 1], [4, 1, 1]),
        ([1, 9, 1], [1, 3, 1]),
        ([1, 1, 4], [1, 1, 2]),
        ([6, 8, 1], [2, 4, 1]),
        ([6, 1, 8], [3, 1, 2]),
        ([1, 6, 6], [1, 2, 3]),
        ([6, 4, 8], [2, 4, 4]),
        ([6, 6, 6], [2, 3, 2]),
    ];

    /// A domain of `domain` cells, periodic or bounded on every face, in blocks of `block` cells.
    fn tree(domain: [u32; 3], block: [u32; 3], topology: Topology) -> BlockTree {
        let interior = |counts: [u32; 3]| {
            let [row, along_y, along_z] = counts.map(CellCount::new);
            InteriorCells { row, along_y, along_z }
        };
        let grid = RootGrid {
            domain: interior(domain),
            block: interior(block),
            geometry: geometry(),
            topology,
        };
        BlockTree::new(grid).unwrap()
    }

    /// The cells of a block or a domain along x, y and z.
    fn counts(cells: InteriorCells) -> [u32; 3] {
        [cells.row, cells.along_y, cells.along_z].map(CellCount::value)
    }

    /// Every block of `tree`, in order.
    fn every_block(tree: &BlockTree) -> Vec<BlockNumber> {
        tree.range(Share { member: 0, members: 1 }).numbers().collect()
    }

    /// The value of cell `cell` of a domain of `domain` cells in `variable`: its place among all
    /// of them, counted from 1, so that no two are equal.
    fn numbered(domain: [u32; 3], variable: u32, cell: [u32; 3]) -> f64 {
        let inside = cell.iter().zip(domain).all(|(&along, cells)| along < cells);
        assert!(inside, "{cell:?} is a cell of the domain of {domain:?}");
        let row = (variable * domain[2] + cell[2]) * domain[1] + cell[1];
        f64::from(1 + row * domain[0] + cell[0])
    }

    /// Interior and ghost cells per side of a block of `layout`, each along x, y and z.
    fn extents_of(layout: BlockLayout) -> ([u32; 3], [u32; 3]) {
        let extents = layout.shape().extents();
        let axes = [extents.row, extents.along_y, extents.along_z];
        (axes.map(|axis| axis.interior.value()), axes.map(|axis| axis.ghosts.value()))
    }

    /// Every variable and position of a block of `layout`, ghost cells included, in the order of
    /// its values.
    fn positions(layout: BlockLayout) -> impl Iterator<Item = (u32, [u32; 3])> {
        let (interior, ghosts) = extents_of(layout);
        cells([0, 1, 2].map(|axis| interior[axis] + 2 * ghosts[axis]))
    }

    /// Sets each interior cell of `block`, whose first one is the domain's cell `first`, to that
    /// cell's number in a domain of `domain` cells, and each ghost cell to NaN.
    fn number_cells(block: &mut BlockMut<'_>, first: [u32; 3], domain: [u32; 3]) {
        let (interior, ghosts) = extents_of(block.layout());
        for (variable, position) in positions(block.layout()) {
            let inside = (0..3).all(|axis| {
                (ghosts[axis]..ghosts[axis] + interior[axis]).contains(&position[axis])
            });
            let value = if inside {
                let cell = [0, 1, 2].map(|axis| first[axis] + position[axis] - ghosts[axis]);
                numbered(domain, variable, cell)
            } else {
                f64::NAN
            };
            let [along_x, along_y, along_z] = position.map(CellIndex::new);
            let place = RowPosition { along_y, along_z };
            let row = block.state_mut().row_mut(VariableIndex::new(variable), place);
            row[along_x.to_usize()] = value;
        }
    }

    /// A pool whose slots hold `blocks` of `tree`, in this order, with numbered interior cells
    /// and NaN in every ghost cell.
    fn numbered_pool(tree: &BlockTree, blocks: &[BlockNumber]) -> Pool {
        let layout = layout(counts(tree.grid().block));
        let slots = u64::try_from(blocks.len()).unwrap();
        let bytes = slots * 8 * u64::from(layout.values().value());
        let mut pool = Pool::new(layout, MemoryBudget { bytes }).unwrap();
        for (place, &number) in (0..).zip(blocks) {
            let slot = pool.take(tree.geometry(number)).unwrap();
            assert_eq!(slot.value(), place, "the blocks take the slots in order");
        }
        for ((_, mut block), &number) in pool.blocks_mut().zip(blocks) {
            let first = tree.first_cell(number).map(CellIndex::value);
            number_cells(&mut block, first, counts(tree.grid().domain));
        }
        pool
    }

    /// The values of one block over the whole domain of `tree`, with numbered interior cells and
    /// ghost cells from `PeriodicFill` or `OutflowFill`.
    fn one_block(tree: &BlockTree) -> Vec<f64> {
        let domain = counts(tree.grid().domain);
        let layout = layout(domain);
        let (mut periodic, mut outflow) = (PeriodicFill::new(layout), OutflowFill::new(layout));
        let mut values = vec![f64::NAN; layout.values().to_usize()];
        let mut block = BlockMut::new(layout, geometry(), &mut values);
        number_cells(&mut block, [0; 3], domain);
        for face in Face::ALL {
            match tree.grid().topology {
                Topology::Periodic => periodic.fill_face(&mut block, face),
                Topology::Bounded => outflow.fill_face(&mut block, face),
            }
        }
        assert!(values.iter().all(|value| value.is_finite()), "every value is written");
        values
    }

    /// Asserts that every cell of every block of `pool`, ghost cells included, has the bits of
    /// the same cell of one block over the domain of `tree`. The slots of `pool` hold `blocks`.
    fn assert_matches_one_block(tree: &BlockTree, pool: &Pool, blocks: &[BlockNumber]) {
        let whole = one_block(tree);
        let whole_layout = layout(counts(tree.grid().domain));
        let whole_rows = Rows::new(whole_layout.shape(), whole_layout.variables(), &whole);
        let mut checked = 0;
        for ((_, block), &number) in pool.blocks().zip(blocks) {
            let first = tree.first_cell(number).map(CellIndex::value);
            for (variable, position) in positions(pool.layout()) {
                let of_domain = [0, 1, 2].map(|axis| first[axis] + position[axis]);
                let expected = value_at(&whole_rows, variable, of_domain);
                let value = value_at(&block.state(), variable, position);
                let place = (tree.grid(), number, position);
                assert_eq!(value.to_bits(), expected.to_bits(), "{value} at {place:?}");
                checked += 1;
            }
        }
        let expected = pool.taken().value() * pool.layout().values().value();
        assert_eq!(checked, expected, "every value of every block is checked");
    }

    /// Fills the ghost cells of `pool`, whose slots hold `blocks`, all of the blocks of `tree`,
    /// with outflow at the boundary.
    fn exchange_all(tree: &BlockTree, pool: &mut Pool, blocks: &[BlockNumber]) {
        let mut exchange = Exchange::new(tree, pool, blocks);
        let mut outflow = OutflowFill::new(pool.layout());
        for axis in AXES {
            exchange.fill_axis(pool, axis, |block, face, beyond| {
                assert_eq!(beyond, Neighbour::Boundary, "every block is in the pool");
                outflow.fill_face(block, face);
            });
        }
    }

    // Goal: after the exchange, every ghost cell of every block, edges and corners included, has
    // the bits that one block over the whole domain has there, and the interior is unchanged.
    // Method: the domains of `SPLITS` with a different number in each cell, periodic and with
    // outflow, against one block filled by `PeriodicFill` or `OutflowFill`, which the tests above
    // check against the cells they copy.
    #[test]
    fn every_ghost_cell_matches_that_of_one_block_over_the_domain() {
        for (domain, block) in SPLITS {
            for topology in [Topology::Periodic, Topology::Bounded] {
                let tree = tree(domain, block, topology);
                let blocks = every_block(&tree);
                let mut pool = numbered_pool(&tree, &blocks);
                exchange_all(&tree, &mut pool, &blocks);
                assert_matches_one_block(&tree, &pool, &blocks);
            }
        }
    }

    // Goal: the edge and corner ghost cells fill in the turns of the axes, from the layers of face
    // neighbours: a ghost cell is written in the turn of the last axis along which it lies outside
    // the interior, and then holds its periodic image, a cell of a block that touches this one
    // only at an edge or a corner. Method: 3 × 3 × 3 blocks of 2³ cells, periodic, so that all 26
    // blocks around each are different, NaN before the exchange, and every cell checked after
    // each turn.
    #[test]
    fn edges_and_corners_fill_from_face_neighbours() {
        let domain = [6; 3];
        let tree = tree(domain, [2; 3], Topology::Periodic);
        let blocks = every_block(&tree);
        let mut pool = numbered_pool(&tree, &blocks);
        let mut exchange = Exchange::new(&tree, &pool, &blocks);
        for axis in AXES {
            exchange.fill_axis(&mut pool, axis, |block, face, beyond| {
                unreachable!("{beyond:?} across {face:?} of {block:?}, in a periodic domain")
            });
            for ((_, block), &number) in pool.blocks().zip(&blocks) {
                assert_filled_up_to(axis, &block, tree.first_cell(number).map(CellIndex::value));
            }
        }
    }

    /// Asserts that `block`, of 2³ cells of a periodic domain of 6³ from the cell `first` on,
    /// holds the periodic image in each cell that lies outside the interior along no axis after
    /// `last`, and NaN in every other cell.
    fn assert_filled_up_to(last: Axis, block: &Block<'_>, first: [u32; 3]) {
        let turn = AXES.iter().position(|&axis| axis == last).unwrap();
        let (mut filled, mut corners) = (0, 0);
        for (variable, position) in positions(block.layout()) {
            let outside = position.map(|along| !(GHOSTS..GHOSTS + 2).contains(&along));
            let value = value_at(&block.state(), variable, position);
            if (turn + 1..3).any(|later| outside[later]) {
                assert!(!value.is_finite(), "{value} at {position:?} before its turn");
                continue;
            }
            let image =
                [0, 1, 2].map(|axis| (first[axis] + position[axis] + 6 - GHOSTS).rem_euclid(6));
            assert_eq!(value, numbered([6; 3], variable, image), "{first:?} at {position:?}");
            filled += 1;
            corners += u32::from(outside == [true; 3]);
        }
        let expected = [(6 * 2 * 2, 0), (6 * 6 * 2, 0), (6 * 6 * 6, 4 * 4 * 4)];
        let (cells, corner_cells) = expected[turn];
        assert_eq!(filled, VARIABLES * cells, "the filled cells after {last:?}");
        assert_eq!(corners, VARIABLES * corner_cells, "the corner cells after {last:?}");
    }

    /// `blocks` in an order that a fixed linear congruential sequence draws (Fisher and Yates).
    /// Its seed is one that moves every block of each domain of `SPLITS`.
    fn shuffled(blocks: &[BlockNumber]) -> Vec<BlockNumber> {
        let mut order = blocks.to_vec();
        let mut generator = 116_u64;
        for last in (1..order.len()).rev() {
            generator = generator.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let choices = u64::try_from(last + 1).unwrap();
            let chosen = (generator >> 32).rem_euclid(choices);
            order.swap(last, usize::try_from(chosen).unwrap());
        }
        order
    }

    /// The bits of every value of each block of `pool`, by the block's number. The slots of
    /// `pool` hold `blocks`.
    fn bits_by_number(pool: &Pool, blocks: &[BlockNumber]) -> Vec<(BlockNumber, Vec<u64>)> {
        let bits = |block: &Block<'_>| {
            let value = |(variable, position)| value_at(&block.state(), variable, position);
            positions(block.layout()).map(value).map(f64::to_bits).collect()
        };
        let mut by_number: Vec<(BlockNumber, Vec<u64>)> =
            pool.blocks().zip(blocks).map(|((_, block), &number)| (number, bits(&block))).collect();
        by_number.sort_unstable();
        by_number
    }

    // Goal: the ghost cells do not depend on the order in which the blocks are processed
    // (ADR-0038, point 6). Method: the exchange walks a pool in the order of its slots, so the
    // blocks take the slots once in the tree's order and once in an order shuffled from a fixed
    // seed, in which every block has another slot, for each domain of `SPLITS`, periodic and with
    // outflow. Each block ends with the same bits, which are those of one block over the domain.
    #[test]
    fn a_shuffled_block_order_fills_the_same_bits() {
        for (domain, block) in SPLITS {
            for topology in [Topology::Periodic, Topology::Bounded] {
                let tree = tree(domain, block, topology);
                let blocks = every_block(&tree);
                let order = shuffled(&blocks);
                let moved = order.iter().zip(&blocks).all(|(left, right)| left != right);
                assert!(moved, "the shuffle moves every block: {order:?}");
                let mut in_order = numbered_pool(&tree, &blocks);
                let mut in_disorder = numbered_pool(&tree, &order);
                exchange_all(&tree, &mut in_order, &blocks);
                exchange_all(&tree, &mut in_disorder, &order);
                assert_matches_one_block(&tree, &in_disorder, &order);
                let expected = bits_by_number(&in_order, &blocks);
                assert_eq!(bits_by_number(&in_disorder, &order), expected, "{:?}", tree.grid());
            }
        }
    }

    /// The value that a copy without a slice gives `position` of a block of `layout`: that of
    /// the cell of `neighbour` that the ghost cell stands for, if it is one of the layer of ghost
    /// cells of `face`, and otherwise its own value in `before`.
    fn copied(layout: BlockLayout, face: Face, neighbour: &[f64], before: &[f64]) -> Vec<f64> {
        let (interior, ghosts) = extents_of(layout);
        let across = AXES.iter().position(|&axis| axis == face.axis).unwrap();
        let rows = Rows::new(layout.shape(), layout.variables(), neighbour);
        let value = |((variable, position), &kept): ((u32, [u32; 3]), &f64)| {
            let within = |axis: usize| {
                (ghosts[axis]..ghosts[axis] + interior[axis]).contains(&position[axis])
            };
            let mut there = position;
            let beyond = match face.side {
                Side::Low => {
                    there[across] += interior[across];
                    position[across] < ghosts[across]
                }
                Side::High => {
                    there[across] = there[across].saturating_sub(interior[across]);
                    position[across] >= ghosts[across] + interior[across]
                }
            };
            let in_layer = beyond && (across + 1..3).all(within);
            if in_layer { value_at(&rows, variable, there) } else { kept }
        };
        positions(layout).zip(before).map(value).collect()
    }

    // Goal: a layer that a block packs into a slice and its neighbour unpacks changes the same
    // cells to the same values as a copy from block to block, ghost cells of the earlier axes
    // included, and `layer_values` is the slice's length. Method: for every face of a 3D block
    // and every active one of blocks in each plane, two blocks with a different value in every
    // cell, ghost cells included, and `copied`, which copies cell by cell. The values of the
    // neighbour increase in the order `[var][k][j][i]`, so those of the slice do too.
    #[test]
    fn a_layer_packed_and_unpacked_equals_a_direct_copy() {
        for interior in [[3, 4, 5], [3, 4, 1], [3, 1, 4], [1, 2, 3], [2, 1, 1]] {
            let layout = layout(interior);
            let values = layout.values().value();
            let neighbour: Vec<f64> = (1..=values).map(f64::from).collect();
            let before: Vec<f64> = neighbour.iter().map(|value| -value).collect();
            let active = Face::ALL.into_iter().filter(|&Face { axis, .. }| {
                interior[AXES.iter().position(|&other| other == axis).unwrap()] > 1
            });
            for face in active {
                let mut layer = vec![f64::NAN; layer_values(layout, face.axis).to_usize()];
                layer_pack(
                    &Block::new(layout, geometry(), &neighbour),
                    face.opposite(),
                    &mut layer,
                );
                assert!(layer.is_sorted_by(|low, high| low < high), "{layer:?} is in order");
                let mut after = before.clone();
                layer_unpack(&mut BlockMut::new(layout, geometry(), &mut after), face, &layer);
                assert_eq!(after, copied(layout, face, &neighbour, &before), "{face:?}");
                let changed = after.iter().zip(&before).filter(|(new, old)| new > old).count();
                assert_eq!(changed, layer.len(), "each value of the layer is used: {face:?}");
            }
        }
    }

    // Goal: the boundary's faces, and no others, are left to the caller, in the turn of their
    // axis, so that the ghost cells they fill along x are copied along y. Method: 2 × 2 blocks of
    // 3 × 2 cells with outflow. The calls of each turn are the tree's boundary faces of its axis.
    // The first block's ghost cells beyond the low x face and above its y face belong to the
    // block above it: NaN after the turn of x, and then that block's outflow values.
    #[test]
    fn an_outflow_face_fills_in_the_turn_of_its_axis() {
        let domain = [6, 4, 1];
        let tree = tree(domain, [3, 2, 1], Topology::Bounded);
        let blocks = every_block(&tree);
        let mut pool = numbered_pool(&tree, &blocks);
        let mut exchange = Exchange::new(&tree, &pool, &blocks);
        let mut outflow = OutflowFill::new(pool.layout());
        let expected_corner = [None, Some(numbered(domain, 1, [0, 2, 0]))];
        for (axis, corner) in [Axis::AlongX, Axis::AlongY].into_iter().zip(expected_corner) {
            let mut calls = Vec::new();
            exchange.fill_axis(&mut pool, axis, |block, face, beyond| {
                assert_eq!(beyond, Neighbour::Boundary, "every block is in the pool");
                calls.push((block.geometry(), face));
                outflow.fill_face(block, face);
            });
            let faces = Face::ALL.into_iter().filter(|face| face.axis == axis);
            let open: Vec<(Geometry, Face)> = faces
                .flat_map(|face| blocks.iter().map(move |&number| (number, face)))
                .filter(|&(number, face)| tree.neighbour(number, face) == Neighbour::Boundary)
                .map(|(number, face)| (tree.geometry(number), face))
                .collect();
            assert_eq!(open.len(), 4, "two blocks touch each side of the domain");
            assert_eq!(calls, open, "the boundary's faces across {axis:?}");
            let (_, first) = pool.blocks().next().unwrap();
            let value = value_at(&first.state(), 1, [0, GHOSTS + 2, 0]);
            let written = value.is_finite().then_some(value);
            assert_eq!(written, corner, "the ghost cell after {axis:?}");
        }
        exchange.fill_axis(&mut pool, Axis::AlongZ, |_, face, _| {
            unreachable!("{face:?} has no ghost cells")
        });
        assert_matches_one_block(&tree, &pool, &blocks);
    }

    // Goal: blocks in several pools get the bits of one block too, when the layers between pools
    // pass through slices: `fill_axis` hands each face of a block whose neighbour is in another
    // pool to its caller, with that neighbour's number. Method: 3 × 2 × 2 blocks, periodic and
    // with outflow, in 1, 3 and 5 pools of contiguous ranges. For each axis, every pool packs the
    // layers that others need, and then every pool fills its blocks.
    #[test]
    fn blocks_in_several_pools_match_one_block() {
        for topology in [Topology::Periodic, Topology::Bounded] {
            let tree = tree([6, 4, 8], [2, 2, 4], topology);
            for members in [1, 3, 5] {
                let shares = (0..members).map(|member| tree.range(Share { member, members }));
                let blocks: Vec<Vec<BlockNumber>> =
                    shares.map(|range| range.numbers().collect()).collect();
                exchange_between(&tree, &blocks);
            }
        }
    }

    /// The layers that blocks pack for blocks of other pools, by the block and the face at which
    /// it packs them.
    type Packed = Vec<((BlockNumber, Face), Vec<f64>)>;

    /// Fills pools that hold the blocks in each of `members`, and checks every cell.
    fn exchange_between(tree: &BlockTree, members: &[Vec<BlockNumber>]) {
        let mut pools: Vec<Pool> = members.iter().map(|own| numbered_pool(tree, own)).collect();
        let mut exchanges: Vec<Exchange> =
            pools.iter().zip(members).map(|(pool, own)| Exchange::new(tree, pool, own)).collect();
        for axis in AXES {
            let layers =
                |(pool, own): (&Pool, &Vec<BlockNumber>)| layers_out(tree, pool, own, axis);
            let packed: Packed = pools.iter().zip(members).flat_map(layers).collect();
            let layer = |other, face: Face| layer_from(&packed, other, face.opposite());
            for (pool, exchange) in pools.iter_mut().zip(&mut exchanges) {
                let mut outflow = OutflowFill::new(pool.layout());
                exchange.fill_axis(pool, axis, |block, face, beyond| match beyond {
                    Neighbour::Block(other) => layer_unpack(block, face, layer(other, face)),
                    Neighbour::Boundary => outflow.fill_face(block, face),
                });
            }
        }
        for (pool, own) in pools.iter().zip(members) {
            assert_matches_one_block(tree, pool, own);
        }
    }

    /// The layers across `axis` that blocks of other pools read from `pool`, whose slots hold
    /// `own`.
    fn layers_out(tree: &BlockTree, pool: &Pool, own: &[BlockNumber], axis: Axis) -> Packed {
        let faces = Face::ALL.into_iter().filter(|face| face.axis == axis);
        let mut layers = Vec::new();
        for (face, ((_, block), &number)) in
            faces.flat_map(|face| pool.blocks().zip(own).map(move |block| (face, block)))
        {
            let beyond = tree.neighbour(number, face);
            if matches!(beyond, Neighbour::Block(other) if !own.contains(&other)) {
                let mut layer = vec![f64::NAN; layer_values(pool.layout(), axis).to_usize()];
                layer_pack(&block, face, &mut layer);
                layers.push(((number, face), layer));
            }
        }
        layers
    }

    /// The layer that `block` packed at `face`.
    fn layer_from(packed: &Packed, block: BlockNumber, face: Face) -> &[f64] {
        let mut found = packed.iter().filter(|(from, _)| *from == (block, face));
        let (_, layer) = found.next().expect("the block packed a layer at the face");
        assert_eq!(found.next(), None, "it packed one layer there");
        layer
    }

    // Goal: a slice that is not exactly one layer long is the caller's bug, which an assertion
    // stops before a cell is copied. Method: one value more than the layer.
    #[test]
    #[should_panic(expected = "the slice holds one layer")]
    fn a_slice_of_another_length_is_rejected() {
        let layout = layout([5, 4, 1]);
        let mut layer = vec![0.0; layer_values(layout, Axis::AlongY).to_usize() + 1];
        let values = vec![0.0; layout.values().to_usize()];
        layer_pack(&Block::new(layout, geometry(), &values), Face::ALL[2], &mut layer);
        unreachable!("layer_pack must panic, not fill {layer:?}");
    }

    // Goal: a layer across an axis without ghost cells is the caller's bug, which an assertion
    // stops. Method: the low z face of a block that is active along x alone, and an empty slice,
    // as long as `layer_values` says.
    #[test]
    #[should_panic(expected = "a layer lies across an active axis")]
    fn a_layer_across_an_inactive_axis_is_rejected() {
        let layout = layout([5, 1, 1]);
        assert_eq!(layer_values(layout, Axis::AlongZ), CellCount::new(0), "no ghost cells");
        let mut values = vec![0.0; layout.values().to_usize()];
        let mut block = BlockMut::new(layout, geometry(), &mut values);
        layer_unpack(&mut block, Face::ALL[4], &[]);
        unreachable!("layer_unpack must panic, not fill {block:?}");
    }

    // Goal: a list of blocks in another order than the pool's slots, with which each block would
    // read wrong neighbours, is the caller's bug, which an assertion stops.
    #[test]
    #[should_panic(expected = "a slot holds the block listed for it")]
    fn blocks_listed_in_another_order_than_the_slots_are_rejected() {
        let tree = tree([6, 1, 1], [2, 1, 1], Topology::Periodic);
        let mut blocks = every_block(&tree);
        let pool = numbered_pool(&tree, &blocks);
        blocks.reverse();
        let exchange = Exchange::new(&tree, &pool, &blocks);
        unreachable!("Exchange::new must panic, not return {exchange:?}");
    }

    // Goal: a block that is in two slots, one of which no neighbour would read, is the caller's
    // bug, which an assertion stops.
    #[test]
    #[should_panic(expected = "each block is listed once")]
    fn a_block_in_two_slots_is_rejected() {
        let tree = tree([6, 1, 1], [2, 1, 1], Topology::Periodic);
        let blocks = [every_block(&tree)[0]; 2];
        let exchange = Exchange::new(&tree, &numbered_pool(&tree, &blocks), &blocks);
        unreachable!("Exchange::new must panic, not return {exchange:?}");
    }

    // Goal: a pool with another number of blocks than the exchange was built for is the caller's
    // bug, which an assertion stops. Method: an exchange for 3 blocks, and a pool with 2 of them.
    #[test]
    #[should_panic(expected = "the pool holds the exchange's blocks")]
    fn a_pool_of_other_blocks_is_rejected() {
        let tree = tree([6, 1, 1], [2, 1, 1], Topology::Periodic);
        let blocks = every_block(&tree);
        let mut exchange = Exchange::new(&tree, &numbered_pool(&tree, &blocks), &blocks);
        let mut fewer = numbered_pool(&tree, &blocks[..2]);
        exchange.fill_axis(&mut fewer, Axis::AlongX, |_, face, _| {
            unreachable!("fill_axis must panic, not ask for {face:?}")
        });
    }
}
