//! The exchange of ghost cells between blocks (ADR-0038, point 5).
//!
//! A layer is the cells of a block next to one of its faces, as many deep as there are ghost
//! cells, or the ghost cells beyond that face. [`layer_pack`] copies the first kind into a plain
//! slice, and [`layer_unpack`] a slice into the second. A block's ghost cells across a face are
//! the layer that its neighbour there packs at the opposite face.
//!
//! The axes are filled in the order x, y, z. A layer covers the whole transverse extent along the
//! axes before its own, ghost cells included, and the interior along those after it. So the edge
//! and corner ghost cells arrive from face neighbours alone, with the values that a single block
//! over the whole domain holds there.
//!
//! [`Exchange`] does this for the blocks of one pool. It leaves the faces without a neighbour in
//! the pool to its caller, in the turn of their axis: the domain's boundary, and blocks of
//! another pool, whose layers the caller brings in slices.

use base::index::{CellCount, CellIndex};
use base::rows::{AxisExtent, Extents, RowPosition, VariableCount, VariableIndex};

use super::{Axis, Face, Side, variable_indices};
use crate::block::{Block, BlockLayout, BlockMut};
use crate::pool::{BlockCount, BlockIndex, Pool};
use crate::tree::{BlockNumber, BlockTree, Neighbour};

/// Consecutive positions along an axis.
#[derive(Clone, Copy, Debug)]
struct Span {
    /// The first position.
    first: CellIndex,
    /// The number of positions.
    count: CellCount,
}

impl Span {
    /// The interior cells of an axis.
    const fn interior(extent: AxisExtent) -> Self {
        assert!(extent.interior.value() > 0, "every axis has an interior cell");
        Self { first: CellIndex::new(extent.ghosts.value()), count: extent.interior }
    }

    /// Every cell of an axis, ghost cells included.
    const fn every(extent: AxisExtent) -> Self {
        assert!(extent.interior.value() > 0, "every axis has an interior cell");
        let cells = extent.interior.value() + 2 * extent.ghosts.value();
        Self { first: CellIndex::new(0), count: CellCount::new(cells) }
    }

    /// The cells of an axis that form one layer at its `side`.
    fn layer(extent: AxisExtent, side: Side, part: Part) -> Self {
        let (interior, ghosts) = (extent.interior.value(), extent.ghosts.value());
        assert!(interior >= ghosts, "a layer holds interior cells of one block");
        assert!(ghosts > 0 || interior == 1, "only an inactive axis has no ghost cells");
        let first = match (side, part) {
            (Side::Low, Part::Ghosts) => 0,
            (Side::Low, Part::Interior) => ghosts,
            (Side::High, Part::Interior) => interior,
            (Side::High, Part::Ghosts) => ghosts + interior,
        };
        assert!(first + ghosts <= interior + 2 * ghosts, "a layer lies within the block");
        Self { first: CellIndex::new(first), count: extent.ghosts }
    }

    /// The position after the last.
    const fn end(self) -> CellIndex {
        assert!(self.count.value() > 0, "a position follows the last one");
        CellIndex::new(self.first.value() + self.count.value())
    }

    /// Iterates over the positions in increasing order.
    fn positions(self) -> impl Iterator<Item = CellIndex> {
        let first = self.first.value();
        assert!(first.checked_add(self.count.value()).is_some(), "the positions fit in u32");
        self.count.indices().map(move |offset| CellIndex::new(first + offset.value()))
    }
}

/// Which of the two layers at a face.
#[derive(Clone, Copy, Debug)]
enum Part {
    /// The interior cells next to the face, which the neighbour across it reads.
    Interior,
    /// The ghost cells beyond the face.
    Ghosts,
}

/// The cells of a layer, as a box of positions in a block.
#[derive(Clone, Copy, Debug)]
struct Layer {
    /// Along x: the cells that the layer takes of a row.
    row: Span,
    /// Along y.
    along_y: Span,
    /// Along z.
    along_z: Span,
}

