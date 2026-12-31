//! The block tree: which blocks cover the domain, in which order, and which of them touch
//! (ADR-0038, point 2).
//!
//! Until refinement the tree is its root grid: blocks of one size at level 0, which divide the
//! domain along each axis. [`BlockTree`] holds their Morton keys, sorted, and a block's
//! [`BlockNumber`] is its key's place in that order. Everything else is computed when it is asked
//! for: a block's cells and geometry from its key, its neighbour across a face by a step of the
//! key's corner and a binary search, and the blocks of a member of a team ([`Share`]) from the
//! number of blocks. So only [`BlockTree::new`] allocates.
//!
//! A block's number counts the blocks of the whole run. Its slot in a pool, a [`BlockIndex`],
//! counts those of the pool. A pool that takes the blocks of one [`BlockRange`], in order, holds
//! block b in the slot that [`BlockRange::slot`] gives.

use core::fmt;
use std::error;

use base::index::{CellCount, CellIndex};
use base::morton::{COORDINATE_BITS, Key};

use crate::block::{AxisGeometry, Geometry, InteriorCells};
use crate::ghost::{Axis, Face, Side};
use crate::pool::{BlockCount, BlockIndex};

/// The level of every block of the root grid.
const ROOT_LEVEL: u32 = 0;

/// The most blocks that the root grid may have along an axis: what a key's coordinate can count.
const BLOCKS_ALONG_AXIS_MAX: u32 = 1 << COORDINATE_BITS;

/// A block's place in the tree's order, counted from zero over all blocks of the run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockNumber(u32);

impl BlockNumber {
    /// Returns the raw `u32` value.
    #[must_use]
    pub const fn value(self) -> u32 {
        self.0
    }
}

/// What lies beyond a face of the domain, the same for every face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Topology {
    /// The opposite face of the domain: every face of a block has a neighbour.
    Periodic,
    /// Nothing: the face is a boundary, whose ghost cells a boundary condition fills.
    Bounded,
}

/// The domain and the blocks that a tree divides it into.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RootGrid {
    /// The cells of the whole domain along each axis.
    pub domain: InteriorCells,
    /// The interior cells of each block along each axis.
    pub block: InteriorCells,
    /// Where the domain's cells lie: its lower faces, and the spacing of every block.
    pub geometry: Geometry,
    /// What lies beyond the domain's faces.
    pub topology: Topology,
}

/// Why a [`RootGrid`] has no tree.
///
/// The variants are `non_exhaustive`, so only this crate builds one, where its fields hold the
/// invariant that `Display` asserts. Other crates read the fields by matching with `..`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeError {
    /// The blocks do not divide the domain along an axis.
    #[non_exhaustive]
    Indivisible {
        /// The axis.
        axis: Axis,
        /// The domain's cells along it.
        domain: CellCount,
        /// A block's cells along it.
        block: CellCount,
    },
    /// The blocks have one cell along an axis on which the domain has more. A block has no ghost
    /// cells along an axis of one cell, so it could not read its neighbours.
    #[non_exhaustive]
    SingleCell {
        /// The axis.
        axis: Axis,
        /// The domain's cells along it.
        domain: CellCount,
    },
    /// There are more blocks along an axis than a Morton key can number (ADR-0038, point 2).
    #[non_exhaustive]
    BeyondKey {
        /// The axis.
        axis: Axis,
        /// The blocks along it.
        blocks: u32,
    },
    /// There are more blocks than a [`BlockCount`] can count.
    #[non_exhaustive]
    BeyondCount {
        /// The blocks of the grid.
        blocks: u64,
    },
}

