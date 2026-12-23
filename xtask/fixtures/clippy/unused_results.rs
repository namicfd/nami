// expect: unused_results
// A result that is dropped without a word.

/// Drops the popped element.
pub fn drop_last(values: &mut Vec<u8>) {
    values.pop();
}
