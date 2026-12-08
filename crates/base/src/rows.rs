//! Typed row access into a structure-of-arrays block (ADR-0043).
//!
//! A block stores one array per variable, laid out `[var][k][j][i]` with i fastest: x is the
//! fastest axis, then y, then z, then the variable. A row is the run of cells along x at one
//! (j, k), contiguous in memory. Kernels read a block through rows and through stencils of
//! neighbouring rows along y or z, never by indexing a slice. This is the only place where the
//! offsets of that layout are computed.
//!
//! Positions count every cell of the block, ghost cells included: along an axis with ghost width
//! g and n interior cells, positions 0 to g − 1 are the ghost cells before the interior, g is the
//! first interior cell, and n + 2g − 1 is the last cell. With g = 0, position 0 is the first
//! interior cell and there are no ghost cells.

use core::array;

use crate::index::{CellCount, CellIndex};

/// Position of a variable in a block, counted from zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VariableIndex(u32);

/// Number of variables in a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VariableCount(u32);

impl VariableIndex {
    /// Creates an index from its raw `u32` value.
    #[must_use]
    pub const fn new(value: u32) -> Self {
        Self(value)
    }

    /// Returns the raw `u32` value.
    #[must_use]
    pub const fn value(self) -> u32 {
        self.0
    }
}

impl VariableCount {
    /// Creates a count from its raw `u32` value.
    #[must_use]
    pub const fn new(value: u32) -> Self {
        Self(value)
    }

    /// Returns the raw `u32` value.
    #[must_use]
    pub const fn value(self) -> u32 {
        self.0
    }

    /// Returns true if `variable` addresses one of these variables.
    #[must_use]
    pub const fn contains(self, variable: VariableIndex) -> bool {
        variable.0 < self.0
    }
}

/// The cells of a block along one axis: the interior cells, and the ghost cells on each side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AxisExtent {
    /// Interior cells along the axis, at least one.
    pub interior: CellCount,
    /// Ghost cells on each side of the interior: zero along an axis with no neighbours to read.
    pub ghosts: CellCount,
}

/// One extent per axis. Named fields, so that the axes cannot be mixed up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Extents {
    /// Along x: the cells of a row.
    pub row: AxisExtent,
    /// Along y.
    pub along_y: AxisExtent,
    /// Along z.
    pub along_z: AxisExtent,
}

/// The axis along which a stencil stacks rows: y or z. Along x, a kernel reads within a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StencilAxis {
    /// Rows at neighbouring j, the same k.
    AlongY,
    /// Rows at neighbouring k, the same j.
    AlongZ,
}

/// The position of a row in a block: its j and its k, ghost cells included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowPosition {
    /// Position along y (j).
    pub along_y: CellIndex,
    /// Position along z (k).
    pub along_z: CellIndex,
}

/// The shape of a block: its extents, with the totals that the offsets use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockShape {
    /// The extents it was built from.
    extents: Extents,
    /// Cells along x, ghost cells included: the length of a row.
    row_length: CellCount,
    /// Cells along y, ghost cells included.
    cells_y: CellCount,
    /// Cells along z, ghost cells included.
    cells_z: CellCount,
    /// Cells of the whole block, ghost cells included: the values of one variable.
    cells: CellCount,
}

impl BlockShape {
    /// Builds the shape, asserting that every axis has an interior cell and that the cells of the
    /// block fit in a [`CellCount`].
    #[must_use]
    pub fn new(extents: Extents) -> Self {
        let row_length = total(extents.row);
        let cells_y = total(extents.along_y);
        let cells_z = total(extents.along_z);
        let plane = row_length.value().checked_mul(cells_y.value());
        let block = plane.and_then(|plane_cells| plane_cells.checked_mul(cells_z.value()));
        let cells = CellCount::new(block.expect("the block's cells must fit in u32 (ADR-0002)"));
        let shape = Self { extents, row_length, cells_y, cells_z, cells };
        assert!(shape.cells >= shape.row_length, "a block holds at least a row");
        let origin = RowPosition { along_y: CellIndex::new(0), along_z: CellIndex::new(0) };
        assert!(shape.contains(origin), "a block has a row at j = 0, k = 0");
        shape
    }

