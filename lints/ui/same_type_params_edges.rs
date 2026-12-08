// UI test for `nami_same_type_params`, at the edges of what it reads: a pair of parameters that
// are patterns without a name fires as `_` and `_`, and so does a `# Symmetric` heading whose
// only text is under the next heading; a one-field union and a `# Symmetric` section whose text
// follows the heading with no blank line do not.

#[derive(Clone, Copy)]
struct Count(u32);

#[derive(Clone, Copy)]
union Bits {
    raw: u32,
}

// Each signature here has neighbours that a caller can swap.
fn destructured(Count(interior): Count, Count(ghosts): Count) -> u32 {
    interior - ghosts
}

/// The `# Symmetric` heading has no text of its own: the text below it is under `# Panics`.
///
/// # Symmetric
///
/// # Panics
///
/// Never: `min` does not panic.
fn borrowed_text(left: f64, right: f64) -> f64 {
    left.min(right)
}

// Nothing here is reported.
fn unions(low: Bits, high: Bits) -> bool {
    size_of_val(&low) == size_of_val(&high)
}

/// The smaller of `left` and `right`.
///
/// # Symmetric
/// The smaller of two values does not depend on their order.
fn smaller(left: f64, right: f64) -> f64 {
    left.min(right)
}

fn main() {
    let bits = Bits { raw: 1 };
    let _ = destructured(Count(3), Count(1)) + u32::from(unions(bits, bits));
    let _ = borrowed_text(1.0, 2.0) + smaller(1.0, 2.0);
}
