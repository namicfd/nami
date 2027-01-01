//! The test of `super` at its edge: a time at which the slope has moved the wave by a whole period.
//! `crate::shallow_water::tests` holds the averages against quadratures and the balance laws.

use base::index::CellCount;

use super::slope_averages;

// Goal: the slope moves the wave by fewer than N cells, the N − 1 and less that `slope_averages`
// looks through, and a later time is refused by that bound. Method: the shift is N t² cells, which
// at t = 1 is N = 64, the first whole number that is refused; the message names it.
#[test]
#[should_panic(expected = "the slope moves the wave by 64 cells")]
fn a_shift_by_a_whole_period_is_refused() {
    let averages = slope_averages(CellCount::new(64), 1.0);
    assert!(averages.is_empty(), "unreachable: the time must be refused");
}