    /// Returns the extents the shape was built from.
    #[must_use]
    pub const fn extents(&self) -> Extents {
        self.extents
    }

    /// Returns the length of a row: the cells along x, ghost cells included.
    #[must_use]
    pub const fn row_length(&self) -> CellCount {
        self.row_length
    }

    /// Returns the cells of the whole block, ghost cells included.
    #[must_use]
    pub const fn cells(&self) -> CellCount {
        self.cells
    }

    /// Returns the number of values that `variables` variables of this shape hold, asserting that
    /// it fits in a [`CellCount`].
    #[must_use]
    pub fn values(&self, variables: VariableCount) -> CellCount {
        assert!(variables.value() > 0, "a block holds at least one variable");
        assert!(self.cells >= self.row_length, "a block holds at least a row");
        let product = self.cells.value().checked_mul(variables.value());
        let values: u32 = product.expect("the block's values must fit in u32 (ADR-0002)");
        assert!(values >= self.cells.value(), "each variable holds every cell");
        CellCount::new(values)
    }

    /// Returns true if `position` addresses a row of the block.
    #[must_use]
    pub const fn contains(&self, position: RowPosition) -> bool {
        self.cells_y.contains(position.along_y) && self.cells_z.contains(position.along_z)
    }

    /// Returns where the row of `variable` at `position` starts among the values of the block.
    fn row_start(&self, variable: VariableIndex, position: RowPosition) -> CellIndex {
        assert!(self.contains(position), "the row must be within the block: {position:?}");
        let plane = u64::from(variable.value()) * u64::from(self.cells_z.value());
        let column =
            (plane + u64::from(position.along_z.value())) * u64::from(self.cells_y.value());
        let row = column + u64::from(position.along_y.value());
        let wide = row * u64::from(self.row_length.value());
        // `row_bounds` checks the variable, and `Rows::new` or `RowsMut::new` that the values of
        // every variable fit in u32, so a row's start does too.
        let start = u32::try_from(wide).expect("a row of the block starts within its values");
        assert!(start.is_multiple_of(self.row_length.value()), "rows start at whole rows");
        CellIndex::new(start)
    }

    /// Returns the position `steps` rows from `position` along `axis`, which may be negative,
    /// asserting that it is within the block.
    fn step(&self, position: RowPosition, axis: StencilAxis, steps: i64) -> RowPosition {
        let moved = |from: CellIndex, cells: CellCount| {
            let converted = u32::try_from(i64::from(from.value()) + steps);
            let target = converted.expect("a stencil row must not lie before the block");
            assert!(target < cells.value(), "a stencil row must not lie past the block");
            CellIndex::new(target)
        };
        let stepped = match axis {
            StencilAxis::AlongY => RowPosition {
                along_y: moved(position.along_y, self.cells_y),
                along_z: position.along_z,
            },
            StencilAxis::AlongZ => RowPosition {
                along_y: position.along_y,
                along_z: moved(position.along_z, self.cells_z),
            },
        };
        assert!(self.contains(stepped), "a stencil row is within the block");
        stepped
    }
}

/// Cells along an axis, ghost cells included, asserting that the axis has an interior cell.
fn total(extent: AxisExtent) -> CellCount {
    assert!(extent.interior.value() > 0, "every axis of a block has an interior cell");
    let both_sides = extent.ghosts.value().checked_mul(2);
    let summed = both_sides.and_then(|ghosts| ghosts.checked_add(extent.interior.value()));
    let cells = summed.expect("the cells along an axis must fit in u32 (ADR-0002)");
    assert!(cells >= extent.interior.value(), "ghost cells add to the interior");
    CellCount::new(cells)
}