impl fmt::Display for TreeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Indivisible { axis, domain, block } => {
                let (cells, size) = (domain.value(), block.value());
                assert!(!cells.is_multiple_of(size), "the blocks leave cells over");
                let name = axis_name(axis);
                write!(f, "blocks of {size} cells along {name} do not divide the domain's {cells}")
            }
            Self::SingleCell { axis, domain } => {
                assert!(domain.value() > 1, "the domain has several cells along the axis");
                write!(
                    f,
                    "blocks of 1 cell along {} are too small for the domain's {}: a block needs at \
                     least 2 cells along an axis on which the domain has more than one",
                    axis_name(axis),
                    domain.value()
                )
            }
            Self::BeyondKey { axis, blocks } => {
                assert!(blocks > BLOCKS_ALONG_AXIS_MAX, "a key cannot number the blocks");
                write!(
                    f,
                    "the domain has {blocks} blocks along {}, and at most {BLOCKS_ALONG_AXIS_MAX} \
                     are possible",
                    axis_name(axis)
                )
            }
            Self::BeyondCount { blocks } => {
                assert!(blocks > u64::from(u32::MAX), "the blocks exceed a count");
                write!(f, "the domain has {blocks} blocks, and at most {} are possible", u32::MAX)
            }
        }
    }
}

impl error::Error for TreeError {}

/// What a block has across one of its faces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Neighbour {
    /// This block, which is the block itself when it spans a periodic domain along the axis.
    Block(BlockNumber),
    /// Nothing: the face is on the domain's boundary.
    Boundary,
}

/// One member of a team that shares the blocks out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Share {
    /// The member, counted from zero.
    pub member: u32,
    /// The members of the team.
    pub members: u32,
}

impl Share {
    /// The member's blocks, of `blocks` in all: from ⌊member · blocks / members⌋ up to, not
    /// including, where the next member's start.
    fn range(self, blocks: BlockCount) -> BlockRange {
        let Self { member, members } = self;
        assert!(member < members, "the member is one of the team: {self:?}");
        assert!(members <= blocks.value(), "every member has a block: {self:?} of {blocks:?}");
        let start = |of_member: u32| {
            let product = u64::from(of_member) * u64::from(blocks.value());
            let quotient = product.div_euclid(u64::from(members));
            u32::try_from(quotient).expect("a member's first block is at most the block count")
        };
        let (first, end) = (start(member), start(member + 1));
        assert!(end <= blocks.value(), "the member's blocks exist");
        let least = blocks.value().div_euclid(members);
        assert!(end - first >= least, "the member has the least share");
        assert!(end - first <= least + 1, "the member has at most one block more");
        BlockRange { first: BlockNumber(first), count: BlockCount::new(end - first) }
    }
}

/// Blocks that follow each other in the tree's order: those of one member, and of its pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockRange {
    /// The first block.
    first: BlockNumber,
    /// The blocks: at least one.
    count: BlockCount,
}

impl BlockRange {
    /// Returns the number of blocks, at least one.
    #[must_use]
    pub const fn count(self) -> BlockCount {
        self.count
    }

    /// Iterates over the blocks in the tree's order.
    pub fn numbers(self) -> impl Iterator<Item = BlockNumber> {
        let end = self.first.0.checked_add(self.count.value());
        assert!(end.is_some(), "the blocks' numbers fit in u32: {self:?}");
        self.count.indices().map(move |slot| BlockNumber(self.first.0 + slot.value()))
    }

    /// Returns the slot of `block` in a pool that took the blocks of this range in order, or
    /// `None` if the block is not in the range.
    #[must_use]
    pub fn slot(self, block: BlockNumber) -> Option<BlockIndex> {
        assert!(self.count.value() > 0, "a range holds a block");
        let slot = block.0.checked_sub(self.first.0).filter(|&slot| slot < self.count.value());
        slot.map(BlockIndex::new)
    }
}

/// The blocks of a run, as their Morton keys in order.
#[derive(Debug)]
pub struct BlockTree {
    /// The domain and its division into blocks.
    grid: RootGrid,
    /// The blocks along x, y and z.
    blocks_along: [u32; 3],
    /// The key of every block, in increasing order.
    keys: Box<[Key]>,
}

