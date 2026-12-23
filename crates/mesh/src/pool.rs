//! The fixed-capacity pool that holds the blocks' state (ADR-0038).
//!
//! The configuration sets a memory budget. [`Pool::new`] turns it into a number of block slots
//! and allocates every slot once, so the time loop does not allocate (ADR-0003). A block takes a
//! slot with [`Pool::take`]. When every slot is taken, taking another is an operating error that
//! reports the budget that one block more would need.
//!
//! Blocks take the slots in order from the first, and no block gives its slot back, so the taken
//! slots are the first [`Pool::taken`] ones. The walks over the blocks, [`Pool::blocks`] and
//! [`Pool::blocks_mut`], stop after them: they cost the blocks, not the capacity, so a large
//! budget does not slow the stages of a run of few blocks down. It still costs init the time
//! to allocate and fill every slot.
//!
//! New storage is NaN in `dev`, `test` and `release-checked` builds, so that a cell read before
//! it was written trips the finite-state assertions (`TIGER_STYLE.md`, Ghost cells and buffer
//! bleeds). In `release` builds it is zero.

use core::fmt;
use std::error;

use crate::block::{Block, BlockLayout, BlockMut, Geometry};

/// Bytes that one value of a block's state takes.
const VALUE_BYTES: u64 = 8;
const _: () = assert!(size_of::<f64>() == 8, "a value of the state is an f64 of 8 bytes");

/// What new storage holds: NaN in builds with debug assertions, zero in `release`.
const NEW_STORAGE_FILL: f64 = if cfg!(debug_assertions) { f64::NAN } else { 0.0 };

/// The memory that a run may spend on the state of its blocks, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryBudget {
    /// The budget, in bytes.
    pub bytes: u64,
}

/// Position of a block's slot in a pool, counted from zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockIndex(u32);

/// Number of blocks, or of slots for them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockCount(u32);

impl BlockIndex {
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

impl BlockCount {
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

    /// Iterates over every index from zero up to, not including, the count.
    pub fn indices(self) -> impl Iterator<Item = BlockIndex> {
        (0..self.0).map(BlockIndex)
    }
}

/// Why a pool could not be built, or could not give out a block.
///
/// The variants are `non_exhaustive`, so only this crate builds one, where its fields hold the
/// invariant that `Display` asserts. Other crates read the fields by matching with `..`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolError {
    /// The budget does not hold the state of a single block.
    #[non_exhaustive]
    BudgetBelowOneBlock {
        /// The configured budget.
        budget_bytes: u64,
        /// The bytes of one block's state.
        block_bytes: u64,
    },
    /// The budget holds more blocks than a [`BlockCount`] can count.
    #[non_exhaustive]
    CapacityBeyondCount {
        /// The blocks that the budget holds.
        blocks: u64,
    },
    /// Every slot of the pool is taken.
    #[non_exhaustive]
    Exhausted {
        /// The slots of the pool, every one taken.
        capacity: BlockCount,
        /// The budget that would have held one block more.
        needed_bytes: u64,
    },
}

impl fmt::Display for PoolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::BudgetBelowOneBlock { budget_bytes, block_bytes } => {
                assert!(budget_bytes < block_bytes, "the budget is below one block");
                write!(
                    f,
                    "the memory budget of {budget_bytes} bytes does not hold one block, which \
                     needs {block_bytes} bytes"
                )
            }
            Self::CapacityBeyondCount { blocks } => {
                assert!(blocks > u64::from(u32::MAX), "the blocks exceed a count");
                write!(f, "the memory budget holds {blocks} blocks, more than a pool can count")
            }
            Self::Exhausted { capacity, needed_bytes } => {
                assert!(needed_bytes > 0, "one block more needs memory");
                write!(
                    f,
                    "all {} blocks of the pool are taken; one more needs a memory budget of \
                     {needed_bytes} bytes",
                    capacity.value()
                )
            }
        }
    }
}

impl error::Error for PoolError {}

