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
//! Every position here is at most n + 2g along its axis. `BlockLayout::new` asserts that a
//! block's values fit in `u32`, and n + 2g is a factor of them, so the sums of interior and
//! ghost cells cannot overflow.

use base::index::{CellCount, CellIndex};
use base::rows::{AxisExtent, Extents, RowPosition, RowsMut, VariableCount, VariableIndex};

use crate::block::{BlockLayout, BlockMut};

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

    use super::{Axis, Face, OutflowFill, PeriodicFill, Side};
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
}
