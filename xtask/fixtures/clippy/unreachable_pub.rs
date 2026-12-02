// expect: unreachable_pub
// A `pub` item in a private module, so it is reachable only inside its crate.

/// Returns the answer, from a private module.
pub fn answer() -> u32 {
    private::ANSWER
}

mod private {
    /// The answer, `pub` although nothing outside the crate can reach it.
    pub const ANSWER: u32 = 42;
}
