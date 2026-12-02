// expect: clippy::else_if_without_else
// An `else if` chain that does not end in `else`, so its last case is left unsaid.

/// The sign of `value`: 1, -1, or 0 when no branch is taken.
pub fn sign(value: i32) -> i32 {
    let mut sign = 0;
    if value > 0 {
        sign = 1;
    } else if value < 0 {
        sign = -1;
    }
    sign
}
