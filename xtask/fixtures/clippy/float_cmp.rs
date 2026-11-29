// expect: clippy::float_cmp
// Exact equality between two computed floats (ADR-0005).

/// True if two floats are bitwise equal in value.
pub fn same(left: f64, right: f64) -> bool {
    left == right
}
