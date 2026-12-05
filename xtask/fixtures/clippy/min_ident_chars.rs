// expect: clippy::min_ident_chars
// A one-letter name that is not an equation symbol, and a two-letter one: with
// `min-ident-chars-threshold = 2`, both are too short. `f`, a flux, is allowed. A trait
// implementation's parameter that keeps the trait's name, `n` in `Iterator::nth`, is not
// reported (ADR-20261204-1501, point 3).

/// The sum of a count and a flux.
#[must_use]
pub fn total(n: u32, f: f64) -> f64 {
    let id = f64::from(n);
    id + f
}

/// Counts up from its value.
#[derive(Debug)]
pub struct Counter(pub u32);

impl Iterator for Counter {
    type Item = u32;

    fn next(&mut self) -> Option<u32> {
        self.0 = self.0.checked_add(1)?;
        Some(self.0)
    }

    fn nth(&mut self, n: usize) -> Option<u32> {
        let skipped = u32::try_from(n).ok()?;
        self.0 = self.0.checked_add(skipped)?;
        self.next()
    }
}
