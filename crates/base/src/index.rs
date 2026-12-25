//! Typed indices, counts and field views (ADR-0002).
//!
//! nami's crates convert between their `u32` index types and `usize` only here, so the rest of
//! the code cannot mix up index spaces or truncate an index by accident. What tidy's `usize` rule
//! checks outside this module, and what it lets through, is in `cargo xtask rules`.

use core::ops::{Index, IndexMut};

// Widening u32 to usize must be lossless on every target nami supports.
const _: () = assert!(usize::BITS >= 32, "usize must hold every u32 index");

/// Position of a cell in a field or row, counted from zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellIndex(u32);

/// Number of cells in a field or row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellCount(u32);

impl CellIndex {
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

    /// Converts to `usize` for slice access. Always lossless.
    #[must_use]
    pub fn to_usize(self) -> usize {
        usize::try_from(self.0).expect("usize holds every u32 (checked at compile time)")
    }

    /// Converts from a `usize` position, asserting that it fits in `u32`.
    #[must_use]
    pub fn from_usize(position: usize) -> Self {
        let value = u32::try_from(position).expect("cell index must fit in u32 (ADR-0002)");
        Self(value)
    }
}

impl CellCount {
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

    /// Converts to `usize` for slice lengths. Always lossless.
    #[must_use]
    pub fn to_usize(self) -> usize {
        usize::try_from(self.0).expect("usize holds every u32 (checked at compile time)")
    }

    /// Converts from a slice length, asserting that it fits in `u32`.
    #[must_use]
    pub fn from_usize(length: usize) -> Self {
        let value = u32::try_from(length).expect("cell count must fit in u32 (ADR-0002)");
        Self(value)
    }

    /// Returns true if `index` addresses one of these cells.
    #[must_use]
    pub const fn contains(self, index: CellIndex) -> bool {
        index.0 < self.0
    }

    /// Iterates over every index from zero up to, not including, the count.
    pub fn indices(self) -> impl Iterator<Item = CellIndex> {
        (0..self.0).map(CellIndex)
    }

    /// Splits the cells into `parts` equal parts and returns the size of one, asserting that
    /// `parts` divides the count with no cell left over.
    #[must_use]
    pub const fn div_exact(self, parts: u32) -> Self {
        assert!(parts > 0, "cells are split into at least one part");
        assert!(self.0.is_multiple_of(parts), "the parts must split the cells with none left over");
        let part = self.0.div_euclid(parts);
        Self(part)
    }

    /// Splits the cells into `parts` parts and returns the size of the largest: the count
    /// divided by `parts`, rounded up.
    #[must_use]
    pub fn div_ceil(self, parts: u32) -> Self {
        assert!(parts > 0, "cells are split into at least one part");
        let part = self.0.div_ceil(parts);
        let (wide_part, wide_parts, cells) = (u64::from(part), u64::from(parts), u64::from(self.0));
        assert!(wide_part * wide_parts >= cells, "the parts hold every cell");
        assert!(
            part == 0 || (wide_part - 1) * wide_parts < cells,
            "no smaller part holds every cell"
        );
        Self(part)
    }
}

/// Read-only view of per-cell values, indexed by [`CellIndex`].
///
/// ```
/// use base::index::{CellCount, CellIndex, CellSlice};
///
/// let depths = [1.0, 2.0, 4.0];
/// let view = CellSlice::new(&depths);
/// assert_eq!(view.count(), CellCount::new(3), "one value per cell");
/// assert_eq!(view[CellIndex::new(2)], 4.0, "the third cell's value");
/// ```
#[derive(Clone, Copy, Debug)]
pub struct CellSlice<'a, T> {
    /// The borrowed values, one per cell: the value of cell `i` is at position `i`.
    ///
    /// Their length fits in a `u32`, since `new` asserts that it round-trips through
    /// [`CellCount`].
    values: &'a [T],
}

/// Mutable view of per-cell values, indexed by [`CellIndex`].
#[derive(Debug)]
pub struct CellSliceMut<'a, T> {
    /// The borrowed values, one per cell: the value of cell `i` is at position `i`.
    ///
    /// Their length fits in a `u32`, since `new` asserts that it round-trips through
    /// [`CellCount`].
    values: &'a mut [T],
}

impl<'a, T> CellSlice<'a, T> {
    /// Wraps a slice, asserting that its length fits in a [`CellCount`].
    #[must_use]
    pub fn new(values: &'a [T]) -> Self {
        let count = CellCount::from_usize(values.len());
        assert_eq!(count.to_usize(), values.len(), "length must round-trip through u32");
        Self { values }
    }

    /// Returns the number of cells.
    #[must_use]
    pub fn count(&self) -> CellCount {
        CellCount::from_usize(self.values.len())
    }

    /// Returns the underlying contiguous slice, for loops over rows (ADR-0003, ADR-0043).
    #[must_use]
    pub fn as_slice(&self) -> &'a [T] {
        self.values
    }
}

impl<'a, T> CellSliceMut<'a, T> {
    /// Wraps a mutable slice, asserting that its length fits in a [`CellCount`].
    #[must_use]
    pub fn new(values: &'a mut [T]) -> Self {
        let count = CellCount::from_usize(values.len());
        assert_eq!(count.to_usize(), values.len(), "length must round-trip through u32");
        Self { values }
    }

    /// Returns the number of cells.
    #[must_use]
    pub fn count(&self) -> CellCount {
        CellCount::from_usize(self.values.len())
    }

