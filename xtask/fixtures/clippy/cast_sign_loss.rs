// expect: clippy::cast_sign_loss
// A cast that may lose the sign.

/// Reads a signed offset as unsigned.
pub fn unsigned(value: i32) -> u32 {
    value as u32
}
