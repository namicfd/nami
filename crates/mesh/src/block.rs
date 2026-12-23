//! The shape and geometry of a block, and its state in the layout of `base::rows` (ADR-0038).
//!
//! Every block of a run has the same interior cells and the same ghost width, so one
//! [`BlockLayout`] describes them all. An axis with one interior cell is inactive: nothing varies
//! along it, no stencil reads across it, and it has no ghost cells. A uniform Cartesian block
//! stores only its origin and spacing ([`Geometry`]). Its state is one value per cell and
//! variable, ghost cells included, read and written through the rows of `base::rows`, which
//! alone computes where a value lies.

use base::index::CellCount;
use base::rows::{AxisExtent, BlockShape, Extents, Rows, RowsMut, VariableCount};

/// The interior cells of a block along each axis, ghost cells not included, with the axes named
/// as in `base::rows::Extents`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InteriorCells {
    /// Along x: the interior cells of a row.
    pub row: CellCount,
    /// Along y.
    pub along_y: CellCount,
    /// Along z.
    pub along_z: CellCount,
}

/// The cells and variables that every block of a run holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockLayout {
    /// The cells along each axis, with ghost cells only along the active axes.
    shape: BlockShape,
    /// The variables of the state, one array of every cell each.
    variables: VariableCount,
}

impl BlockLayout {
    /// Builds the layout of blocks with `interior` cells, `ghosts` ghost cells on each side of
    /// every active axis, and `variables` variables.
    ///
    /// An active axis holds at least as many interior cells as ghost cells, so that each ghost
    /// layer is a copy of interior cells of one neighbour, or of the block itself when the axis
    /// is periodic.
    ///
    /// The values of a block, every cell, ghost cells included, of every variable, are at most
    /// `u32::MAX`, the largest [`CellCount`] (ADR-0002); [`BlockLayout::fits`] says whether they
    /// are. A caller whose cell counts come from the configuration refuses, as operating errors,
    /// a layout that `fits` rejects and one that breaks the other conditions above, which `fits`
    /// asserts or leaves to this function, before it calls this.
    #[must_use]
    pub fn new(interior: InteriorCells, ghosts: CellCount, variables: VariableCount) -> Self {
        assert!(
            Self::fits(interior, ghosts, variables),
            "a block's values, ghost cells included, are at most u32::MAX (ADR-0002): \
             {interior:?} with {ghosts:?} ghost cells per side and {variables:?}"
        );
        let extents = block_layout_extents(interior, ghosts);
        // #[gamma::skip(collection.reverse_array, reason = "`contains` ignores the order")]
        let active = [extents.row, extents.along_y, extents.along_z].map(is_active);
        assert!(active.contains(&true), "a block has at least one active axis");
        let layout = Self { shape: BlockShape::new(extents), variables };
        assert_eq!(layout.shape.extents(), extents, "the shape keeps its extents");
        layout
    }

    /// Returns true if the values of blocks with `interior` cells, `ghosts` ghost cells on each
    /// side of every active axis, and `variables` variables are at most `u32::MAX`. Every sum
    /// and product is checked, so no count overflows here.
    ///
    /// That bound is the only condition of [`BlockLayout::new`] that this decides. Like `new`,
    /// it asserts that `ghosts` and `variables` are positive, that every axis has an interior
    /// cell, and that an active axis holds at least as many interior cells as ghost cells; `new`
    /// also asserts that at least one axis is active.
    #[must_use]
    pub fn fits(interior: InteriorCells, ghosts: CellCount, variables: VariableCount) -> bool {
        assert!(ghosts.value() > 0, "a block has ghost cells along its active axes");
        assert!(variables.value() > 0, "a block holds at least one variable");
        let extents = block_layout_extents(interior, ghosts);
        let mut checked_values = Some(variables.value());
        // #[gamma::skip(collection.reverse_array, reason = "every order gives the same result")]
        for extent in [extents.row, extents.along_y, extents.along_z] {
            let both_sides = extent.ghosts.value().checked_mul(2);
            let axis_cells =
                both_sides.and_then(|ghost_cells| ghost_cells.checked_add(extent.interior.value()));
            checked_values = checked_values
                .zip(axis_cells)
                .and_then(|(running, cells)| running.checked_mul(cells));
        }
        assert!(
            checked_values
                .is_none_or(|count| BlockShape::new(extents).values(variables).value() == count),
            "the checked count equals the values of the block's shape"
        );
        checked_values.is_some()
    }

