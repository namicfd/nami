// expect: clippy::too_many_arguments
// Five parameters, where a parameter struct names each one at the call site.

/// Returns the sum of five counts.
pub fn sum(first: u32, second: u32, third: u32, fourth: u32, fifth: u32) -> u32 {
    first + second + third + fourth + fifth
}
