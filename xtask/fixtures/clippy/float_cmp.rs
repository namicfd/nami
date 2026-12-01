// expect: clippy::float_cmp
// Exact equality between two computed floats (ADR-0005).

/// True if `left == right`, which two results one rounding error apart are not.
pub fn same(left: f64, right: f64) -> bool {
    left == right
}
