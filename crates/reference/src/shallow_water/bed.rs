//! The exact cell averages of the two smooth solutions over a bed that is not flat, which anchor
//! the bed's source term (the M3 plan, The references, Problems; ADR-0042, point 2).
//!
//! **The steady flow over a bump** has the uniform discharge hu = q and the depth h = h₀ m, with
//! h₀ = 1/g, q = 0.3 h₀ and m = 1 − ¼ φ, φ = 16x² (1 − x)². The bed follows from Bernoulli's
//! relation, u²/2 + g (h + b) = const (SWASHES, arXiv:1110.0288, equation 8), with b = 0 where
//! φ = 0: g b = ¼ φ − ½ 0.3² (m⁻² − 1). It is a bump of height 0.022.
//!
//! The averages come from the Gauss–Legendre rule on eight nodes, by which h and hu, polynomials
//! of degree 8 at most, are exact. m⁻² is no polynomial. The rule's error on its average over a
//! cell has a bound from Cauchy's estimate: within R = ⅛ of the middle of a cell, in the complex
//! plane, |x (1 − x)| ≤ (½ + R)², so |m| ≥ 1 − 4 (½ + R)⁴ > 0.38 and |m⁻²| < 6.6. The terms of its
//! Taylor series from the 16th on, which alone the rule may miss, add up to at most
//! 6.6 (w/R)¹⁶/(1 − w/R) at a distance of w = 1/(2N) or less, and the rule's mean of them and the
//! exact one each see no more than that. At N ≥ 64, where w/R ≤ 1/16, the two differ by at most
//! 14.1 · 2⁻⁶⁴ < 8 · 10⁻¹⁹, and the average of b errs by 0.0046 times as much, below 4 · 10⁻²¹.
//!
//! **The wave on a uniform slope** is the simple wave over the bed b = s (1 − x) with g s = 2. With
//! H(X, t) and U(X, t) the simple wave over a flat bed (`super::waves`), continued with period 1,
//! it is h = H(x − t², t) and u = U(x − t², t) + 2t: in a frame that speeds up by g s = 2, water on
//! the slope moves as it does over a flat bed. So the averages of h and hu are those of H and H U +
//! 2t H, N t² cells to the left, and at the times when that is a whole number they are exact but
//! for rounding. Those of b are its values at the cells' middles.

use base::index::CellCount;

use super::exact::GRAVITY;
use super::smooth::SmoothWave;
use super::waves::{Part, flat_averages, mean_over};

/// The share of the depth h₀ that the steady flow loses over the crest of the bump.
const DIP: f64 = 0.25;

/// The Froude number u/c of the steady flow where the bed is 0, with c = 1 there.
const FROUDE: f64 = 0.3;

/// The fall g s of the bed of the wave on a slope, by which it speeds the water up.
pub(crate) const FALL: f64 = 2.0;

/// The fewest cells that the bound of the rule's error on the steady flow's bed is derived for.
const STEADY_CELLS_MIN: u32 = 64;

/// h, hu, hv and b of the steady flow where φ is `profile`.
pub(crate) fn steady_flow(profile: f64) -> [f64; 4] {
    assert!((0.0..=1.0).contains(&profile), "φ = {profile} lies in [0, 1]");
    let share = 1.0 - DIP * profile;
    let kinetic = 0.5 * (FROUDE * FROUDE) * ((share * share).recip() - 1.0);
    let height = DIP * profile - kinetic;
    assert!(height >= 0.0, "the bed is a bump, not {height} deep");
    [share / GRAVITY, FROUDE / GRAVITY, 0.0, height / GRAVITY]
}

/// The height b of the bed of the wave on a slope at x, s (1 − x).
pub(crate) fn slope_bed(position: f64) -> f64 {
    assert!(position.is_finite(), "the position {position} is finite");
    let height = FALL * (1.0 - position) / GRAVITY;
    assert!(height.is_finite(), "the bed has a height at {position}");
    height
}

/// The averages of the steady flow on `cells` cells, at every time.
pub(super) fn steady_averages(cells: CellCount) -> Box<[[f64; 4]]> {
    let count = cells.value();
    assert!(count >= STEADY_CELLS_MIN, "the bed's quadrature is derived for N ≥ 64, not {count}");
    assert!(count.is_power_of_two(), "the cell edges must be exact: N = {count}");
    let scale = f64::from(count);
    let averages: Box<[[f64; 4]]> = (0..count)
        .map(|cell| {
            let part = Part { start: f64::from(cell) / scale, end: f64::from(cell + 1) / scale };
            mean_over(part, |place| {
                let product = place * (1.0 - place);
                steady_flow(16.0 * (product * product))
            })
        })
        .collect();
    for [depth, _, _, bed] in &averages {
        assert!(*depth > 0.0, "the flow has water, not a depth of {depth}");
        assert!(*bed > 0.0, "the bump rises in every cell, not to {bed}");
    }
    averages
}

/// The averages of the wave on a slope on `cells` cells at `time`, which moves the simple wave by
/// a whole number of cells.
pub(super) fn slope_averages(cells: CellCount, time: f64) -> Box<[[f64; 4]]> {
    assert!(time >= 0.0, "the wave is known from t = 0 on, not at {time}");
    let scale = f64::from(cells.value());
    let shift = 0.5 * FALL * (time * time) * scale;
    let whole = (0..cells.value()).find(|moved| f64::from(*moved).to_bits() == shift.to_bits());
    let moved = whole.unwrap_or_else(|| panic!("the slope moves the wave by {shift} cells"));
    let mut averages = flat_averages(SmoothWave::Simple, cells.value(), time);
    assert_eq!(averages.len(), cells.to_usize(), "one average per cell");
    averages.rotate_right(CellCount::new(moved).to_usize());
    let gained = FALL * time;
    // #[gamma::skip(range.exclusive_to_inclusive, reason = "zip stops at the last average")]
    (0..cells.value())
        .zip(&averages)
        .map(|(cell, [depth, along, across, flat])| {
            assert!(*flat == 0.0, "the simple wave's bed is flat, not at {flat}");
            let middle = (f64::from(cell) + 0.5) / scale;
            [*depth, along + gained * depth, *across, slope_bed(middle)]
        })
        .collect()
}

#[cfg(test)]
mod edge_tests;