/// A block's values, read through rows: `[var][k][j][i]`, i fastest.
#[derive(Clone, Copy, Debug)]
pub struct Rows<'a, T> {
    /// The shape of the block.
    shape: BlockShape,
    /// The variables it holds.
    variables: VariableCount,
    /// The values, exactly `shape.values(variables)` of them.
    values: &'a [T],
}

/// A block's values, read and written through rows.
#[derive(Debug)]
pub struct RowsMut<'a, T> {
    /// The shape of the block.
    shape: BlockShape,
    /// The variables it holds.
    variables: VariableCount,
    /// The values, exactly `shape.values(variables)` of them.
    values: &'a mut [T],
}

/// Asserts that `found` values are exactly the values of `variables` variables of `shape`.
fn assert_matches(shape: &BlockShape, variables: VariableCount, found: CellCount) {
    let expected = shape.values(variables);
    assert!(expected.value() > 0, "a block holds values");
    assert_eq!(found, expected, "the values must match the block's shape and variables");
}

/// Where the row of `variable` at `position` lies among the values of `shape`, asserting that
/// the variable is one of `variables`: the first value, and the one past the last.
fn row_bounds(
    shape: &BlockShape,
    variables: VariableCount,
    variable: VariableIndex,
    position: RowPosition,
) -> (CellIndex, CellIndex) {
    assert!(variables.contains(variable), "the variable must be in the block");
    let start = shape.row_start(variable, position);
    let end = CellIndex::new(start.value() + shape.row_length().value());
    assert!(end.value() <= shape.values(variables).value(), "a row ends within the values");
    (start, end)
}

impl<'a, T> Rows<'a, T> {
    /// Wraps a block's values, asserting that there are exactly as many as `shape` and
    /// `variables` call for.
    #[must_use]
    pub fn new(shape: BlockShape, variables: VariableCount, values: &'a [T]) -> Self {
        assert_matches(&shape, variables, CellCount::from_usize(values.len()));
        Self { shape, variables, values }
    }

    /// Returns the shape of the block.
    #[must_use]
    pub const fn shape(&self) -> BlockShape {
        self.shape
    }

    /// Returns the row of `variable` at `position`: the cells along x, ghost cells included,
    /// contiguous in i. Its length is asserted here, once per row.
    #[must_use]
    pub fn row(&self, variable: VariableIndex, position: RowPosition) -> &'a [T] {
        let (start, end) = row_bounds(&self.shape, self.variables, variable, position);
        let found = self.values.get(start.to_usize()..end.to_usize());
        let row = found.expect("a row within the block lies within its values");
        let length = CellCount::from_usize(row.len());
        assert_eq!(length, self.shape.row_length(), "a row holds the cells along x");
        row
    }

    /// Returns the `WIDTH` rows of `variable` centred on `position` along `axis`, in order of
    /// increasing j or k. `WIDTH` is odd, and every row must lie within the block.
    #[must_use]
    pub fn stencil<const WIDTH: usize>(
        &self,
        variable: VariableIndex,
        position: RowPosition,
        axis: StencilAxis,
    ) -> [&'a [T]; WIDTH] {
        let width = CellCount::from_usize(WIDTH);
        assert!(!width.value().is_multiple_of(2), "a stencil is centred: its width is odd");
        assert!(self.shape.contains(position), "a stencil's centre must be within the block");
        let half = i64::from(width.value().div_euclid(2));
        array::from_fn(|slot| {
            let offset = i64::from(CellIndex::from_usize(slot).value()) - half;
            self.row(variable, self.shape.step(position, axis, offset))
        })
    }
}

impl<'a, T> RowsMut<'a, T> {
    /// Wraps a block's values, asserting that there are exactly as many as `shape` and
    /// `variables` call for.
    #[must_use]
    pub fn new(shape: BlockShape, variables: VariableCount, values: &'a mut [T]) -> Self {
        assert_matches(&shape, variables, CellCount::from_usize(values.len()));
        Self { shape, variables, values }
    }

