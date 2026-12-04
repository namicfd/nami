// expect: clippy::disallowed_names
// A binding named with an abbreviation that `clippy.toml`'s `disallowed-names` forbids.

/// Twice a value.
#[must_use]
pub fn doubled(value: u32) -> u32 {
    let tmp = value;
    tmp * 2
}