/// The storage of every block of a run, allocated once from a memory budget.
#[derive(Debug)]
pub struct Pool {
    /// The cells and variables of every block.
    layout: BlockLayout,
    /// The slots, as many as the budget holds. A slot is taken once it has a geometry.
    slots: Box<[Slot]>,
    /// The number of slots taken. They are the first ones; every slot after them is free.
    taken: BlockCount,
}

/// The storage of one block.
#[derive(Debug)]
struct Slot {
    /// Where the block lies, or `None` while the slot is free.
    geometry: Option<Geometry>,
    /// The block's state, exactly `layout.values()` values.
    values: Box<[f64]>,
}

impl Pool {
    /// Allocates as many slots for blocks of `layout` as `budget` holds, every one free.
    ///
    /// # Errors
    ///
    /// [`PoolError::BudgetBelowOneBlock`] if the budget does not hold one block, and
    /// [`PoolError::CapacityBeyondCount`] if it holds more than [`BlockCount`] can count.
    pub fn new(layout: BlockLayout, budget: MemoryBudget) -> Result<Self, PoolError> {
        let block_bytes = pool_block_bytes(layout);
        let capacity_wide = budget.bytes.div_euclid(block_bytes);
        if capacity_wide == 0 {
            return Err(PoolError::BudgetBelowOneBlock { budget_bytes: budget.bytes, block_bytes });
        }
        let Ok(capacity) = u32::try_from(capacity_wide) else {
            return Err(PoolError::CapacityBeyondCount { blocks: capacity_wide });
        };
        let values = layout.values();
        let slots: Box<[Slot]> = BlockCount::new(capacity)
            .indices()
            .map(|_| Slot {
                geometry: None,
                values: vec![NEW_STORAGE_FILL; values.to_usize()].into_boxed_slice(),
            })
            .collect();
        let pool = Self { layout, slots, taken: BlockCount::new(0) };
        assert_eq!(pool.capacity(), BlockCount::new(capacity), "every slot is allocated");
        assert!(u64::from(capacity) * block_bytes <= budget.bytes, "the pool fits the budget");
        // #[gamma::skip(literal.int_increment, reason = "two blocks more pass the budget too")]
        let next_bytes = (u64::from(capacity) + 1) * block_bytes;
        assert!(next_bytes > budget.bytes, "the pool holds as many blocks as the budget does");
        assert_eq!(pool.taken(), BlockCount::new(0), "every slot starts free");
        Ok(pool)
    }

    /// Returns the cells and variables of every block.
    #[must_use]
    pub const fn layout(&self) -> BlockLayout {
        self.layout
    }

    /// Returns the number of slots, taken or free.
    #[must_use]
    pub fn capacity(&self) -> BlockCount {
        let capacity = u32::try_from(self.slots.len());
        let count = BlockCount::new(capacity.expect("`Pool::new` makes at most `u32::MAX` slots"));
        assert!(count.value() > 0, "`Pool::new` makes at least one slot");
        count
    }

    /// Returns the number of slots taken by blocks, which are the first ones. It reads a count
    /// that [`Pool::take`] keeps, and walks no slot.
    #[must_use]
    pub fn taken(&self) -> BlockCount {
        let count = self.taken;
        assert!(count <= self.capacity(), "no more slots are taken than exist");
        count
    }

    /// Takes the first free slot for a block at `geometry`, and returns its index. The slot's
    /// state is as it was: new storage, NaN in builds with debug assertions.
    ///
    /// # Errors
    ///
    /// [`PoolError::Exhausted`] if every slot is taken, with the budget that one block more
    /// would need.
    pub fn take(&mut self, geometry: Geometry) -> Result<BlockIndex, PoolError> {
        geometry.assert_admissible();
        let taken_before = self.taken();
        let capacity = self.capacity();
        if taken_before == capacity {
            let needed_bytes = (u64::from(capacity.value()) + 1) * pool_block_bytes(self.layout);
            return Err(PoolError::Exhausted { capacity, needed_bytes });
        }
        let mut slots = self.slots.iter_mut().zip(capacity.indices());
        let free = slots.find(|(slot, _)| slot.geometry.is_none());
        let (slot, index) = free.expect("a pool with fewer blocks than slots has a free one");
        assert_eq!(index.value(), taken_before.value(), "the first free slot follows the taken");
        slot.geometry = Some(geometry);
        let beyond_free = slots.next().is_none_or(|(after, _)| after.geometry.is_none());
        assert!(beyond_free, "the slot after the new one is free, when there is one");
        self.taken = BlockCount::new(taken_before.value() + 1);
        Ok(index)
    }

