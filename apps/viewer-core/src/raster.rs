//! Raster images of a scene: a 2D array of values mapped through a colormap, one pixel per value
//! (ADR-20261217-0004, point 5).
//!
//! A raster has the resolution of its data, never that of the window or the figure: the back end
//! that draws it scales it to its place in the scene ([`crate::scene::Raster`]).

use anyhow::{Context as _, Result, ensure};
use image::{Rgba, RgbaImage};

use crate::axes::Extent;
use crate::colormap::Colormap;

/// A 2D array of values, such as a slice of a field.
#[derive(Clone, Debug)]
pub struct Grid {
    /// The number of values in a row, at least one.
    pub columns: u32,
    /// The number of rows, at least one.
    pub rows: u32,
    /// The values, row by row, each from left to right. The first row is drawn at the top.
    pub values: Box<[f64]>,
}

/// The raster of `grid`, one opaque pixel per value, coloured by `colormap`.
///
/// The colormap's entries divide `range` into equal bins, the lowest value in the first and the
/// highest in the last; a value on the edge of two bins has the colour of the upper one.
///
/// # Errors
///
/// - a value outside `range`, which is never clamped to it;
/// - a range of one value, which has no scale, or one whose width overflows an `f64` or is too
///   small to divide.
///
/// # Panics
///
/// If the grid is empty or does not hold a value for each of its places, or if a value or an end
/// of the range is not finite: NaN is a bug.
pub fn rasterise(grid: &Grid, range: Extent, colormap: Colormap) -> Result<RgbaImage> {
    let Grid { columns, rows, values } = grid;
    assert!(*columns > 0, "a grid has at least one column");
    assert!(*rows > 0, "a grid has at least one row");
    let places = u64::from(*columns) * u64::from(*rows);
    assert_eq!(u64::try_from(values.len()), Ok(places), "a {columns}x{rows} grid's values");
    let offsets = inner_offsets(range)?;
    let mut bytes = Vec::new();
    for (place, value) in (0_u64..).zip(values) {
        assert!(value.is_finite(), "value {place} of a grid must be finite, got {value}");
        ensure!(
            *value >= range.low && *value <= range.high,
            "the value {value} in column {} of row {} lies outside the range from {} to {}",
            place.rem_euclid(u64::from(*columns)),
            place.div_euclid(u64::from(*columns)),
            range.low,
            range.high
        );
        let offset = value - range.low;
        let passed = offsets.partition_point(|edge| *edge <= offset);
        let index = u8::try_from(passed).expect("there are 255 inner edges");
        let colour = colormap.colour(index);
        bytes.extend(Rgba([colour.red, colour.green, colour.blue, u8::MAX]).0);
    }
    // #[gamma::skip(literal, reason = "each value gives four bytes, so nothing reads it")]
    RgbaImage::from_raw(*columns, *rows, bytes).context("four bytes a value fill the raster")
}

/// How far the edges between the bins that a colormap's 256 entries divide `range` into lie above
/// its low end, in order. As values, the edges of a range a few doubles wide would round to its low
/// end, and give the lowest value the colour of a higher bin.
fn inner_offsets(range: Extent) -> Result<Box<[f64]>> {
    let Extent { low, high } = range;
    assert!(low.is_finite(), "a range's low end must be finite, got {low}");
    assert!(high.is_finite(), "a range's high end must be finite, got {high}");
    ensure!(low < high, "the range from {low} to {high} has no scale: give one that has a width");
    let width = high - low;
    ensure!(width.is_finite(), "the range from {low} to {high} is too wide for an f64");
    let bins = f64::from(u8::MAX) + 1.0;
    ensure!(width / bins > 0.0, "the range from {low} to {high} is too narrow to divide");
    let offsets: Box<[f64]> = (1..=u8::MAX).map(|edge| width * (f64::from(edge) / bins)).collect();
    assert!(offsets.is_sorted(), "the bins' edges are in order");
    assert!(offsets.iter().all(|offset| *offset > 0.0), "the low end lies in the first bin");
    Ok(offsets)
}

#[cfg(test)]
mod tests {
    use image::Rgba;

    use super::{Grid, rasterise};
    use crate::axes::Extent;
    use crate::colormap::Colormap;

