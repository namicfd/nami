// expect: clippy::impl_trait_in_params
// An `impl Trait` argument, not a named generic parameter.

/// Applies `operation` to `value`.
pub fn apply(value: u32, operation: impl Fn(u32) -> u32) -> u32 {
    operation(value)
}