    /// Iterates over the blocks in their slots' order, for reading. The walk stops after the
    /// taken slots.
    pub fn blocks(&self) -> impl Iterator<Item = (BlockIndex, Block<'_>)> {
        let layout = self.layout;
        self.slots.iter().zip(self.taken().indices()).map(move |(slot, index)| {
            let geometry = slot.geometry.expect("the first `taken` slots are taken");
            assert_eq!(slot.values.len(), layout.values().to_usize(), "a slot holds one block");
            (index, Block::new(layout, geometry, &slot.values))
        })
    }

    /// Iterates over the blocks in their slots' order, for reading and writing. The walk stops
    /// after the taken slots.
    pub fn blocks_mut(&mut self) -> impl Iterator<Item = (BlockIndex, BlockMut<'_>)> {
        let layout = self.layout;
        let taken = self.taken();
        self.slots.iter_mut().zip(taken.indices()).map(move |(slot, index)| {
            let geometry = slot.geometry.expect("the first `taken` slots are taken");
            assert_eq!(slot.values.len(), layout.values().to_usize(), "a slot holds one block");
            (index, BlockMut::new(layout, geometry, &mut slot.values))
        })
    }
}

/// The bytes of one block's state in `layout`.
fn pool_block_bytes(layout: BlockLayout) -> u64 {
    let values = u64::from(layout.values().value());
    assert!(values > 0, "a block holds values");
    values * VALUE_BYTES
}

#[cfg(test)]
mod tests {
    use base::index::{CellCount, CellIndex};
    use base::rows::{RowPosition, VariableCount, VariableIndex};

    use super::{BlockCount, BlockIndex, MemoryBudget, Pool, PoolError};
    use crate::block::{AxisGeometry, BlockLayout, Geometry, InteriorCells};

    /// Blocks of 8 interior cells along x and one ghost cell on each side, with 2 variables:
    /// 20 values, 160 bytes.
    fn layout() -> BlockLayout {
        let interior = InteriorCells {
            row: CellCount::new(8),
            along_y: CellCount::new(1),
            along_z: CellCount::new(1),
        };
        BlockLayout::new(interior, CellCount::new(1), VariableCount::new(2))
    }

    /// The bytes of one block of [`layout`].
    const BLOCK_BYTES: u64 = 20 * 8;

    /// A block at the origin with cells of width ⅛.
    fn geometry() -> Geometry {
        let row = AxisGeometry { origin: 0.0, spacing: 0.125 };
        let single = AxisGeometry { origin: 0.0, spacing: 1.0 };
        Geometry { row, along_y: single, along_z: single }
    }

    // Goal: the pool holds as many blocks as fit in the budget, rounded down, and refuses a
    // budget below one block. Method: budgets of exactly 3 blocks, one byte short of 4, one
    // byte short of 1, and the error's numbers.
    #[test]
    fn capacity_comes_from_the_memory_budget() {
        assert_eq!(layout().values(), CellCount::new(20));
        let exact = Pool::new(layout(), MemoryBudget { bytes: 3 * BLOCK_BYTES }).unwrap();
        assert_eq!(exact.capacity(), BlockCount::new(3));
        assert_eq!(exact.taken(), BlockCount::new(0));
        let short = Pool::new(layout(), MemoryBudget { bytes: 4 * BLOCK_BYTES - 1 }).unwrap();
        assert_eq!(short.capacity(), BlockCount::new(3));
        let below = Pool::new(layout(), MemoryBudget { bytes: BLOCK_BYTES - 1 }).unwrap_err();
        assert_eq!(
            below,
            PoolError::BudgetBelowOneBlock {
                budget_bytes: BLOCK_BYTES - 1,
                block_bytes: BLOCK_BYTES
            }
        );
        let beyond = Pool::new(layout(), MemoryBudget { bytes: u64::MAX }).unwrap_err();
        assert_eq!(
            beyond,
            PoolError::CapacityBeyondCount { blocks: u64::MAX.div_euclid(BLOCK_BYTES) }
        );
    }