    /// Returns the shape of a block: its cells along each axis, ghost cells included.
    #[must_use]
    pub const fn shape(&self) -> BlockShape {
        self.shape
    }

    /// Returns the number of variables of a block's state.
    #[must_use]
    pub const fn variables(&self) -> VariableCount {
        self.variables
    }

    /// Returns the number of values of a block's state: every cell, ghost cells included, of
    /// every variable.
    #[must_use]
    pub fn values(&self) -> CellCount {
        self.shape.values(self.variables)
    }
}

/// Returns true if cells vary along the axis of `extent`: it has more than one interior cell.
#[must_use]
fn is_active(extent: AxisExtent) -> bool {
    let active = extent.interior.value() > 1;
    assert!(active || extent.ghosts.value() == 0, "an inactive axis has no ghost cells");
    active
}

/// The extents of a block with `interior` cells and `ghosts` ghost cells on each side of every
/// active axis.
fn block_layout_extents(interior: InteriorCells, ghosts: CellCount) -> Extents {
    let extents = Extents {
        row: block_layout_extent(AxisExtent { interior: interior.row, ghosts }),
        along_y: block_layout_extent(AxisExtent { interior: interior.along_y, ghosts }),
        along_z: block_layout_extent(AxisExtent { interior: interior.along_z, ghosts }),
    };
    let axes = [extents.row, extents.along_y, extents.along_z];
    assert_eq!(
        axes.map(|extent| extent.interior),
        [interior.row, interior.along_y, interior.along_z],
        "the extents keep the interior cells"
    );
    assert!(
        axes.iter().all(|extent| if extent.interior.value() == 1 {
            extent.ghosts.value() == 0
        } else {
            extent.ghosts == ghosts
        }),
        "an axis of one cell has no ghost cells and every other axis has the ghost width"
    );
    extents
}

/// The extent along an axis of the `requested` interior cells: its ghost cells on each side if
/// the axis is active, none if it has a single cell.
fn block_layout_extent(requested: AxisExtent) -> AxisExtent {
    let AxisExtent { interior, ghosts } = requested;
    assert!(interior.value() > 0, "every axis of a block has an interior cell");
    if interior.value() == 1 {
        return AxisExtent { interior, ghosts: CellCount::new(0) };
    }
    assert!(
        interior >= ghosts,
        "an active axis holds at least as many interior cells as ghost cells: {interior:?} < \
         {ghosts:?}"
    );
    AxisExtent { interior, ghosts }
}

/// Where the cells of a block lie along one axis, in the problem's length unit.
///
/// Interior cell i covers [`origin` + i `spacing`, `origin` + (i + 1) `spacing`). Ghost cells
/// lie outside that range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxisGeometry {
    /// The lower face of the first interior cell: finite.
    pub origin: f64,
    /// The width of every cell, Δx, Δy or Δz: positive and finite.
    pub spacing: f64,
}

/// Where a uniform Cartesian block lies, axis by axis, with the axes named as in
/// `base::rows::Extents`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    /// Along x, the axis of a row.
    pub row: AxisGeometry,
    /// Along y.
    pub along_y: AxisGeometry,
    /// Along z.
    pub along_z: AxisGeometry,
}

impl Geometry {
    /// Asserts that every origin is finite and every spacing positive and finite.
    ///
    /// Callers must reject other values as operating errors before they build a block.
    /// [`Block::new`], [`BlockMut::new`] and `Pool::take` call this, so a geometry that reaches
    /// a block holds it.
    pub fn assert_admissible(&self) {
        for axis in [self.row, self.along_y, self.along_z] {
            assert!(axis.origin.is_finite(), "the origin is finite: {axis:?}");
            assert!(axis.spacing.is_finite(), "the spacing is finite: {axis:?}");
            assert!(axis.spacing > 0.0, "the spacing is positive: {axis:?}");
        }
    }
}

