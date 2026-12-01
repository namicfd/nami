// expect: clippy::too_long_first_doc_paragraph
// A doc comment whose first paragraph runs on past clippy's 200 characters, instead of one short
// sentence before a blank line.

/// Returns the answer, which this function has always returned and always will, whatever the
/// caller asks and whenever it asks, because the answer does not depend on the question, on the
/// time of day or on anything else that the caller could pass in.
///
/// The second paragraph is where the detail belongs.
pub fn answer() -> u32 {
    42
}