impl Layer {
    /// The layer `part` at `face` of a block of `layout`.
    fn new(layout: BlockLayout, face: Face, part: Part) -> Self {
        let Extents { row, along_y, along_z } = layout.shape().extents();
        match face.axis {
            Axis::AlongX => Self {
                row: Span::layer(row, face.side, part),
                along_y: Span::interior(along_y),
                along_z: Span::interior(along_z),
            },
            Axis::AlongY => Self {
                row: Span::every(row),
                along_y: Span::layer(along_y, face.side, part),
                along_z: Span::interior(along_z),
            },
            Axis::AlongZ => Self {
                row: Span::every(row),
                along_y: Span::every(along_y),
                along_z: Span::layer(along_z, face.side, part),
            },
        }
    }

    /// The values of the layer, in every one of `variables` variables.
    const fn values(self, variables: VariableCount) -> CellCount {
        assert!(variables.value() > 0, "a block holds at least one variable");
        let rows = self.along_y.count.value() * self.along_z.count.value();
        CellCount::new(self.row.count.value() * rows * variables.value())
    }

    /// Iterates over the rows that the layer takes cells of, in the order `[var][k][j]`.
    fn rows(self, variables: VariableCount) -> impl Iterator<Item = (VariableIndex, RowPosition)> {
        assert!(self.values(variables).value() > 0, "a layer that is copied holds values");
        let positions = move || {
            self.along_z.positions().flat_map(move |along_z| {
                self.along_y.positions().map(move |along_y| RowPosition { along_y, along_z })
            })
        };
        variable_indices(variables)
            .flat_map(move |variable| positions().map(move |position| (variable, position)))
    }
}

/// Returns the values of a layer across `axis` of a block of `layout`: the length of the slice
/// that [`layer_pack`] fills and [`layer_unpack`] reads. It is zero across an inactive axis.
///
/// It is at most a third of the block's values, since an active axis has at least as many interior
/// cells as ghost cells per side.
#[must_use]
pub fn layer_values(layout: BlockLayout, axis: Axis) -> CellCount {
    let layer = Layer::new(layout, Face { axis, side: Side::Low }, Part::Interior);
    let values = layer.values(layout.variables());
    assert!(values.value() <= layout.values().value().div_euclid(3), "a third of the block");
    values
}

/// Asserts that a slice of `found` values holds a layer across `axis` of a block of `layout`.
fn assert_holds_layer(layout: BlockLayout, axis: Axis, found: CellCount) {
    let expected = layer_values(layout, axis);
    assert!(expected.value() > 0, "a layer lies across an active axis, not {axis:?}");
    assert_eq!(found, expected, "the slice holds one layer across {axis:?}");
}

/// Copies the interior cells of `block` next to `face`, as many deep as there are ghost cells,
/// into `values`, in the order `[var][k][j][i]`.
///
/// The neighbour across `face` unpacks them at its own face, [`Face::opposite`]. The ghost cells
/// along the axes before that of `face` are copied too, so they are filled first. The axis is
/// active, and `values` holds [`layer_values`] values.
pub fn layer_pack(block: &Block<'_>, face: Face, values: &mut [f64]) {
    let layout = block.layout();
    assert_holds_layer(layout, face.axis, CellCount::from_usize(values.len()));
    let layer = Layer::new(layout, face, Part::Interior);
    let row_length = layout.shape().row_length();
    assert!(layer.row.end().value() <= row_length.value(), "the layer's cells lie within a row");
    let cells = layer.row.first.to_usize()..layer.row.end().to_usize();
    let runs = values.chunks_exact_mut(layer.row.count.to_usize());
    let state = block.state();
    assert_eq!(state.shape(), layout.shape(), "the state has the layout's shape");
    for ((variable, position), run) in layer.rows(layout.variables()).zip(runs) {
        let row = state.row(variable, position).get(cells.clone());
        run.copy_from_slice(row.expect("a layer's cells lie within a row"));
    }
}

