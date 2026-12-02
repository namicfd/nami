// expect: clippy::missing_docs_in_private_items
// A private item without a doc comment.

/// A count whose private field has no doc comment.
#[derive(Debug)]
pub struct Count {
    value: u32,
}

impl Count {
    /// The private `value`, which the fixture needs read so that only its missing doc fires.
    pub fn get(&self) -> u32 {
        self.value
    }
}
