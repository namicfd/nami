//! The fixed-capacity pool that holds the blocks' state (ADR-0038).
//!
//! The configuration sets a memory budget. [`Pool::new`] turns it into a number of block slots
//! and allocates every slot once, so the time loop does not allocate (ADR-0003). A block takes a
//! slot with [`Pool::take`]. When every slot is taken, taking another is an operating error that
//! reports the budget that one block more would need.
//!
//! New storage is NaN in `dev`, `test` and `release-checked` builds, so that a cell read before
//! it was written trips the finite-state assertions (`TIGER_STYLE.md`, Ghost cells). In
//! `release` builds it is zero.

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
        let pool = Self { layout, slots };
        assert_eq!(pool.capacity(), BlockCount::new(capacity), "every slot is allocated");
        assert!(u64::from(capacity) * block_bytes <= budget.bytes, "the pool fits the budget");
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

    /// Returns the number of slots taken by blocks.
    #[must_use]
    pub fn taken(&self) -> BlockCount {
        let taken = self.slots.iter().filter(|slot| slot.geometry.is_some()).count();
        let count = BlockCount::new(u32::try_from(taken).expect("a pool counts its slots in u32"));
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
        let block_bytes = pool_block_bytes(self.layout);
        let mut free = self.slots.iter_mut().zip(capacity.indices());
        let Some((slot, index)) = free.find(|(slot, _)| slot.geometry.is_none()) else {
            let needed_bytes = (u64::from(capacity.value()) + 1) * block_bytes;
            return Err(PoolError::Exhausted { capacity, needed_bytes });
        };
        slot.geometry = Some(geometry);
        let taken_after = self.taken().value();
        assert_eq!(taken_after, taken_before.value() + 1, "taking a block takes one slot");
        Ok(index)
    }

    /// Iterates over the blocks in their slots' order, for reading.
    pub fn blocks(&self) -> impl Iterator<Item = (BlockIndex, Block<'_>)> {
        let layout = self.layout;
        self.slots.iter().zip(self.capacity().indices()).filter_map(move |(slot, index)| {
            let geometry = slot.geometry?;
            assert_eq!(slot.values.len(), layout.values().to_usize(), "a slot holds one block");
            Some((index, Block::new(layout, geometry, &slot.values)))
        })
    }

    /// Iterates over the blocks in their slots' order, for reading and writing.
    pub fn blocks_mut(&mut self) -> impl Iterator<Item = (BlockIndex, BlockMut<'_>)> {
        let layout = self.layout;
        let capacity = self.capacity();
        self.slots.iter_mut().zip(capacity.indices()).filter_map(move |(slot, index)| {
            let geometry = slot.geometry?;
            assert_eq!(slot.values.len(), layout.values().to_usize(), "a slot holds one block");
            Some((index, BlockMut::new(layout, geometry, &mut slot.values)))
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
}
