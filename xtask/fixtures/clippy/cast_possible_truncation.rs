// expect: clippy::cast_possible_truncation
// A cast that may drop high bits.

/// Narrows a count.
pub fn narrow(value: u64) -> u8 {
    value as u8
}
