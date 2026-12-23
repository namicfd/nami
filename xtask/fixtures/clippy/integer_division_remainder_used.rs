// expect: clippy::integer_division_remainder_used
// `/` on integers, which does not say how it rounds.

/// Returns the number of whole pairs in `count`.
pub fn pairs(count: u32) -> u32 {
    count / 2
}
