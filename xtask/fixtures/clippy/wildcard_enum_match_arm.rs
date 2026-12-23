// expect: clippy::wildcard_enum_match_arm
// A wildcard arm that would swallow a new variant.

/// True if `order` is `Less`.
pub fn is_less(order: std::cmp::Ordering) -> bool {
    match order {
        std::cmp::Ordering::Less => true,
        _ => false,
    }
}
