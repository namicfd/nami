// expect: unused_qualifications
// A path qualified although its name is already in scope.

/// Wraps `value`.
pub fn wrap(value: u32) -> Option<u32> {
    Option::Some(value)
}
