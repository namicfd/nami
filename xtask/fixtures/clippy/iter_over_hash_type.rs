// expect: clippy::iter_over_hash_type
// A loop over a hash map, whose order is not deterministic (ADR-0005).

/// Sums the values in whatever order the map yields them.
pub fn total(map: &std::collections::HashMap<u32, u32>) -> u32 {
    let mut sum = 0_u32;
    for (_key, value) in map {
        sum = sum.wrapping_add(*value);
    }
    sum
}