/// A block, for reading: its layout, its geometry, and its state through rows.
#[derive(Clone, Copy, Debug)]
pub struct Block<'a> {
    /// The cells and variables of the state.
    layout: BlockLayout,
    /// Where the block lies.
    geometry: Geometry,
    /// The values of every cell and variable, `[var][k][j][i]`.
    state: Rows<'a, f64>,
}

impl<'a> Block<'a> {
    /// Wraps a block's values, asserting that the geometry is admissible and that there are
    /// exactly as many values as `layout` calls for.
    #[must_use]
    pub fn new(layout: BlockLayout, geometry: Geometry, values: &'a [f64]) -> Self {
        geometry.assert_admissible();
        let state = Rows::new(layout.shape(), layout.variables(), values);
        assert_eq!(state.shape(), layout.shape(), "the state has the layout's shape");
        Self { layout, geometry, state }
    }

    /// Returns the cells and variables of the block.
    #[must_use]
    pub const fn layout(&self) -> BlockLayout {
        self.layout
    }

    /// Returns where the block lies.
    #[must_use]
    pub const fn geometry(&self) -> Geometry {
        self.geometry
    }

    /// Returns the state, for reading through rows and stencils.
    #[must_use]
    pub const fn state(&self) -> Rows<'a, f64> {
        self.state
    }
}

/// A block, for reading and writing: its layout, its geometry, and its state through rows.
#[derive(Debug)]
pub struct BlockMut<'a> {
    /// The cells and variables of the state.
    layout: BlockLayout,
    /// Where the block lies.
    geometry: Geometry,
    /// The values of every cell and variable, `[var][k][j][i]`.
    state: RowsMut<'a, f64>,
}

impl<'a> BlockMut<'a> {
    /// Wraps a block's values, asserting that the geometry is admissible and that there are
    /// exactly as many values as `layout` calls for.
    #[must_use]
    pub fn new(layout: BlockLayout, geometry: Geometry, values: &'a mut [f64]) -> Self {
        geometry.assert_admissible();
        let state = RowsMut::new(layout.shape(), layout.variables(), values);
        assert_eq!(state.shape(), layout.shape(), "the state has the layout's shape");
        Self { layout, geometry, state }
    }

    /// Returns the cells and variables of the block.
    #[must_use]
    pub const fn layout(&self) -> BlockLayout {
        self.layout
    }

    /// Returns where the block lies.
    #[must_use]
    pub const fn geometry(&self) -> Geometry {
        self.geometry
    }

    /// Returns the state, for reading through rows and stencils.
    #[must_use]
    pub fn state(&self) -> Rows<'_, f64> {
        self.state.as_rows()
    }

    /// Returns the state, for writing through rows.
    #[must_use]
    pub const fn state_mut(&mut self) -> &mut RowsMut<'a, f64> {
        &mut self.state
    }
}

#[cfg(test)]
mod tests {
    use base::index::{CellCount, CellIndex};
    use base::rows::{AxisExtent, RowPosition, VariableCount, VariableIndex};

    use super::{AxisGeometry, BlockLayout, BlockMut, Geometry, InteriorCells};

    /// Interior cells along x, y and z.
    fn interior([along_x, along_y, along_z]: [u32; 3]) -> InteriorCells {
        InteriorCells {
            row: CellCount::new(along_x),
            along_y: CellCount::new(along_y),
            along_z: CellCount::new(along_z),
        }
    }

    /// Cells of width ¼ from the origin along every axis.
    fn geometry() -> Geometry {
        let axis = AxisGeometry { origin: 0.0, spacing: 0.25 };
        Geometry { row: axis, along_y: axis, along_z: axis }
    }

