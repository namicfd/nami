// expect: clippy::undocumented_unsafe_blocks
// An `unsafe` block without a `SAFETY:` comment.

/// Reads through a raw pointer.
pub fn read(pointer: *const u8) -> u8 {
    unsafe { *pointer }
}
