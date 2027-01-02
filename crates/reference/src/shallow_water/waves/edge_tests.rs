//! The test of `super` for the order in which a mean adds its nodes. `crate::shallow_water::tests`
//! holds the averages against closed forms and quadratures, within a rounding that hides the order.

use super::{NODES, Part, mean_over};

/// 1, y, y² and y³ at y = `place`.
fn powers(place: f64) -> [f64; 4] {
    assert!((0.0..=1.0).contains(&place), "{place} lies in [0, 1]");
    [1.0, place, place * place, place * place * place]
}

/// The bits of the means of [`powers`] over `part`, added up pair by pair in the order of
/// [`NODES`], each pair in the order of `signs`.
fn summed(part: Part, signs: [f64; 2]) -> [u64; 4] {
    let Part { start, end } = part;
    assert!(start < end, "the part has a length");
    let mut totals = [0.0; 4];
    for (node, share) in
        NODES.iter().flat_map(|(node, share)| signs.map(|sign| (sign * node, share)))
    {
        let place = start + (end - start) * f64::midpoint(1.0, node);
        for (total, value) in totals.iter_mut().zip(powers(place)) {
            *total += share * value;
        }
    }
    totals.map(f64::to_bits)
}

// Goal: a mean adds the nodes pair by pair in the order of `NODES`, the one left of the middle
// first, so that the exact averages keep their bits (ADR-0005): the other order within a pair has
// the same value and rounds differently. Method: the means of 1, y, y² and y³ over each eighth of
// [0, 1] have the bits of the sums written out in that order, and on at least one eighth the
// reversed pairs give others.
#[test]
fn a_mean_adds_the_node_left_of_the_middle_first() {
    let mut told_apart = 0;
    for eighth in 0..8_u32 {
        let [start, end] = [eighth, eighth + 1].map(|edge| f64::from(edge) / 8.0);
        let part = Part { start, end };
        let found = mean_over(part, powers).map(f64::to_bits);
        assert_eq!(found, summed(part, [-1.0, 1.0]), "the means over the eighth from {start}");
        told_apart += u32::from(found != summed(part, [1.0, -1.0]));
    }
    assert!(told_apart > 0, "the order shows in the bits of a mean");
}
