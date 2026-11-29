// expect: clippy::missing_assert_message
// An assertion without a message.

/// Checks that a count is positive.
pub fn check(count: u32) {
    assert!(count > 0);
}
