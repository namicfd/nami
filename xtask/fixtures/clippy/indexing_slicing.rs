// expect: clippy::indexing_slicing
// Direct slice indexing (ADR-0003).

/// The element at `index`, or a panic.
pub fn element(values: &[u8], index: usize) -> u8 {
    values[index]
}
