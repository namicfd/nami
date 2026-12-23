// expect: clippy::cast_possible_wrap
// A cast that may wrap to a negative number.

/// Reads an unsigned count as signed.
pub fn signed(value: u32) -> i32 {
    value as i32
}
