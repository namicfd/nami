// expect: missing_debug_implementations
// A public type without `Debug`.

/// A count that cannot be printed for debugging.
pub struct Opaque {
    /// The count.
    pub count: u32,
}