    /// The value that identifies the cell (i, j, k) of variable `variable`: its digits are
    /// v, k, j and i, so that values in `[var][k][j][i]` order increase.
    fn label(variable: u32, position: RowPosition, along_x: u32) -> f64 {
        let digits = [variable, position.along_z.value(), position.along_y.value(), along_x];
        f64::from(digits.iter().fold(0, |number, digit| number * 10 + digit))
    }

    // Goal: a block's state lies in memory as `[var][k][j][i]`, i fastest. Method: write every
    // value through the block's rows as a number whose digits are v, k, j and i, then check that
    // the values in memory order are exactly those numbers in increasing order.
    #[test]
    fn layout_is_var_k_j_i() {
        let layout =
            BlockLayout::new(interior([3, 2, 2]), CellCount::new(1), VariableCount::new(2));
        let shape = layout.shape();
        assert_eq!(shape.row_length(), CellCount::new(5));
        assert_eq!(layout.values(), CellCount::new(2 * 5 * 4 * 4));
        let mut values = vec![f64::NAN; layout.values().to_usize()];
        let mut block = BlockMut::new(layout, geometry(), &mut values);
        // The rows in an order that is not memory order: k outermost, then the variable, j
        // descending.
        for row_number in 0..2 * 4 * 4_u32 {
            let along_z = CellIndex::new(row_number.div_euclid(8));
            let variable = row_number.div_euclid(4).rem_euclid(2);
            let along_y = CellIndex::new(3 - row_number.rem_euclid(4));
            let position = RowPosition { along_y, along_z };
            let row = block.state_mut().row_mut(VariableIndex::new(variable), position);
            for (along_x, value) in (0..5).zip(row.iter_mut()) {
                *value = label(variable, position, along_x);
            }
        }
        assert!(values.is_sorted_by(|earlier, later| earlier < later), "labels increase in memory");
        assert_eq!(values[0], 0.0, "the first value is variable 0 at (0, 0, 0)");
        assert_eq!(values[1], 1.0, "i is fastest");
        assert_eq!(values[5], 10.0, "j follows i");
        assert_eq!(values[20], 100.0, "k follows j");
        assert_eq!(values[80], 1000.0, "the variable follows k");
        assert_eq!(values[159], 1334.0, "the last value is variable 1 at (4, 3, 3)");
    }

    // Goal: an axis with a single interior cell gets no ghost cells, and an active axis gets the
    // ghost width on each side. Method: blocks that are 1D along each axis in turn, and one that
    // is 2D, compared extent by extent.
    #[test]
    fn inactive_axes_have_no_ghost_cells() {
        let ghosts = CellCount::new(2);
        let variables = VariableCount::new(1);
        let active = AxisExtent { interior: CellCount::new(8), ghosts };
        let inactive = AxisExtent { interior: CellCount::new(1), ghosts: CellCount::new(0) };
        let along_x = BlockLayout::new(interior([8, 1, 1]), ghosts, variables).shape().extents();
        assert_eq!([along_x.row, along_x.along_y, along_x.along_z], [active, inactive, inactive]);
        let along_y = BlockLayout::new(interior([1, 8, 1]), ghosts, variables).shape().extents();
        assert_eq!([along_y.row, along_y.along_y, along_y.along_z], [inactive, active, inactive]);
        let along_z = BlockLayout::new(interior([1, 1, 8]), ghosts, variables).shape();
        let extents = along_z.extents();
        assert_eq!([extents.row, extents.along_y, extents.along_z], [inactive, inactive, active]);
        assert_eq!(along_z.cells(), CellCount::new(12));
        assert_eq!(along_z.row_length(), CellCount::new(1));
        let plane = BlockLayout::new(interior([8, 8, 1]), ghosts, variables).shape();
        assert_eq!(plane.cells(), CellCount::new(12 * 12));
        assert_eq!(plane.extents().along_z, inactive);
    }