    // Goal: taking a block from a full pool is an operating error that reports the budget one
    // block more would need, and the blocks already taken stay. Method: a pool of two slots,
    // taken three times.
    #[test]
    fn exhausting_the_pool_is_an_error() {
        let mut pool = Pool::new(layout(), MemoryBudget { bytes: 2 * BLOCK_BYTES }).unwrap();
        assert_eq!(pool.take(geometry()), Ok(BlockIndex::new(0)));
        assert_eq!(pool.take(geometry()), Ok(BlockIndex::new(1)));
        let exhausted = pool.take(geometry()).unwrap_err();
        assert_eq!(
            exhausted,
            PoolError::Exhausted { capacity: BlockCount::new(2), needed_bytes: 3 * BLOCK_BYTES }
        );
        assert_eq!(
            exhausted.to_string(),
            "all 2 blocks of the pool are taken; one more needs a memory budget of 480 bytes"
        );
        assert_eq!(pool.taken(), BlockCount::new(2));
        let taken: Vec<BlockIndex> = pool.blocks().map(|(index, _)| index).collect();
        assert_eq!(taken, [BlockIndex::new(0), BlockIndex::new(1)]);
    }

    // Goal: the count of taken slots, where the walks over the blocks stop, agrees with a walk
    // of every slot: the taken slots are the first ones, the walks visit every block and only
    // blocks, and a walk's size hint is the count, where one that filtered every slot would hint
    // at the capacity. Method: a pool of 4 slots, taken one at a time until a take is refused;
    // before each take, a full walk of the slots against `taken`, and the blocks the walks visit.
    #[test]
    fn the_taken_count_agrees_with_a_full_walk() {
        let capacity: u32 = 4;
        let budget = MemoryBudget { bytes: u64::from(capacity) * BLOCK_BYTES };
        let mut pool = Pool::new(layout(), budget).unwrap();
        for taken in 0..=capacity {
            let full: Vec<bool> = pool.slots.iter().map(|slot| slot.geometry.is_some()).collect();
            let first: Vec<bool> = (0..capacity).map(|slot| slot < taken).collect();
            assert_eq!(full, first, "the taken slots are the first {taken}");
            assert_eq!(pool.taken(), BlockCount::new(taken), "the count is the full walk's");
            let blocks: Vec<BlockIndex> = BlockCount::new(taken).indices().collect();
            let hint = (blocks.len(), Some(blocks.len()));
            assert_eq!(pool.blocks().size_hint(), hint, "reading hints at the {taken} blocks");
            assert_eq!(pool.blocks_mut().size_hint(), hint, "writing hints at the {taken} blocks");
            let read: Vec<BlockIndex> = pool.blocks().map(|(index, _)| index).collect();
            let written: Vec<BlockIndex> = pool.blocks_mut().map(|(index, _)| index).collect();
            assert_eq!(read, blocks, "reading walks the {taken} blocks");
            assert_eq!(written, blocks, "writing walks the {taken} blocks");
            if taken < capacity {
                assert_eq!(pool.take(geometry()), Ok(BlockIndex::new(taken)));
            }
        }
        let refused = pool.take(geometry());
        assert!(matches!(refused, Err(PoolError::Exhausted { .. })), "the full pool refuses");
        assert_eq!(pool.taken(), BlockCount::new(capacity), "a refused take takes no slot");
    }

