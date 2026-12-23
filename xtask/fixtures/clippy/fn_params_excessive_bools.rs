// expect: clippy::fn_params_excessive_bools
// A `bool` parameter, where an enum with two named variants says which behaviour is meant.

/// Returns half of `value`, rounded up if `round_up`.
pub fn halve(value: u32, round_up: bool) -> u32 {
    if round_up { value.div_ceil(2) } else { value.div_euclid(2) }
}
