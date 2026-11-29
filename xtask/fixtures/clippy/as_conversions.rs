// expect: clippy::as_conversions
// An `as` cast, even a lossless one (ADR-0002).

/// Widens a byte.
pub fn widen(value: u8) -> u32 {
    value as u32
}