impl BlockTree {
    /// Divides the domain of `grid` into blocks, and allocates their keys: 8 bytes for each block.
    ///
    /// It asserts that every axis of the domain and of a block has a cell, that the geometry is
    /// admissible, and that the domain's upper faces are finite and above its origin. The caller
    /// compares a block's cells with the ghost width and the number of blocks with the memory
    /// budget, neither of which the tree knows. The keys of `u32::MAX` blocks, the most that
    /// this accepts, take 32 GiB, so a caller whose grid comes from the configuration refuses
    /// blocks that exceed the budget before it calls this.
    ///
    /// # Errors
    ///
    /// The [`TreeError`] of the first axis, x before y before z, whose blocks do not divide the
    /// domain, have a single cell where the domain has more, or are too many for a key; then
    /// [`TreeError::BeyondCount`] if all blocks are too many for a [`BlockCount`].
    pub fn new(grid: RootGrid) -> Result<Self, TreeError> {
        grid.geometry.assert_admissible();
        let (blocks_along, count) = blocks_count(&grid)?;
        assert_upper_faces(&grid);
        let [along_x, along_y, _] = blocks_along;
        let mut keys: Box<[Key]> = count
            .indices()
            .map(|place| {
                let row = place.value().div_euclid(along_x);
                let corner = [
                    place.value().rem_euclid(along_x),
                    row.rem_euclid(along_y),
                    row.div_euclid(along_y),
                ];
                Key::new(ROOT_LEVEL, corner)
            })
            .collect();
        keys.sort_unstable();
        assert!(keys.is_sorted_by(|before, after| before < after), "each block has its own key");
        let tree = Self { grid, blocks_along, keys };
        assert_eq!(tree.count(), count, "the tree holds every block");
        Ok(tree)
    }

    /// Returns the domain and its division into blocks.
    #[must_use]
    pub const fn grid(&self) -> RootGrid {
        self.grid
    }

    /// Returns the number of blocks, at least one.
    #[must_use]
    pub fn count(&self) -> BlockCount {
        let count = u32::try_from(self.keys.len()).expect("`new` counts the blocks in u32");
        assert!(count > 0, "a domain has a block");
        BlockCount::new(count)
    }

    /// Returns the key of every block, in the tree's order: that of block b is at position b.
    #[must_use]
    pub fn keys(&self) -> &[Key] {
        &self.keys
    }

    /// Returns the number of the block whose key is `key`, or `None` if the tree has none.
    #[must_use]
    pub fn number(&self, key: Key) -> Option<BlockNumber> {
        let position = self.keys.binary_search(&key).ok()?;
        let number = u32::try_from(position).expect("`new` counts the blocks in u32");
        assert!(number < self.count().value(), "the block is one of the tree's");
        Some(BlockNumber(number))
    }

    /// Returns the first interior cell of `block` along x, y and z, counted in the cells of the
    /// domain.
    #[must_use]
    pub fn first_cell(&self, block: BlockNumber) -> [CellIndex; 3] {
        let [along_x, along_y, along_z] = self.corner(block);
        let RootGrid { domain, block: cells, .. } = self.grid;
        let first = [
            CellIndex::new(along_x * cells.row.value()),
            CellIndex::new(along_y * cells.along_y.value()),
            CellIndex::new(along_z * cells.along_z.value()),
        ];
        let inside = by_axis(domain).into_iter().zip(first).all(|(axis, cell)| axis.contains(cell));
        assert!(inside, "a block starts inside the domain: {first:?} of {domain:?}");
        first
    }

    /// Returns where `block` lies.
    ///
    /// Its origin along an axis is x₀ + f Δx, rounded as written, for the domain's origin x₀ and
    /// the block's first cell f: the bits that a single block over the domain gives this face as
    /// `origin + cell * spacing`. A cell's position computed from the block's own origin rounds
    /// once more, so it may differ from the single block's in the last bits. A caller that needs
    /// the same bits computes it from the domain's geometry and [`BlockTree::first_cell`].
    #[must_use]
    pub fn geometry(&self, block: BlockNumber) -> Geometry {
        let [first_x, first_y, first_z] = self.first_cell(block);
        let domain = self.grid.geometry;
        let geometry = Geometry {
            row: axis_from(domain.row, first_x),
            along_y: axis_from(domain.along_y, first_y),
            along_z: axis_from(domain.along_z, first_z),
        };
        geometry.assert_admissible();
        geometry
    }

