// expect: clippy::min_ident_chars
// A one-letter name that is not an equation symbol or a coordinate, and a two-letter one: with
// `min-ident-chars-threshold = 2`, both are too short. `f`, a flux, is allowed.

/// The sum of a count and a flux.
#[must_use]
pub fn total(n: u32, f: f64) -> f64 {
    let id = f64::from(n);
    id + f
}