    // Goal: an active axis with fewer interior cells than ghost cells is refused, since a ghost
    // layer would then copy ghost cells.
    #[test]
    #[should_panic(expected = "an active axis holds at least as many interior cells as ghost")]
    fn too_few_interior_cells_are_rejected() {
        let layout =
            BlockLayout::new(interior([2, 1, 1]), CellCount::new(3), VariableCount::new(1));
        unreachable!("BlockLayout::new must panic, not return {layout:?}");
    }

    // Goal: a block with no active axis, a single cell, is refused.
    #[test]
    #[should_panic(expected = "a block has at least one active axis")]
    fn a_single_cell_is_rejected() {
        let layout =
            BlockLayout::new(interior([1, 1, 1]), CellCount::new(1), VariableCount::new(1));
        unreachable!("BlockLayout::new must panic, not return {layout:?}");
    }

    // Goal: a block whose spacing is zero along one axis is refused, so that no cell has zero
    // width.
    #[test]
    #[should_panic(expected = "the spacing is positive")]
    fn a_zero_spacing_is_rejected() {
        let layout =
            BlockLayout::new(interior([4, 1, 1]), CellCount::new(1), VariableCount::new(1));
        let flat = Geometry { along_y: AxisGeometry { origin: 0.0, spacing: 0.0 }, ..geometry() };
        let mut values = vec![0.0; layout.values().to_usize()];
        let block = BlockMut::new(layout, flat, &mut values);
        unreachable!("BlockMut::new must panic, not return {block:?}");
    }

    // Goal: a spacing that is infinite is refused. A NaN spacing also fails the positivity
    // check, so the infinite one is what only the finiteness check catches.
    #[test]
    #[should_panic(expected = "the spacing is finite")]
    fn an_infinite_spacing_is_rejected() {
        let wide = AxisGeometry { origin: 0.0, spacing: f64::INFINITY };
        let geometry = Geometry { along_z: wide, ..geometry() };
        geometry.assert_admissible();
        unreachable!("assert_admissible must panic on {geometry:?}");
    }

    // Goal: an origin that is not finite is refused, so that no cell lies at an infinite or NaN
    // position.
    #[test]
    #[should_panic(expected = "the origin is finite")]
    fn a_non_finite_origin_is_rejected() {
        let lost = AxisGeometry { origin: f64::NAN, spacing: 0.25 };
        let geometry = Geometry { row: lost, ..geometry() };
        geometry.assert_admissible();
        unreachable!("assert_admissible must panic on {geometry:?}");
    }

    // Goal: a layout without ghost cells is refused: every scheme reads across the faces of an
    // active axis, so it needs at least one ghost layer.
    #[test]
    #[should_panic(expected = "a block has ghost cells along its active axes")]
    fn a_zero_ghost_width_is_rejected() {
        let layout =
            BlockLayout::new(interior([4, 1, 1]), CellCount::new(0), VariableCount::new(1));
        unreachable!("BlockLayout::new must panic, not return {layout:?}");
    }

    // Goal: a layout with no interior cell along an axis is refused: a block holds at least one
    // cell along every axis, and an inactive axis holds exactly one.
    #[test]
    #[should_panic(expected = "every axis of a block has an interior cell")]
    fn zero_interior_cells_are_rejected() {
        let layout =
            BlockLayout::new(interior([4, 0, 1]), CellCount::new(1), VariableCount::new(1));
        unreachable!("BlockLayout::new must panic, not return {layout:?}");
    }

