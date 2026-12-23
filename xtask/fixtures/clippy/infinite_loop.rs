// expect: clippy::infinite_loop
// A loop without an exit in a function that claims to return.

/// Spins forever.
pub fn spin() {
    loop {
        std::hint::spin_loop();
    }
}