    /// Returns what `block` has across `face`.
    ///
    /// Along an axis with one block, that is the block itself in a periodic domain and the
    /// boundary in a bounded one, also when the axis is inactive and has no ghost cells to fill.
    #[must_use]
    pub fn neighbour(&self, block: BlockNumber, face: Face) -> Neighbour {
        let [along_x, along_y, along_z] = self.corner(block);
        let [blocks_x, blocks_y, blocks_z] = self.blocks_along;
        let step = |place: u32, blocks: u32| self.step(place, face.side, blocks);
        let beyond = match face.axis {
            Axis::AlongX => step(along_x, blocks_x).map(|next| [next, along_y, along_z]),
            Axis::AlongY => step(along_y, blocks_y).map(|next| [along_x, next, along_z]),
            Axis::AlongZ => step(along_z, blocks_z).map(|next| [along_x, along_y, next]),
        };
        let Some(corner) = beyond else {
            assert_eq!(self.grid.topology, Topology::Bounded, "a periodic domain has no boundary");
            return Neighbour::Boundary;
        };
        let number = self.number(Key::new(ROOT_LEVEL, corner));
        Neighbour::Block(number.expect("the tree holds every block of the root grid"))
    }

    /// Returns the blocks of the member that `share` names: a contiguous range, whose size
    /// differs by at most one block from any other member's.
    ///
    /// The ranges of all members, in order, are the tree's blocks in order. It asserts that no
    /// member is without a block, so a caller whose number of members comes from the
    /// configuration refuses more members than blocks before it calls this.
    #[must_use]
    pub fn range(&self, share: Share) -> BlockRange {
        share.range(self.count())
    }

    /// The place of `block` in the root grid along x, y and z, counted in blocks.
    fn corner(&self, block: BlockNumber) -> [u32; 3] {
        assert!(block.0 < self.count().value(), "the block is one of the tree's: {block:?}");
        let position = usize::try_from(block.0).expect("usize holds every u32");
        let key = self.keys.get(position).expect("the assertion above bounds the block");
        assert_eq!(key.level(), ROOT_LEVEL, "every block is in the root grid");
        key.corner()
    }

    /// The place next to `place` on `side`, along an axis of `blocks` blocks, or `None` beyond
    /// the boundary.
    fn step(&self, place: u32, side: Side, blocks: u32) -> Option<u32> {
        assert!(place < blocks, "the block is inside the grid: {place} of {blocks}");
        let (inside, around) = match side {
            Side::Low => (place.checked_sub(1), blocks - 1),
            Side::High => (Some(place + 1).filter(|&next| next < blocks), 0),
        };
        let beyond = match self.grid.topology {
            Topology::Periodic => Some(inside.unwrap_or(around)),
            Topology::Bounded => inside,
        };
        assert!(beyond.is_none_or(|next| next < blocks), "the neighbour is inside the grid");
        beyond
    }
}

/// The blocks of `grid` along x, y and z, and in all, or why it has no tree.
fn blocks_count(grid: &RootGrid) -> Result<([u32; 3], BlockCount), TreeError> {
    let axes = [Axis::AlongX, Axis::AlongY, Axis::AlongZ];
    let cells = by_axis(grid.domain).into_iter().zip(by_axis(grid.block));
    let mut blocks_along = [0_u32; 3];
    for ((axis, (domain, block)), blocks) in axes.into_iter().zip(cells).zip(&mut blocks_along) {
        assert!(domain.value() > 0, "every axis of the domain has a cell");
        assert!(block.value() > 0, "every axis of a block has a cell");
        if !domain.value().is_multiple_of(block.value()) {
            return Err(TreeError::Indivisible { axis, domain, block });
        }
        if block.value() == 1 && domain.value() > 1 {
            return Err(TreeError::SingleCell { axis, domain });
        }
        *blocks = domain.div_exact(block.value()).value();
        if *blocks > BLOCKS_ALONG_AXIS_MAX {
            return Err(TreeError::BeyondKey { axis, blocks: *blocks });
        }
    }
    // Each factor is at most 2¹⁹, so the product is at most 2⁵⁷.
    let blocks: u64 = blocks_along.iter().map(|&blocks| u64::from(blocks)).product();
    assert!(blocks > 0, "a domain has a block");
    let count = u32::try_from(blocks).map_err(|_| TreeError::BeyondCount { blocks })?;
    Ok((blocks_along, BlockCount::new(count)))
}