    /// The range that the tests map: with 256 bins, each is 1 wide.
    const RANGE: Extent = Extent { low: 0.0, high: 256.0 };

    /// The pixel of entry `index` of `colormap`.
    fn pixel(colormap: Colormap, index: u8) -> Rgba<u8> {
        let colour = colormap.colour(index);
        Rgba([colour.red, colour.green, colour.blue, 255])
    }

    // Goal: a raster has the array's size, and each pixel is the colour of the value at its place,
    // so that no row or column is swapped, dropped or repeated. Method: map an array of unequal
    // sides through a range whose bins are 1 wide, with values at both ends of the range, inside
    // bins and on a bin's lower edge, and compare each pixel with the colour of the bin worked
    // out by hand.
    #[test]
    fn a_raster_has_one_pixel_per_value() {
        let values = Box::new([0.0, 0.5, 1.0, 127.999, 128.0, 256.0]);
        let grid = Grid { columns: 3, rows: 2, values };
        for colormap in [Colormap::Sequential, Colormap::Diverging] {
            let raster = rasterise(&grid, RANGE, colormap).expect("all lie in the range");
            assert_eq!(raster.dimensions(), (3, 2), "one pixel per value");
            let expected = [(0, 0, 0), (1, 0, 0), (2, 0, 1), (0, 1, 127), (1, 1, 128), (2, 1, 255)];
            for (column, row, index) in expected {
                let found = *raster.get_pixel(column, row);
                assert_eq!(found, pixel(colormap, index), "column {column} of row {row}");
            }
        }
    }

    // Goal: a value outside the range is an error that names it and its place, not a clamp, on
    // either side and by however little; and so is a range that has no scale. Method: map arrays
    // that hold the next double beyond each end, then ranges of no width, of too much, and of too
    // little to divide.
    #[test]
    fn a_value_outside_the_range_is_refused() {
        for outside in [RANGE.low.next_down(), RANGE.high.next_up()] {
            let values = Box::new([1.0, 2.0, 3.0, 4.0, outside, 6.0]);
            let grid = Grid { columns: 3, rows: 2, values };
            let error = rasterise(&grid, RANGE, Colormap::Sequential).expect_err("it lies outside");
            let place = format!("the value {outside} in column 1 of row 1 lies outside the range");
            assert!(error.to_string().starts_with(&place), "the refusal names it: {error}");
        }
        let grid = Grid { columns: 1, rows: 1, values: Box::new([1.0]) };
        for (low, high, reason) in [
            (1.0, 1.0, "no scale"),
            (f64::MIN, f64::MAX, "too wide"),
            (0.0, f64::from_bits(1), "too narrow"),
        ] {
            let error = rasterise(&grid, Extent { low, high }, Colormap::Diverging)
                .expect_err("the range has no usable width");
            assert!(error.to_string().contains(reason), "the refusal says {reason}: {error}");
        }
    }

    // Goal: the lowest value of a range has the first colour and the highest the last, however few
    // doubles wide the range is, as that of a field that is constant up to rounding is. Method: map
    // both ends of ranges one and 64 doubles wide, whose bins are narrower than the space between
    // doubles.
    #[test]
    fn the_ends_of_a_narrow_range_have_the_end_colours() {
        for high in [1.0_f64.next_up(), 1.0 + 64.0 * f64::EPSILON] {
            let grid = Grid { columns: 2, rows: 1, values: Box::new([1.0, high]) };
            let raster = rasterise(&grid, Extent { low: 1.0, high }, Colormap::Diverging)
                .expect("both lie in the range");
            assert_eq!(*raster.get_pixel(0, 0), pixel(Colormap::Diverging, 0), "the lowest");
            assert_eq!(*raster.get_pixel(1, 0), pixel(Colormap::Diverging, 255), "the highest");
        }
    }

    // Goal: NaN is a bug, not a value outside the range, so it panics.
    #[test]
    #[should_panic(expected = "value 1 of a grid must be finite")]
    fn a_nan_is_a_bug() {
        let grid = Grid { columns: 2, rows: 1, values: Box::new([1.0, f64::NAN]) };
        assert!(rasterise(&grid, RANGE, Colormap::Sequential).is_err(), "it panics before this");
    }
}
