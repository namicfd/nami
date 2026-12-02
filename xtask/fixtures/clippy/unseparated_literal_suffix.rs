// expect: clippy::unseparated_literal_suffix
// A literal suffix written without an underscore: `10u32`, not `10_u32`.

/// The largest count.
pub const COUNT_MAX: u32 = 10u32;