    /// Returns the shape of the block.
    #[must_use]
    pub const fn shape(&self) -> BlockShape {
        self.shape
    }

    /// Returns the values for reading through rows and stencils.
    #[must_use]
    pub fn as_rows(&self) -> Rows<'_, T> {
        Rows::new(self.shape, self.variables, self.values)
    }

    /// Returns the row of `variable` at `position` for writing: the cells along x, ghost cells
    /// included, contiguous in i. Its length is asserted here, once per row.
    #[must_use]
    pub fn row_mut(&mut self, variable: VariableIndex, position: RowPosition) -> &mut [T] {
        let (start, end) = row_bounds(&self.shape, self.variables, variable, position);
        let row_length = self.shape.row_length();
        let found = self.values.get_mut(start.to_usize()..end.to_usize());
        let row = found.expect("a row within the block lies within its values");
        let length = CellCount::from_usize(row.len());
        assert_eq!(length, row_length, "a row holds the cells along x");
        row
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AxisExtent, BlockShape, Extents, RowPosition, Rows, RowsMut, StencilAxis, VariableCount,
        VariableIndex,
    };
    use crate::index::{CellCount, CellIndex};

    /// An axis of `interior` cells with one ghost cell on each side.
    fn axis(interior: u32) -> AxisExtent {
        AxisExtent { interior: CellCount::new(interior), ghosts: CellCount::new(1) }
    }

    /// A block of 6 × 4 × 5 cells, ghost cells included: 4 × 2 × 3 interior cells, one ghost
    /// cell on each side.
    fn shape() -> BlockShape {
        let extents = Extents { row: axis(4), along_y: axis(2), along_z: axis(3) };
        BlockShape::new(extents)
    }

    /// The cell at `position` along an axis.
    fn cell(position: u32) -> CellIndex {
        CellIndex::new(position)
    }

    /// Values numbered by their place in memory, so that a row shows where it was read from.
    fn numbered(count: CellCount) -> Vec<u32> {
        count.indices().map(CellIndex::value).collect()
    }

    /// The numbers of the row of 6 cells that starts at value `start`.
    fn run(start: u32) -> Vec<u32> {
        (start..start + 6).collect()
    }

    // Goal: a block's variables hold its cells once each, ghost cells included, and no value
    // more. Method: compare `values` for one and three variables with the 6 × 4 × 5 cells of
    // `shape()` times the variables.
    #[test]
    fn the_values_are_the_cells_once_per_variable() {
        let block = shape();
        assert_eq!(block.values(VariableCount::new(1)), CellCount::new(6 * 4 * 5));
        assert_eq!(block.values(VariableCount::new(3)), CellCount::new(3 * 6 * 4 * 5));
    }

    // Goal: a row is the run of cells along x at one (j, k) of one variable, in place in the
    // `[var][k][j][i]` layout. Method: number the values by memory position, read rows of both
    // variables, and write one row through `RowsMut`.
    #[test]
    fn a_row_is_contiguous_in_i() {
        let block = shape();
        let variables = VariableCount::new(2);
        assert_eq!(block.row_length(), CellCount::new(6));
        assert_eq!(block.cells(), CellCount::new(6 * 4 * 5));
        let mut values = numbered(block.values(variables));
        let rows = Rows::new(block, variables, &values);
        let (first, second) = (VariableIndex::new(0), VariableIndex::new(1));
        assert_eq!(rows.row(first, RowPosition { along_y: cell(0), along_z: cell(0) }), run(0));
        assert_eq!(rows.row(first, RowPosition { along_y: cell(1), along_z: cell(0) }), run(6));
        assert_eq!(
            rows.row(first, RowPosition { along_y: cell(2), along_z: cell(3) }),
            run((3 * 4 + 2) * 6)
        );
        assert_eq!(
            rows.row(second, RowPosition { along_y: cell(3), along_z: cell(4) }),
            run(((5 + 4) * 4 + 3) * 6)
        );
        let mut writable = RowsMut::new(block, variables, &mut values);
        writable.row_mut(second, RowPosition { along_y: cell(0), along_z: cell(0) }).fill(7);
        assert_eq!(
            writable.as_rows().row(second, RowPosition { along_y: cell(0), along_z: cell(0) }),
            [7; 6]
        );
        assert_eq!(
            writable.as_rows().row(second, RowPosition { along_y: cell(1), along_z: cell(0) }),
            run(5 * 4 * 6 + 6)
        );
        assert_eq!(
            writable.as_rows().row(first, RowPosition { along_y: cell(3), along_z: cell(4) }),
            run(19 * 6)
        );
    }

    // Goal: a stencil holds the rows at j − 1, j, j + 1 (or k − 1, k, k + 1), in that order, of
    // the asked variable. Method: number the values by memory position and compare each row of
    // a stencil along y and one along z with the row read on its own.
    #[test]
    fn stencil_rows_are_neighbours_in_j_and_k() {
        let block = shape();
        let variables = VariableCount::new(2);
        let values = numbered(block.values(variables));
        let rows = Rows::new(block, variables, &values);
        let variable = VariableIndex::new(1);
        let centred = RowPosition { along_y: cell(2), along_z: cell(2) };
        let [below, centre, above] = rows.stencil::<3>(variable, centred, StencilAxis::AlongY);
        assert_eq!(below, rows.row(variable, RowPosition { along_y: cell(1), along_z: cell(2) }));
        assert_eq!(centre, rows.row(variable, RowPosition { along_y: cell(2), along_z: cell(2) }));
        assert_eq!(above, rows.row(variable, RowPosition { along_y: cell(3), along_z: cell(2) }));
        assert_eq!(centre, run(((5 + 2) * 4 + 2) * 6));
        let [back, middle, front] = rows.stencil::<3>(variable, centred, StencilAxis::AlongZ);
        assert_eq!(back, rows.row(variable, RowPosition { along_y: cell(2), along_z: cell(1) }));
        assert_eq!(middle, centre);
        assert_eq!(front, rows.row(variable, RowPosition { along_y: cell(2), along_z: cell(3) }));
        let [single] = rows.stencil::<1>(
            variable,
            RowPosition { along_y: cell(0), along_z: cell(0) },
            StencilAxis::AlongZ,
        );
        assert_eq!(single, rows.row(variable, RowPosition { along_y: cell(0), along_z: cell(0) }));
    }

    // Goal: a stencil wider than three reaches as far on each side of its centre: width 5 holds
    // the rows at k − 2 to k + 2. Method: number the values by memory position and compare each
    // row of a stencil along z, centred on the middle of the block's five rows along z, with its
    // place in memory.
    #[test]
    fn a_wide_stencil_reaches_two_rows_each_way() {
        let block = shape();
        let variables = VariableCount::new(1);
        let values = numbered(block.values(variables));
        let rows = Rows::new(block, variables, &values);
        let centred = RowPosition { along_y: cell(1), along_z: cell(2) };
        let stencil = rows.stencil::<5>(VariableIndex::new(0), centred, StencilAxis::AlongZ);
        for (along_z, row) in (0_u32..).zip(stencil) {
            assert_eq!(row, run((along_z * 4 + 1) * 6), "the row at k = {along_z}");
        }
    }

    // Goal: a one-dimensional block, one cell along y and along z and no ghost cells there, is
    // built, and its one row is all of it. Method: build it, then read the row at j = 0, k = 0.
    #[test]
    fn a_one_dimensional_block_is_one_row() {
        let single = AxisExtent { interior: CellCount::new(1), ghosts: CellCount::new(0) };
        let block = BlockShape::new(Extents { row: axis(4), along_y: single, along_z: single });
        assert_eq!(block.cells(), block.row_length());
        let variables = VariableCount::new(1);
        let values = numbered(block.values(variables));
        let rows = Rows::new(block, variables, &values);
        let origin = RowPosition { along_y: cell(0), along_z: cell(0) };
        assert_eq!(rows.row(VariableIndex::new(0), origin), run(0));
    }

    // Goal: values that are not exactly the block's shape times its variables are refused when
    // the view is made, before any row is read.
    #[test]
    #[should_panic(expected = "the values must match the block's shape and variables")]
    fn a_shape_mismatch_is_rejected() {
        let block = shape();
        let values = numbered(block.values(VariableCount::new(2)));
        let rows = Rows::new(block, VariableCount::new(3), &values);
        unreachable!("Rows::new must panic, not return {rows:?}");
    }

    // Goal: as `a_shape_mismatch_is_rejected`, for the writable view. Method: wrap the values
    // of two variables as three.
    #[test]
    #[should_panic(expected = "the values must match the block's shape and variables")]
    fn a_shape_mismatch_is_rejected_for_writing() {
        let block = shape();
        let mut values = numbered(block.values(VariableCount::new(2)));
        let rows = RowsMut::new(block, VariableCount::new(3), &mut values);
        unreachable!("RowsMut::new must panic, not return {rows:?}");
    }

    // Goal: a stencil that would reach before the first row of the block is refused, not
    // wrapped round to another row.
    #[test]
    #[should_panic(expected = "a stencil row must not lie before the block")]
    fn a_stencil_past_the_edge_is_rejected() {
        let block = shape();
        let variables = VariableCount::new(1);
        let values = numbered(block.values(variables));
        let rows = Rows::new(block, variables, &values);
        let edge = RowPosition { along_y: cell(0), along_z: cell(2) };
        let stencil = rows.stencil::<3>(VariableIndex::new(0), edge, StencilAxis::AlongY);
        unreachable!("stencil must panic, not return {stencil:?}");
    }

    // Goal: as `a_stencil_past_the_edge_is_rejected`, at the far edge: the last row along z of
    // the first variable has the first row of the next variable after it in memory, and a
    // stencil must not read it.
    #[test]
    #[should_panic(expected = "a stencil row must not lie past the block")]
    fn a_stencil_past_the_far_edge_is_rejected() {
        let block = shape();
        let variables = VariableCount::new(2);
        let values = numbered(block.values(variables));
        let rows = Rows::new(block, variables, &values);
        let edge = RowPosition { along_y: cell(3), along_z: cell(4) };
        let stencil = rows.stencil::<3>(VariableIndex::new(0), edge, StencilAxis::AlongZ);
        unreachable!("stencil must panic, not return {stencil:?}");
    }

    // Goal: a stencil of even width, which has no centre row, is refused.
    #[test]
    #[should_panic(expected = "a stencil is centred: its width is odd")]
    fn an_even_stencil_is_rejected() {
        let block = shape();
        let variables = VariableCount::new(1);
        let values = numbered(block.values(variables));
        let rows = Rows::new(block, variables, &values);
        let centre = RowPosition { along_y: cell(2), along_z: cell(2) };
        let stencil = rows.stencil::<2>(VariableIndex::new(0), centre, StencilAxis::AlongY);
        unreachable!("stencil must panic, not return {stencil:?}");
    }

    // Goal: a row of a variable the block does not hold is refused, not read from the values
    // that follow.
    #[test]
    #[should_panic(expected = "the variable must be in the block")]
    fn a_variable_outside_the_block_is_rejected() {
        let block = shape();
        let variables = VariableCount::new(1);
        let values = numbered(block.values(variables));
        let rows = Rows::new(block, variables, &values);
        let row =
            rows.row(VariableIndex::new(1), RowPosition { along_y: cell(0), along_z: cell(0) });
        unreachable!("row must panic, not return {row:?}");
    }
}