    // Goal: a layout fits exactly when its values, ghost cells included, are at most u32::MAX,
    // whether the limit is reached by the cells along one axis, the product of the axes or the
    // variables. Method: u32::MAX = 3 · 5 · 17 · 257 · 65537, so each case has one layout whose
    // values are exactly u32::MAX and one just above it.
    #[test]
    fn values_fit_up_to_u32_max() {
        let one = CellCount::new(1);
        let fits = |cells: InteriorCells, variables: u32| {
            BlockLayout::fits(cells, one, VariableCount::new(variables))
        };
        // Along one axis: n + 2 cells.
        assert!(fits(interior([u32::MAX - 2, 1, 1]), 1), "u32::MAX cells fit");
        assert!(!fits(interior([u32::MAX - 1, 1, 1]), 1), "u32::MAX + 1 cells do not");
        // Across axes: 65537 · 65535 cells, then 65537 · 65536.
        assert!(fits(interior([65535, 65533, 1]), 1), "65537 · 65535 cells fit");
        assert!(!fits(interior([65535, 65534, 1]), 1), "65537 · 65536 cells do not");
        // With variables: 65537 · 257 cells of 255 variables, then of 256.
        assert!(fits(interior([1, 65535, 255]), 255), "255 variables of 65537 · 257 cells fit");
        assert!(!fits(interior([1, 65535, 255]), 256), "256 variables of them do not");
        // Two ghost cells per side: n + 4 cells. And a ghost width whose two sides alone pass
        // u32::MAX is refused, not overflowed.
        let two = CellCount::new(2);
        let single = VariableCount::new(1);
        assert!(BlockLayout::fits(interior([u32::MAX - 4, 1, 1]), two, single), "n + 4 fits");
        assert!(!BlockLayout::fits(interior([u32::MAX - 3, 1, 1]), two, single), "n + 4 does not");
        let wide = CellCount::new(1 << 31);
        assert!(!BlockLayout::fits(interior([u32::MAX, 1, 1]), wide, single), "2 · 2^31 does not");
        let largest = BlockLayout::new(interior([u32::MAX - 2, 1, 1]), one, VariableCount::new(1));
        assert_eq!(largest.values(), CellCount::new(u32::MAX), "the largest layout is built");
    }

    // Goal: a layout whose values exceed u32::MAX is refused with a message that names the
    // limit, not by an overflow inside `base`. Method: u32::MAX interior cells, the largest
    // `CellCount` (ADR-0002), with one ghost cell per side.
    #[test]
    #[should_panic(expected = "a block's values, ghost cells included, are at most u32::MAX")]
    fn values_above_u32_max_are_rejected() {
        let cells = interior([u32::MAX, 1, 1]);
        let layout = BlockLayout::new(cells, CellCount::new(1), VariableCount::new(1));
        unreachable!("BlockLayout::new must panic, not return {layout:?}");
    }

    // Goal: a layout without variables, whose blocks would hold no state, is refused.
    #[test]
    #[should_panic(expected = "a block holds at least one variable")]
    fn zero_variables_are_rejected() {
        let layout =
            BlockLayout::new(interior([4, 1, 1]), CellCount::new(1), VariableCount::new(0));
        unreachable!("BlockLayout::new must panic, not return {layout:?}");
    }

    // Goal: a view for reading refuses an inadmissible geometry too, as
    // `a_zero_spacing_is_rejected` checks for a view for writing.
    #[test]
    #[should_panic(expected = "the spacing is positive")]
    fn a_zero_spacing_is_rejected_for_reading() {
        let layout =
            BlockLayout::new(interior([4, 1, 1]), CellCount::new(1), VariableCount::new(1));
        let flat = Geometry { along_y: AxisGeometry { origin: 0.0, spacing: 0.0 }, ..geometry() };
        let values = vec![0.0; layout.values().to_usize()];
        let block = super::Block::new(layout, flat, &values);
        unreachable!("Block::new must panic, not return {block:?}");
    }

    // Goal: of two axes that break the rule, the message reports the values of the first, x before
    // z, so the same geometry always gives the same message. Method: a NaN origin along x and a
    // zero spacing along z, which fail different assertions.
    #[test]
    #[should_panic(expected = "the origin is finite")]
    fn the_first_inadmissible_axis_is_named() {
        let lost = AxisGeometry { origin: f64::NAN, spacing: 0.25 };
        let flat = AxisGeometry { origin: 0.0, spacing: 0.0 };
        let geometry = Geometry { row: lost, along_z: flat, ..geometry() };
        geometry.assert_admissible();
        unreachable!("assert_admissible must panic on {geometry:?}");
    }
}