    // Goal: every value of a new block is NaN in the builds that run tests (`dev`, `test`,
    // `release-checked`), so that reading a cell before writing it fails the finite-state checks.
    // Method: take every slot of a pool and read every value of every variable through rows; in
    // a `release` build, which has no debug assertions, the fill is zero instead.
    #[test]
    fn new_storage_is_nan_in_checked_builds() {
        let mut pool = Pool::new(layout(), MemoryBudget { bytes: 2 * BLOCK_BYTES }).unwrap();
        assert_eq!(pool.take(geometry()), Ok(BlockIndex::new(0)));
        assert_eq!(pool.take(geometry()), Ok(BlockIndex::new(1)));
        let position = RowPosition { along_y: CellIndex::new(0), along_z: CellIndex::new(0) };
        let (build, new_storage): (&str, fn(&f64) -> bool) = if cfg!(debug_assertions) {
            ("checked", |value| value.to_bits() == f64::NAN.to_bits())
        } else {
            ("release", |value| value.to_bits() == 0)
        };
        let mut values_read = 0;
        for (_, block) in pool.blocks() {
            let rows = block.state();
            for variable in 0..2 {
                let row = rows.row(VariableIndex::new(variable), position);
                assert!(row.iter().all(new_storage), "new storage in a {build} build");
                values_read += row.len();
            }
        }
        assert_eq!(values_read, 2 * 20, "every value of both blocks is read");
    }

    // Goal: the two errors of `Pool::new` say what was configured and what one block needs.
    // Method: build each from a budget and format it.
    #[test]
    fn budget_errors_report_the_bytes() {
        let below = Pool::new(layout(), MemoryBudget { bytes: 100 }).unwrap_err();
        assert_eq!(
            below.to_string(),
            "the memory budget of 100 bytes does not hold one block, which needs 160 bytes"
        );
        let beyond = Pool::new(layout(), MemoryBudget { bytes: u64::MAX }).unwrap_err();
        assert_eq!(
            beyond.to_string(),
            "the memory budget holds 115292150460684697 blocks, more than a pool can count"
        );
    }

    // Goal: formatting a `BudgetBelowOneBlock` whose budget does hold a block, which `Pool::new`
    // never builds, fails its assertion instead of printing a false message.
    #[test]
    #[should_panic(expected = "the budget is below one block")]
    fn a_budget_error_with_room_for_a_block_is_a_bug() {
        let wrong = PoolError::BudgetBelowOneBlock { budget_bytes: 160, block_bytes: 160 };
        let text = wrong.to_string();
        unreachable!("formatting must panic, not return {text}");
    }

    // Goal: as `a_budget_error_with_room_for_a_block_is_a_bug`, for a `CapacityBeyondCount`
    // whose blocks fit in a count.
    #[test]
    #[should_panic(expected = "the blocks exceed a count")]
    fn a_capacity_error_within_a_count_is_a_bug() {
        let wrong = PoolError::CapacityBeyondCount { blocks: u64::from(u32::MAX) };
        let text = wrong.to_string();
        unreachable!("formatting must panic, not return {text}");
    }

    // Goal: as `a_budget_error_with_room_for_a_block_is_a_bug`, for an `Exhausted` that claims
    // one block more needs no memory.
    #[test]
    #[should_panic(expected = "one block more needs memory")]
    fn an_exhausted_error_needing_no_memory_is_a_bug() {
        let wrong = PoolError::Exhausted { capacity: BlockCount::new(2), needed_bytes: 0 };
        let text = wrong.to_string();
        unreachable!("formatting must panic, not return {text}");
    }

    // Goal: a block at an inadmissible geometry is refused before it takes a slot. Method: a
    // spacing of zero along x.
    #[test]
    #[should_panic(expected = "the spacing is positive")]
    fn a_zero_spacing_is_rejected() {
        let mut pool = Pool::new(layout(), MemoryBudget { bytes: BLOCK_BYTES }).unwrap();
        let flat = Geometry { row: AxisGeometry { origin: 0.0, spacing: 0.0 }, ..geometry() };
        let index = pool.take(flat);
        unreachable!("Pool::take must panic, not return {index:?}");
    }
}