    /// Returns the underlying contiguous slice, for loops over rows (ADR-0003, ADR-0043).
    #[must_use]
    pub fn as_mut_slice(&mut self) -> &mut [T] {
        self.values
    }
}

// The single audited indexing site for typed gathers (ADR-0002, ADR-0003).
impl<T> Index<CellIndex> for CellSlice<'_, T> {
    type Output = T;

    fn index(&self, index: CellIndex) -> &T {
        assert!(self.count().contains(index), "cell index must be within the field");
        self.values.get(index.to_usize()).expect("bounds asserted above")
    }
}

impl<T> Index<CellIndex> for CellSliceMut<'_, T> {
    type Output = T;

    fn index(&self, index: CellIndex) -> &T {
        assert!(self.count().contains(index), "cell index must be within the field");
        self.values.get(index.to_usize()).expect("bounds asserted above")
    }
}

impl<T> IndexMut<CellIndex> for CellSliceMut<'_, T> {
    fn index_mut(&mut self, index: CellIndex) -> &mut T {
        assert!(self.count().contains(index), "cell index must be within the field");
        self.values.get_mut(index.to_usize()).expect("bounds asserted above")
    }
}

#[cfg(test)]
mod tests {
    use super::{CellCount, CellIndex, CellSlice, CellSliceMut};

    // Goal: conversions round-trip and `contains` matches the half-open range [0, count).
    #[test]
    fn index_and_count_conversions() {
        let count = CellCount::new(4);
        assert_eq!(count.value(), 4);
        assert_eq!(count.to_usize(), 4);
        assert_eq!(CellCount::from_usize(7).value(), 7);
        assert_eq!(CellIndex::from_usize(3).value(), 3);
        assert!(count.contains(CellIndex::new(3)));
        assert!(!count.contains(CellIndex::new(4)));
        let indices: Vec<u32> = count.indices().map(CellIndex::value).collect();
        assert_eq!(indices, [0, 1, 2, 3]);
    }

    // Goal: positions beyond u32 are rejected instead of silently truncated.
    #[test]
    #[should_panic(expected = "cell index must fit in u32")]
    fn from_usize_rejects_values_beyond_u32() {
        let position = usize::try_from(u64::from(u32::MAX) + 1).unwrap();
        let index = CellIndex::from_usize(position);
        unreachable!("from_usize must panic, not return {index:?}");
    }

    // Goal: `div_exact` and `div_ceil` give the size of a part, exact or rounded up. Method: one
    // count that splits evenly, one that does not, and the empty count.
    #[test]
    fn division_states_its_rounding() {
        assert_eq!(CellCount::new(12).div_exact(4), CellCount::new(3));
        assert_eq!(CellCount::new(0).div_exact(5), CellCount::new(0));
        assert_eq!(CellCount::new(12).div_ceil(4), CellCount::new(3));
        assert_eq!(CellCount::new(13).div_ceil(4), CellCount::new(4));
        assert_eq!(CellCount::new(0).div_ceil(5), CellCount::new(0));
    }

    // Goal: `div_exact` refuses a split that leaves cells over, instead of dropping them.
    #[test]
    #[should_panic(expected = "the parts must split the cells with none left over")]
    fn div_exact_rejects_a_remainder() {
        let part = CellCount::new(13).div_exact(4);
        unreachable!("div_exact must panic, not return {part:?}");
    }

    // Goal: both divisions refuse zero parts with their own message.
    #[test]
    #[should_panic(expected = "cells are split into at least one part")]
    fn div_exact_rejects_zero_parts() {
        let part = CellCount::new(4).div_exact(0);
        unreachable!("div_exact must panic, not return {part:?}");
    }

    // Goal: as `div_exact_rejects_zero_parts`, for `div_ceil`.
    #[test]
    #[should_panic(expected = "cells are split into at least one part")]
    fn div_ceil_rejects_zero_parts() {
        let part = CellCount::new(4).div_ceil(0);
        unreachable!("div_ceil must panic, not return {part:?}");
    }

    // Goal: typed gathers read and write the addressed cell.
    #[test]
    fn typed_gather_reads_and_writes() {
        let mut values = [1.0_f64, 2.0_f64, 3.0_f64];
        let mut field = CellSliceMut::new(&mut values);
        field[CellIndex::new(1)] = 5.0_f64;
        assert_eq!(field[CellIndex::new(1)].to_bits(), 5.0_f64.to_bits());
        let view = CellSlice::new(&values);
        assert_eq!(view.count(), CellCount::new(3));
        assert_eq!(view[CellIndex::new(2)].to_bits(), 3.0_f64.to_bits());
    }

    // Goal: a gather outside the field fails with the assertion message, not a generic panic.
    #[test]
    #[should_panic(expected = "cell index must be within the field")]
    fn typed_gather_rejects_out_of_range() {
        let values = [1.0_f64, 2.0_f64];
        let view = CellSlice::new(&values);
        let _: f64 = view[CellIndex::new(2)];
    }

    // Goal: both views hand out every value in order as one contiguous slice, meant for loops over
    // rows (ADR-0003, ADR-0043), and the mutable view counts its cells as the read-only one does.
    #[test]
    fn views_expose_every_cell() {
        let mut values = [1_u32, 2, 3];
        assert_eq!(CellSlice::new(&values).as_slice(), [1, 2, 3], "the read-only slice");
        let mut field = CellSliceMut::new(&mut values);
        assert_eq!(field.count(), CellCount::new(3), "the mutable view's count");
        field.as_mut_slice().copy_from_slice(&[4, 5, 6]);
        assert_eq!(values, [4, 5, 6], "a write through the mutable slice reaches every cell");
    }
}
