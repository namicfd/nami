// expect: unused_lifetimes
// A lifetime parameter that nothing uses.

/// Returns `value`.
pub fn same<'unused>(value: u32) -> u32 {
    value
}
