//! The exact cell averages of linear advection, called from outside `reference`, as an app would.
//!
//! An integration test is a crate of its own, so this file compiles only while the function, its
//! types and their fields are public.

use base::index::CellCount;
use reference::advection::{Profile, Shape, exact_cell_averages};
use reference::thresholds::EXACT_AVERAGE_ROUNDING;

// Goal: another crate can build a profile of each shape and evaluate its exact cell averages
// (exact-solution tier).
// Method: compare with averages worked out by hand. On 8 cells the pulse [0.25, 0.5) fills cells
// 2 and 3; a rotation of one cell and a shift of two move it along +x to cells 5 and 6, bitwise.
// On 4 cells the smooth profile's antiderivative 16 (x³/3 − x⁴/2 + x⁵/5) is 53/960 at 1/4 and
// 4/15 at 1/2, so its averages are 53/240 and 203/240, mirrored about x = 1/2, within the
// rounding bound that the function states.
#[test]
fn exact_cell_averages_is_callable_from_another_crate() {
    let pulse = Profile { shape: Shape::Pulse { start: 0.25, end: 0.5 }, rotation: 1 };
    let moved = exact_cell_averages(pulse, CellCount::new(8), 0.25);
    let moved_bits: Box<[u64]> = moved.iter().map(|average| average.to_bits()).collect();
    let expected_bits = [0.0_f64, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0].map(f64::to_bits);
    assert_eq!(*moved_bits, expected_bits, "the pulse fills cells 5 and 6 alone, got {moved:?}");

    let cells = CellCount::new(4);
    let smooth = Profile { shape: Shape::Smooth, rotation: 0 };
    let averages = exact_cell_averages(smooth, cells, 0.0);
    let expected = [53.0 / 240.0, 203.0 / 240.0, 203.0 / 240.0, 53.0 / 240.0];
    assert_eq!(averages.len(), expected.len(), "one average per cell");
    let bound = EXACT_AVERAGE_ROUNDING * f64::from(cells.value()) * f64::EPSILON;
    for (average, by_hand) in averages.iter().zip(expected) {
        let error = (average - by_hand).abs();
        assert!(error <= bound, "the average {average} must be {by_hand}, off by {error}");
    }
}