/// Asserts that the domain of `grid` ends at a finite position above its origin along each axis.
fn assert_upper_faces(grid: &RootGrid) {
    let Geometry { row, along_y, along_z } = grid.geometry;
    for (axis, cells) in [row, along_y, along_z].into_iter().zip(by_axis(grid.domain)) {
        let upper = axis.origin + f64::from(cells.value()) * axis.spacing;
        assert!(upper.is_finite(), "the domain's upper face is finite: {axis:?}, {cells:?}");
        assert!(upper > axis.origin, "the domain has a width: {axis:?}, {cells:?}");
    }
}

/// The cells along x, y and z.
const fn by_axis(cells: InteriorCells) -> [CellCount; 3] {
    [cells.row, cells.along_y, cells.along_z]
}

/// The part of the domain's axis `domain` that starts at its cell `first`.
fn axis_from(domain: AxisGeometry, first: CellIndex) -> AxisGeometry {
    let AxisGeometry { origin, spacing } = domain;
    let block_origin = origin + f64::from(first.value()) * spacing;
    assert!(block_origin.is_finite(), "the domain's faces are finite: {domain:?}, {first:?}");
    assert!(block_origin >= origin, "a block starts at the domain's origin or above it");
    AxisGeometry { origin: block_origin, spacing }
}