/// Copies `values`, which the neighbour of `block` across `face` packed at the opposite face,
/// into the ghost cells of `face`. Every other cell is unchanged.
///
/// The axis is active, and `values` holds [`layer_values`] values.
pub fn layer_unpack(block: &mut BlockMut<'_>, face: Face, values: &[f64]) {
    let layout = block.layout();
    assert_holds_layer(layout, face.axis, CellCount::from_usize(values.len()));
    let layer = Layer::new(layout, face, Part::Ghosts);
    let row_length = layout.shape().row_length();
    assert!(layer.row.end().value() <= row_length.value(), "the layer's cells lie within a row");
    let cells = layer.row.first.to_usize()..layer.row.end().to_usize();
    let runs = values.chunks_exact(layer.row.count.to_usize());
    let state = block.state_mut();
    assert_eq!(state.shape(), layout.shape(), "the state has the layout's shape");
    for ((variable, position), run) in layer.rows(layout.variables()).zip(runs) {
        let row = state.row_mut(variable, position).get_mut(cells.clone());
        row.expect("a layer's cells lie within a row").copy_from_slice(run);
    }
}

/// Where the ghost cells of a block across one of its faces come from.
#[derive(Clone, Copy, Debug)]
enum Source {
    /// The block in this slot of the same pool.
    Slot(BlockIndex),
    /// Not from this pool: the caller of [`Exchange::fill_axis`] fills them.
    Outside(Neighbour),
}

/// Fills the ghost cells of the blocks of one pool from each other, one axis at a time.
///
/// A pool lends out its blocks in one walk over all of them, so a layer goes through a buffer:
/// for each side of the axis, every block packs its layer, and then every block unpacks its
/// neighbour's. The buffers hold one layer for each block, at most a third of the state: a tenth
/// for blocks of 16³ cells with 2 ghost cells per side.
///
/// They are allocated at init and are not part of the pool's own budget, so the caller takes
/// them out of the run's memory budget: for each block, 8 bytes for each value of the largest
/// layer, by [`layer_values`], over the three axes.
#[derive(Debug)]
pub struct Exchange {
    /// The layout of the blocks.
    layout: BlockLayout,
    /// For each face, in the order of [`Face::ALL`], the source of every slot's ghost cells.
    sources: [Box<[Source]>; 6],
    /// For each slot, space for the largest layer that its block packs.
    layers: Box<[Box<[f64]>]>,
}

impl Exchange {
    /// Builds the exchange for `pool`, whose slots hold the blocks `blocks` of `tree` in this
    /// order, and allocates its buffers.
    ///
    /// Any order of the blocks gives the same ghost cells. It asserts that `pool` holds a block
    /// for each of `blocks`, of the tree's size and at the tree's place, and that no block is
    /// listed twice.
    #[must_use]
    pub fn new(tree: &BlockTree, pool: &Pool, blocks: &[BlockNumber]) -> Self {
        let layout = pool.layout();
        let Extents { row, along_y, along_z } = layout.shape().extents();
        let size = tree.grid().block;
        let tree_cells = [size.row, size.along_y, size.along_z];
        let pool_cells = [row, along_y, along_z].map(|extent| extent.interior);
        assert_eq!(pool_cells, tree_cells, "the pool's blocks have the size of the tree's");
        let listed = u32::try_from(blocks.len()).map(BlockCount::new);
        assert_eq!(listed, Ok(pool.taken()), "every block of the pool is listed");
        for ((slot, block), &number) in pool.blocks().zip(blocks) {
            let expected = tree.geometry(number);
            assert_eq!(
                block.geometry(),
                expected,
                "a slot holds the block listed for it: {slot:?}, {number:?}"
            );
        }

        let mut slots: Box<[(BlockNumber, BlockIndex)]> =
            blocks.iter().copied().zip(pool.taken().indices()).collect();
        slots.sort_unstable();
        let distinct = slots.is_sorted_by(|(before, _), (after, _)| before < after);
        assert!(distinct, "each block is listed once");
        let sources: [Box<[Source]>; 6] = Face::ALL.map(|face| {
            let of_block = |&block: &BlockNumber| source(&slots, tree.neighbour(block, face));
            blocks.iter().map(of_block).collect()
        });

        let across = |axis: Axis| layer_values(layout, axis);
        let largest = across(Axis::AlongX).max(across(Axis::AlongY)).max(across(Axis::AlongZ));
        assert!(largest.value() > 0, "a block has an active axis");
        let layer = |_| vec![f64::NAN; largest.to_usize()].into_boxed_slice();
        let layers: Box<[Box<[f64]>]> = pool.taken().indices().map(layer).collect();
        assert_eq!(layers.len(), blocks.len(), "each block has a buffer");
        assert!(sources.iter().all(|of_face| of_face.len() == blocks.len()), "and a source");
        Self { layout, sources, layers }
    }

