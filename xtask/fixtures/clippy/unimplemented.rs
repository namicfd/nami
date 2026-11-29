// expect: clippy::unimplemented
// An unimplemented body.

/// Never written.
pub fn never() {
    unimplemented!()
}
