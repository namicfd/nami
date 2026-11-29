// expect: clippy::dbg_macro
// A debugging print left in.

/// Prints and returns its argument.
pub fn trace(value: u32) -> u32 {
    dbg!(value)
}
