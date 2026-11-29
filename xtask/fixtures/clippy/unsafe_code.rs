// expect: unsafe_code
// An `unsafe` block outside crates/alloc-guard (ADR-0014).

/// Reads through a raw pointer.
pub fn read(pointer: *const u8) -> u8 {
    // SAFETY: the fixture is never run.
    unsafe { *pointer }
}