    /// Fills the ghost cells across `axis` of every block of `pool`: those with a neighbour in the
    /// pool from it, and the others by `fill_outside`.
    ///
    /// The caller fills the axes in the order x, y, z, and completes one, `fill_outside` included,
    /// before the next. `fill_outside` gets the block, the face and what lies across it:
    /// [`Neighbour::Boundary`], for a boundary condition to fill, or [`Neighbour::Block`] with
    /// a block that is not in the pool, whose layer [`layer_unpack`] takes from a slice. It is
    /// called once for each such face of an active axis. An inactive axis has no ghost cells, and
    /// nothing is done.
    ///
    /// `pool` is the one that [`Exchange::new`] got, or another with the same blocks in the same
    /// slots: only the layout and the number of blocks are asserted here.
    pub fn fill_axis<FillOutside: FnMut(&mut BlockMut<'_>, Face, Neighbour)>(
        &mut self,
        pool: &mut Pool,
        axis: Axis,
        mut fill_outside: FillOutside,
    ) {
        assert_eq!(pool.layout(), self.layout, "the pool has the exchange's layout");
        let held = u32::try_from(self.layers.len()).map(BlockCount::new);
        assert_eq!(held, Ok(pool.taken()), "the pool holds the exchange's blocks");
        let values = layer_values(self.layout, axis);
        if values.value() == 0 {
            return;
        }
        let faces = Face::ALL.into_iter().zip(&self.sources).filter(|(face, _)| face.axis == axis);
        for (face, sources) in faces {
            assert_eq!(sources.len(), self.layers.len(), "each block has a source and a buffer");
            for ((_, block), buffer) in pool.blocks().zip(&mut self.layers) {
                let layer = buffer.get_mut(..values.to_usize());
                layer_pack(&block, face.opposite(), layer.expect("a buffer holds any layer"));
            }
            let packed = |slot| layer_of(&self.layers, slot, values);
            for ((_, mut block), &from) in pool.blocks_mut().zip(sources) {
                match from {
                    Source::Slot(slot) => layer_unpack(&mut block, face, packed(slot)),
                    Source::Outside(neighbour) => fill_outside(&mut block, face, neighbour),
                }
            }
        }
    }
}

/// The source of the ghost cells across a face with `neighbour` beyond it, for a pool whose
/// blocks and their slots are `slots`, sorted.
fn source(slots: &[(BlockNumber, BlockIndex)], neighbour: Neighbour) -> Source {
    assert!(!slots.is_empty(), "the pool holds a block");
    let Neighbour::Block(number) = neighbour else {
        return Source::Outside(neighbour);
    };
    let found = slots.binary_search_by_key(&number, |&(block, _)| block).ok();
    let held = found.and_then(|place| slots.get(place));
    assert!(held.is_none_or(|&(block, _)| block == number), "the slot holds the neighbour");
    held.map_or(Source::Outside(neighbour), |&(_, slot)| Source::Slot(slot))
}

/// The layer of `values` values that the block in `slot` has packed into its buffer.
fn layer_of(buffers: &[Box<[f64]>], slot: BlockIndex, values: CellCount) -> &[f64] {
    assert!(values.value() > 0, "a layer across an active axis holds values");
    let position = usize::try_from(slot.value()).expect("usize holds every u32");
    let buffer = buffers.get(position).expect("a source is a slot of the pool");
    buffer.get(..values.to_usize()).expect("a buffer holds any layer")
}