/// The name of `axis` in a message.
const fn axis_name(axis: Axis) -> &'static str {
    match axis {
        Axis::AlongX => "x",
        Axis::AlongY => "y",
        Axis::AlongZ => "z",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cells along x, y and z.
    fn cells([row, along_y, along_z]: [u32; 3]) -> InteriorCells {
        InteriorCells {
            row: CellCount::new(row),
            along_y: CellCount::new(along_y),
            along_z: CellCount::new(along_z),
        }
    }

    /// A domain of `domain` cells in blocks of `block`, with cells of another width along each
    /// axis, from an origin that is not zero.
    fn grid(domain: [u32; 3], block: [u32; 3], topology: Topology) -> RootGrid {
        let geometry = Geometry {
            row: AxisGeometry { origin: -1.0, spacing: 0.1 },
            along_y: AxisGeometry { origin: 0.0, spacing: 0.25 },
            along_z: AxisGeometry { origin: 2.0, spacing: 0.3 },
        };
        RootGrid { domain: cells(domain), block: cells(block), geometry, topology }
    }

    /// Every block of `tree`, in order.
    fn numbers(tree: &BlockTree) -> impl Iterator<Item = BlockNumber> {
        tree.range(Share { member: 0, members: 1 }).numbers()
    }

    /// The first cell of `block` along x, y and z, as raw numbers.
    fn first(tree: &BlockTree, block: BlockNumber) -> [u32; 3] {
        tree.first_cell(block).map(CellIndex::value)
    }

    /// The refusal of `grid`, which has no tree.
    fn refusal(domain: [u32; 3], block: [u32; 3]) -> TreeError {
        blocks_count(&grid(domain, block, Topology::Periodic)).unwrap_err()
    }

    // Goal: the blocks are those of the root grid, each once, in the Morton order of ADR-0038:
    // x fastest within each cube of 2 × 2 × 2 blocks, and one cube after the other. Method: a
    // grid of 3 × 2 × 2 blocks of 4 × 3 × 2 cells, whose order is written out, and a count of
    // the blocks over every cell of the domain.
    #[test]
    fn the_blocks_cover_the_domain_once_in_morton_order() {
        let tree = BlockTree::new(grid([12, 6, 4], [4, 3, 2], Topology::Bounded)).unwrap();
        assert_eq!(tree.count(), BlockCount::new(12), "3 × 2 × 2 blocks");
        let corners: Vec<[u32; 3]> = tree.keys().iter().map(|key| key.corner()).collect();
        let expected = [
            [0, 0, 0],
            [1, 0, 0],
            [0, 1, 0],
            [1, 1, 0],
            [0, 0, 1],
            [1, 0, 1],
            [0, 1, 1],
            [1, 1, 1],
            [2, 0, 0],
            [2, 1, 0],
            [2, 0, 1],
            [2, 1, 1],
        ];
        assert_eq!(corners, expected, "the full cube, then the half one");
        for (number, &key) in numbers(&tree).zip(tree.keys()) {
            assert_eq!(tree.number(key), Some(number), "a block's number is its key's place");
        }
        assert_eq!(tree.number(Key::new(0, [3, 0, 0])), None, "no block beyond the domain");
        assert_eq!(tree.number(Key::new(1, [1, 0, 0])), None, "no block of another level");

        let mut covered = [0_u32; 12 * 6 * 4];
        for block in numbers(&tree) {
            let [low_x, low_y, low_z] = first(&tree, block);
            for cell in 0..4 * 3 * 2_u32 {
                let along_x = low_x + cell.rem_euclid(4);
                let along_y = low_y + cell.div_euclid(4).rem_euclid(3);
                let along_z = low_z + cell.div_euclid(12);
                let position = along_x + 12 * (along_y + 6 * along_z);
                covered[usize::try_from(position).unwrap()] += 1;
            }
        }
        assert_eq!(covered, [1; 12 * 6 * 4], "each cell is in one block");
    }

    // Goal: a block's origin has the bits of the face that a single block over the domain
    // computes, origin + cell · spacing, and its spacing is the domain's. Method: every block of a
    // grid whose spacings 0.1 and 0.3 are not exact, with enough cells that a block's place along
    // the axis times its rounded width, or a fused product, gives other bits, and its last block
    // in numbers.
    #[test]
    fn a_block_starts_at_a_face_of_the_domain() {
        let tree = BlockTree::new(grid([30, 6, 30], [3, 3, 3], Topology::Bounded)).unwrap();
        let axes = |geometry: Geometry| [geometry.row, geometry.along_y, geometry.along_z];
        let domain = axes(tree.grid().geometry);
        for block in numbers(&tree) {
            let places = axes(tree.geometry(block)).into_iter().zip(first(&tree, block));
            for ((place, cell), whole) in places.zip(domain) {
                let face = whole.origin + f64::from(cell) * whole.spacing;
                assert_eq!(place.origin.to_bits(), face.to_bits(), "{block:?}: {place:?}");
                assert_eq!(place.spacing.to_bits(), whole.spacing.to_bits(), "one spacing");
            }
        }
        assert_eq!(first(&tree, BlockNumber(199)), [27, 3, 27], "the last block's first cell");
        let last = axes(tree.geometry(BlockNumber(199))).map(|axis| axis.origin);
        let expected = [-1.0 + 27.0 * 0.1, 0.75, 2.0 + 27.0 * 0.3];
        assert_eq!(last.map(f64::to_bits), expected.map(f64::to_bits), "the last block's origin");
    }

    // Goal: a domain whose upper face overflows is refused when the tree is made, not when the
    // geometry of its last block is asked for.
    #[test]
    #[should_panic(expected = "the domain's upper face is finite")]
    fn a_domain_without_a_finite_upper_face_is_rejected() {
        let shape = grid([1, 1, 8], [1, 1, 4], Topology::Periodic);
        let wide = AxisGeometry { origin: 0.0, spacing: 1.0e308 };
        let geometry = Geometry { along_z: wide, ..shape.geometry };
        let tree = BlockTree::new(RootGrid { geometry, ..shape });
        unreachable!("BlockTree::new must panic, not return {tree:?}");
    }

    // Goal: the neighbour across a face is the block whose cells touch the face, through the
    // domain's opposite face when it is periodic, and there is none across the face of a bounded
    // one. Method: for each block and face, a search over the first cells of all blocks, which
    // `the_blocks_cover_the_domain_once_in_morton_order` checks, without a step of a key or a
    // search by key; in 1D, 2D and 3D, with numbers of blocks that are not powers of two.
    #[test]
    fn neighbours_match_a_search_over_every_block() {
        let shapes = [
            ([10, 1, 1], [2, 1, 1]),
            ([1, 9, 1], [1, 3, 1]),
            ([6, 1, 8], [2, 1, 4]),
            ([10, 6, 4], [2, 2, 2]),
        ];
        for (domain, block_cells) in shapes {
            for topology in [Topology::Periodic, Topology::Bounded] {
                let tree = BlockTree::new(grid(domain, block_cells, topology)).unwrap();
                neighbours_match(&tree);
            }
        }
    }

    /// Checks each neighbour in `tree` against a search for the block that starts at the cell
    /// beyond the face.
    fn neighbours_match(tree: &BlockTree) {
        for (block, face) in numbers(tree).flat_map(|block| Face::ALL.map(|face| (block, face))) {
            let wanted = cell_beyond(tree, block, face);
            let mut found = numbers(tree).filter(|&other| Some(first(tree, other)) == wanted);
            let expected = found.next().map_or(Neighbour::Boundary, Neighbour::Block);
            assert_eq!(found.next(), None, "one block starts at {wanted:?}");
            assert_eq!(expected == Neighbour::Boundary, wanted.is_none(), "{wanted:?}");
            let neighbour = tree.neighbour(block, face);
            assert_eq!(neighbour, expected, "{:?}, {block:?}, {face:?}", tree.grid());
        }
    }

    /// The first cell of the block that touches `face` of `block`, from the cells alone, or
    /// `None` beyond the boundary.
    fn cell_beyond(tree: &BlockTree, block: BlockNumber, face: Face) -> Option<[u32; 3]> {
        let axes = [Axis::AlongX, Axis::AlongY, Axis::AlongZ];
        let axis = axes.iter().position(|&other| other == face.axis).unwrap();
        let RootGrid { domain, block: size, topology, .. } = tree.grid();
        let extent = i64::from(by_axis(domain)[axis].value());
        let shift = i64::from(by_axis(size)[axis].value());
        let mut cell = first(tree, block);
        let moved = match face.side {
            Side::Low => i64::from(cell[axis]) - shift,
            Side::High => i64::from(cell[axis]) + shift,
        };
        if topology == Topology::Bounded && !(0..extent).contains(&moved) {
            return None;
        }
        cell[axis] = u32::try_from(moved.rem_euclid(extent)).unwrap();
        Some(cell)
    }

    // Goal: the only block of a periodic domain is its own neighbour across all six faces, along
    // inactive axes too, and that of a bounded domain has none.
    #[test]
    fn a_single_block_is_its_own_periodic_neighbour() {
        let periodic = BlockTree::new(grid([8, 4, 1], [8, 4, 1], Topology::Periodic)).unwrap();
        let bounded = BlockTree::new(grid([8, 4, 1], [8, 4, 1], Topology::Bounded)).unwrap();
        assert_eq!(periodic.keys(), [Key::new(0, [0, 0, 0])], "one block, whose key is 0");
        let only = BlockNumber(0);
        for face in Face::ALL {
            assert_eq!(periodic.neighbour(only, face), Neighbour::Block(only), "{face:?}");
            assert_eq!(bounded.neighbour(only, face), Neighbour::Boundary, "{face:?}");
        }
    }

    // Goal: the members' ranges, in order, are all blocks in order, each member has a block, and
    // no member has two more than another; and a block's slot in the pool of a range counts from
    // the range's first block. Method: every number of members of up to 13 blocks, and u32::MAX
    // blocks, whose products with a member's number pass u32.
    #[test]
    fn the_partition_is_contiguous_and_even_to_one_block() {
        for blocks in 1..=13_u32 {
            let line = grid([2 * blocks, 1, 1], [2, 1, 1], Topology::Periodic);
            let tree = BlockTree::new(line).unwrap();
            for members in 1..=blocks {
                partition_is_even(&tree, members);
            }
        }
        let every = BlockCount::new(u32::MAX);
        let last = Share { member: 6, members: 7 }.range(every);
        let end = last.first.value() + last.count().value();
        assert_eq!(end, u32::MAX, "the last member's range ends with the blocks");
        assert_eq!(last.count().value(), u32::MAX.div_ceil(7), "⌈(2³² − 1) / 7⌉ blocks");
    }

    /// Checks the ranges of `members` members of `tree`, and the slots of each.
    fn partition_is_even(tree: &BlockTree, members: u32) {
        let shares = (0..members).map(|member| Share { member, members });
        let ranges: Vec<BlockRange> = shares.map(|share| tree.range(share)).collect();
        let joined = ranges.iter().flat_map(|range| range.numbers());
        assert!(joined.eq(numbers(tree)), "every block once, in order: {ranges:?}");
        let sizes = ranges.iter().map(|range| range.count().value());
        let (least, most) = (sizes.clone().min().unwrap(), sizes.max().unwrap());
        assert!(least >= 1, "every member has a block: {ranges:?}");
        assert!(most - least <= 1, "sizes from {least} to {most}: {ranges:?}");
        for range in ranges {
            let slots = range.numbers().map(|block| range.slot(block));
            assert!(slots.eq(range.count().indices().map(Some)), "slots in order: {range:?}");
            let held = numbers(tree).filter(|&block| range.slot(block).is_some());
            assert!(held.eq(range.numbers()), "no other block has a slot: {range:?}");
        }
    }

    // Goal: more members than blocks, which would leave one without a block, are the caller's
    // bug, which an assertion stops.
    #[test]
    #[should_panic(expected = "every member has a block")]
    fn more_members_than_blocks_are_rejected() {
        let range = Share { member: 0, members: 4 }.range(BlockCount::new(3));
        unreachable!("the range must panic, not be {range:?}");
    }

    // Goal: blocks that leave cells of the domain over are refused, with an error that names the
    // axis and both numbers of cells. Method: each axis in turn, a block larger than the domain,
    // and two wrong axes, of which the first is named.
    #[test]
    fn a_block_that_does_not_divide_the_domain_is_refused() {
        let error = BlockTree::new(grid([10, 1, 1], [4, 1, 1], Topology::Periodic)).unwrap_err();
        let message = "blocks of 4 cells along x do not divide the domain's 10";
        assert_eq!(error.to_string(), message);
        let along_y = "blocks of 5 cells along y do not divide the domain's 8";
        assert_eq!(refusal([4, 8, 1], [4, 5, 1]).to_string(), along_y);
        let along_z = "blocks of 8 cells along z do not divide the domain's 4";
        assert_eq!(refusal([4, 1, 4], [4, 1, 8]).to_string(), along_z, "a block too large");
        assert_eq!(refusal([4, 8, 9], [4, 5, 2]).to_string(), along_y, "the first wrong axis");
    }

    // Goal: blocks of one cell along an axis on which the domain has more are refused, although
    // they divide it, since such a block has no ghost cells there. A domain of one cell along an
    // axis is inactive there and keeps blocks of one.
    #[test]
    fn a_block_of_one_cell_across_an_active_axis_is_refused() {
        let message = "blocks of 1 cell along y are too small for the domain's 4: a block needs at \
                       least 2 cells along an axis on which the domain has more than one";
        assert_eq!(refusal([8, 4, 1], [4, 1, 1]).to_string(), message);
        let tree = BlockTree::new(grid([8, 1, 1], [4, 1, 1], Topology::Periodic)).unwrap();
        assert_eq!(tree.count(), BlockCount::new(2), "y and z are inactive");
    }

    // Goal: a grid of more blocks than a key can number along an axis, or than a count can count
    // in all, is refused, and one at either limit is not. Method: the counts alone, so that no
    // test allocates 2³² keys: 2¹⁹ blocks along z and one more, and 65535 × 65537 = 2³² − 1
    // blocks and 65536 × 65536.
    #[test]
    fn too_many_blocks_are_refused() {
        let count = |domain, block| {
            blocks_count(&grid(domain, block, Topology::Periodic)).map(|(_, count)| count.value())
        };
        assert_eq!(count([2, 1, 1 << 20], [2, 1, 2]), Ok(1 << 19), "2¹⁹ blocks along z");
        let along_z = "the domain has 524289 blocks along z, and at most 524288 are possible";
        assert_eq!(refusal([2, 1, (1 << 20) + 2], [2, 1, 2]).to_string(), along_z);
        assert_eq!(count([2 * 65535, 2 * 65537, 1], [2, 2, 1]), Ok(u32::MAX), "2³² − 1 blocks");
        let in_all = "the domain has 4294967296 blocks, and at most 4294967295 are possible";
        assert_eq!(refusal([1 << 17, 1 << 17, 1], [2, 2, 1]).to_string(), in_all);
    }

    // Goal: a block that the tree does not have, such as one of another tree, is the caller's
    // bug, which an assertion stops.
    #[test]
    #[should_panic(expected = "the block is one of the tree's")]
    fn a_block_beyond_the_tree_is_rejected() {
        let tree = BlockTree::new(grid([8, 1, 1], [4, 1, 1], Topology::Periodic)).unwrap();
        let cell = tree.first_cell(BlockNumber(2));
        unreachable!("first_cell must panic, not return {cell:?}");
    }
}
