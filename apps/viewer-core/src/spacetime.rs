//! The space-time diagram u(x, t): profiles at each output's time, stacked into a raster
//! (ADR-20261217-0004, point 10).
//!
//! [`space_time`] asks for the run's profile ([`crate::request`]) at every finished time of one
//! output, in the order of their numbers. [`lay_out`] draws them: a raster with a row for each
//! output time, the first at the bottom, and a colourbar beside it.
//!
//! - **Time:** nothing is interpolated in time, so the rows are equally high however far apart
//!   their times lie. The ticks on the left therefore stand at the middle of rows, and give those
//!   rows' own times.
//! - **Space:** the raster spans the run's domain on a linear axis, a column for each sample. Where
//!   the samples do not divide the cells, they differ by a cell in width, and a column lies less
//!   than one cell from its sample's place.
//! - **Colour:** the sequential colormap covers the colourbar's axis, from its first tick to its
//!   last, which holds every value of the diagram.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context as _, Result, ensure};
use image::{Rgba, RgbaImage};
use kernels::math;
use ndf::index;
use ndf::names::DirectoryName;
use ndf::read::Output;
use task_model::json;

use crate::axes::{Axis, Extent, Tick};
use crate::colormap::{self, Colormap};
use crate::raster::{Grid, rasterise};
use crate::request::{self, Profile, ProfileRequest};
use crate::run::Run;
use crate::scene::{
    Anchor, Colour, Font, Item, MeasureText, Point, Polyline, Raster, Rect, Rectangle, Scene, Size,
    Stroke, Text,
};

/// The space between the scene's edges and what it holds, as in [`mod@crate::scene`]'s plots.
const MARGIN: f64 = 8.0;

/// The space between a tick and its label, and between lines of text.
const GAP: f64 = 4.0;

/// The length of a tick, outside the frame.
const TICK_LENGTH: f64 = 5.0;

/// The height of a digit's middle above its baseline, as a fraction of the font's size.
const DIGIT_MIDDLE: f64 = 0.35;

/// The width of the colourbar, and of the space between the frame and it.
const BAR_WIDTH: f64 = 16.0;

/// The outline of the frame and of the colourbar, and the ticks.
const RULE: Stroke = Stroke { colour: INK, width: 1.0 };

/// The colour of the outlines, the ticks and the text.
const INK: Colour = Colour { red: 0, green: 0, blue: 0 };

/// The colormap of the diagram and its colourbar.
const COLORMAP: Colormap = Colormap::Sequential;

/// What the vertical axis says: its rows are the outputs, not equal spans of time.
const TIME_LABEL: &str = "t, a row per output";

/// A request for a space-time diagram: one variable at every finished time of an output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpaceTimeRequest {
    /// The run's directory.
    pub run: PathBuf,
    /// The output's name.
    pub output: Box<str>,
    /// The variable's name.
    pub variable: Box<str>,
    /// The samples of each row, at least 1. A run with fewer cells answers with its cells.
    pub samples: u32,
}

/// The answer to a [`SpaceTimeRequest`].
#[derive(Clone, Debug, PartialEq)]
pub struct SpaceTime {
    /// The request it answers.
    pub request: SpaceTimeRequest,
    /// The profile at each output time, at least one, in the order of their numbers. All have the
    /// same mesh along the same axis, and no time is before the one of the row before it.
    pub rows: Box<[Profile]>,
}

/// How a diagram is drawn.
#[derive(Clone, Debug)]
pub struct Style {
    /// The scene's size.
    pub size: Size,
    /// The font of all its text.
    pub font: Font,
    /// The most intervals that the ticks divide each axis into, from 2 to 100.
    pub intervals: u32,
}

/// A tick of a row, on the left of the diagram: its height in the scene and its label.
#[derive(Clone, Debug)]
struct RowTick {
    /// The distance from the scene's top edge.
    top: f64,
    /// The label.
    label: String,
}

/// Where the diagram's parts lie in the scene.
#[derive(Clone, Copy, Debug)]
struct Places {
    /// The frame around the raster.
    frame: Rect,
    /// The colourbar.
    bar: Rect,
}

/// A mesh along a run's active axis.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Line {
    /// The axis.
    axis: index::Axis,
    /// The cells along it.
    cells: u32,
    /// The domain's lower bound along it.
    lower: f64,
    /// The domain's upper bound along it.
    upper: f64,
}

/// Answers `request`.
///
/// # Errors
///
/// When the run cannot be read or has no finished time of the output; when a time is before that
/// of the output before it; when [`request::profile`] refuses a time, as it does for a run that is
/// not 1D; or when the mesh along the axis, its cells or its bounds, changes from one time to
/// another, whatever the samples.
pub fn space_time(request: &SpaceTimeRequest) -> Result<SpaceTime> {
    let SpaceTimeRequest { run, output, variable, samples } = request;
    let opened = Run::open(run)?;
    let listed = opened.output(output).with_context(|| {
        let names: Vec<&str> = opened.outputs().iter().map(|held| &*held.name).collect();
        format!("{} has no finished output {output:?}, only {names:?}", run.display())
    })?;
    let rows = listed
        .times
        .iter()
        .map(|time| {
            request::profile(&ProfileRequest {
                run: run.clone(),
                output: output.clone(),
                number: time.number,
                variable: variable.clone(),
                samples: *samples,
            })
        })
        .collect::<Result<Box<[Profile]>>>()
        .with_context(|| format!("no space-time diagram of {}", run.display()))?;
    let numbers = rows.iter().map(|row| row.request.number);
    assert!(numbers.eq(listed.times.iter().map(|time| time.number)), "a row for each output time");
    // #[gamma::skip(try.propagate_to_unwrap, reason = "only a change since the profiles fails")]
    let lines = rows.iter().map(line_of).collect::<Result<Box<[Line]>>>()?;
    for ((row, line), next) in rows.iter().zip(&lines).zip(lines.iter().skip(1)) {
        ensure!(
            line == next,
            "the mesh of {output:?} changes from output {} to the one after it: {}, then {}: a \
             diagram needs one mesh",
            row.request.number,
            line.describe(),
            next.describe()
        );
    }
    for (before, after) in rows.iter().zip(rows.iter().skip(1)) {
        let (number, next) = (before.request.number, after.request.number);
        let (time, later) = (before.moment.time, after.moment.time);
        ensure!(
            time <= later,
            "the times of {output:?} are not in order: output {next} at t = {later:?} follows \
             output {number} at t = {time:?}"
        );
    }
    Ok(SpaceTime { request: request.clone(), rows })
}

/// The mesh of the output time of `row` along its axis. The row's own edges do not give the cells
/// when it has fewer samples.
fn line_of(row: &Profile) -> Result<Line> {
    let ProfileRequest { run, output, number, .. } = &row.request;
    let directory = DirectoryName { number: *number, suffix: "" }.to_string();
    let [along_x, along_y, along_z] =
        Output::open(&run.join(&**output).join(directory))?.index.description.mesh.cells;
    let (Some(&lower), Some(&upper)) = (row.edges.first(), row.edges.last()) else {
        unreachable!("a sample has two edges")
    };
    assert!(lower < upper, "a profile's domain has a width, got {lower} to {upper}");
    // The other axes of a run that has a profile have one cell each.
    let cells = along_x.max(along_y).max(along_z);
    assert!(cells > 1, "a profile's axis has more than one cell, got {cells}");
    Ok(Line { axis: row.axis, cells, lower, upper })
}

impl Line {
    /// The line in words.
    fn describe(self) -> String {
        let Self { axis, cells, lower, upper } = self;
        assert!(cells > 1, "an active axis has more than one cell, got {cells}");
        format!("{cells} cells along {} from {lower:?} to {upper:?}", axis.name())
    }
}

impl SpaceTime {
    /// The answer as one JSON object: each row is its profile's ([`Profile::json`]), with the
    /// hash of its data.
    #[must_use]
    pub fn json(&self) -> String {
        assert!(!self.rows.is_empty(), "a diagram has a row");
        let SpaceTimeRequest { run, output, variable, samples } = &self.request;
        let rows: Vec<String> = self.rows.iter().map(Profile::json).collect();
        let text = format!(
            "{{\"run\": {}, \"output\": {}, \"variable\": {}, \"samples\": {samples}, \"rows\": \
             [{}]}}",
            json::quote(&run.to_string_lossy()),
            json::quote(output),
            json::quote(variable),
            rows.join(", ")
        );
        assert!(!text.contains('\n'), "an answer is one line");
        text
    }

    /// The first row.
    fn first(&self) -> &Profile {
        // #[gamma::skip(iter.first_to_last, reason = "the rows have one mesh")]
        let first = self.rows.first().expect("a diagram has a row");
        assert!(!first.values.is_empty(), "a row has a sample");
        first
    }

    /// The extent of every value of the diagram.
    fn extent(&self) -> Extent {
        let values = || self.rows.iter().flat_map(|row| row.values.iter().copied());
        let first = values().next().expect("a row has a sample");
        let extent = values().fold(Extent::single(first), Extent::including);
        // #[gamma::skip(logical, reason = "the extent holds every value")]
        let holds = |value: f64| extent.low <= value && value <= extent.high;
        assert!(values().all(holds), "the extent {extent:?} holds every value");
        extent
    }

    /// The raster of the diagram, its colours over `range`: a column for each sample and a row for
    /// each output time, the first time at the bottom.
    fn raster(&self, range: Extent) -> Result<RgbaImage> {
        // #[gamma::skip(try, literal, reason = "a row has at most u32::MAX samples")]
        let columns = u32::try_from(self.first().values.len()).context("the samples fit in u32")?;
        let values = self.rows.iter().rev().flat_map(|row| row.values.iter().copied()).collect();
        let raster = rasterise(&Grid { columns, rows: self.count(), values }, range, COLORMAP)?;
        assert_eq!(raster.dimensions(), (columns, self.count()), "a pixel for each value");
        Ok(raster)
    }

    /// The number of rows.
    fn count(&self) -> u32 {
        let count = u32::try_from(self.rows.len()).expect("output times are numbered in u32");
        assert!(count > 0, "a diagram has a row");
        count
    }

    /// The ticks of the rows in a frame `area`: at the middle of the first row and of every
    /// `stride`th after it, with the smallest stride that leaves at most `intervals` intervals.
    fn time_ticks(&self, area: Rect, intervals: u32) -> Box<[RowTick]> {
        assert!(intervals > 0, "an axis has an interval");
        let count = self.count();
        // A single row has the stride 0, of which its number, 0, is a multiple.
        let stride = (count - 1).div_ceil(intervals);
        // #[gamma::skip(range, expr.increment, reason = "the rows end the zip")]
        let numbers = 0..count;
        let ticks: Box<[RowTick]> = numbers
            .zip(&self.rows)
            .filter(|(row, _)| row.is_multiple_of(stride))
            .map(|(row, profile)| {
                let below = (f64::from(row) + 0.5) / f64::from(count);
                let top = area.bottom() - below * area.height;
                RowTick { top, label: format!("{:?}", profile.moment.time) }
            })
            .collect();
        assert!(!ticks.is_empty(), "the first row has a tick");
        ticks
    }
}

/// Lays `diagram` out as a scene in `style`, with its text measured by `measure`.
///
/// The raster lies in a frame, with the horizontal axis below it, the rows' times on its left, and
/// on its right the colourbar with its values and, above it, the variable's name.
///
/// # Errors
///
/// - cells too narrow for their edges to differ;
/// - values that no axis covers ([`Axis::linear`]);
/// - a scene too small for the frame beside the labels, or for the labels above it.
///
/// # Panics
///
/// If the scene's or the font's size is not finite and positive, if `style` asks for fewer than 2
/// or more than 100 intervals, or if `measure` gives a width that is negative or not finite.
pub fn lay_out<M: MeasureText>(diagram: &SpaceTime, style: &Style, measure: &M) -> Result<Scene> {
    let first = diagram.first();
    let apart = first.edges.is_sorted_by(|start, end| start < end);
    ensure!(apart, "the cells of {} are too narrow to draw", diagram.request.run.display());
    let (Some(&lower), Some(&upper)) = (first.edges.first(), first.edges.last()) else {
        unreachable!("a sample has two edges")
    };
    let horizontal = Axis::linear(Extent { low: lower, high: upper }, style.intervals)?;
    let colours = Axis::linear(diagram.extent(), style.intervals)?;
    let places = places(diagram, style, [&horizontal, &colours], measure)?;
    let Places { frame, bar } = places;

    let left = frame.left + horizontal.fraction(lower) * frame.width;
    let right = frame.left + horizontal.fraction(upper) * frame.width;
    let area = Rect { left, width: right - left, ..frame };
    // #[gamma::skip(try.propagate_to_unwrap, reason = "the axis covers every value")]
    let pixels = diagram.raster(Extent { low: colours.low, high: colours.high })?;
    let mut items = vec![
        Item::Raster(Raster { area, pixels: Arc::new(pixels) }),
        Item::Rectangle(Rectangle { area: frame, fill: None, stroke: Some(RULE) }),
        Item::Raster(Raster { area: bar, pixels: Arc::new(bar_pixels()) }),
        Item::Rectangle(Rectangle { area: bar, fill: None, stroke: Some(RULE) }),
    ];
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    push_horizontal_ticks(&mut items, frame, &horizontal, &style.font);
    for RowTick { top, label } in diagram.time_ticks(frame, style.intervals) {
        items.push(rule([
            Point { left: frame.left - TICK_LENGTH, top },
            Point { left: frame.left, top },
        ]));
        let baseline = top + DIGIT_MIDDLE * style.font.size;
        let end = Point { left: frame.left - TICK_LENGTH - GAP, top: baseline };
        items.push(text(end, Anchor::End, &label, &style.font));
    }
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    push_bar_ticks(&mut items, bar, &colours, &style.font);
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    push_names(&mut items, diagram, style, frame);
    assert!(items.len() > 4, "a diagram has ticks and names");
    Ok(Scene { size: style.size, items: items.into() })
}

/// Where the parts of `diagram` lie, with the axes `horizontal` below it and `colours` at the bar.
///
/// The frame and the bar are as high as the text above and below them leaves, and the frame is as
/// wide as the labels and the bar beside it leave.
fn places<M: MeasureText>(
    diagram: &SpaceTime,
    style: &Style,
    [horizontal, colours]: [&Axis; 2],
    measure: &M,
) -> Result<Places> {
    let Style { size, font, intervals } = style;
    for side in [size.width, size.height, font.size] {
        assert!(side.is_finite(), "a scene and its font have finite sizes, got {style:?}");
        assert!(side > 0.0, "a scene and its font have positive sizes, got {style:?}");
    }
    let width_of = |content: &str| {
        let width = measure.width(content, font);
        assert!(width.is_finite(), "the width of {content:?} must be finite, got {width}");
        assert!(width >= 0.0, "the width of {content:?} must not be negative, got {width}");
        width
    };
    let widest = |labels: Vec<&str>| {
        labels.into_iter().fold(0.0, |widest, label| math::max(widest, width_of(label)))
    };
    let half =
        |tick: Option<&Tick>| width_of(&tick.expect("an axis has two ticks at least").label) / 2.0;
    // The names above the frame, a gap, and half the label of a tick at its top.
    let top = MARGIN + font.size + GAP + font.size / 2.0;
    let bottom = TICK_LENGTH + GAP + font.size + GAP + font.size + MARGIN;
    let height = size.height - top - bottom;
    ensure!(height > 0.0, "a scene {} pixels high has no room for its frame", size.height);

    // The times' labels do not depend on where the frame lies.
    // #[gamma::skip(literal.float_to_one, reason = "only the labels are read")]
    let whole = Rect { left: 0.0, top, width: size.width, height };
    let times = diagram.time_ticks(whole, *intervals);
    let widest_time = widest(times.iter().map(|tick| &*tick.label).collect());
    let left = math::max(
        MARGIN + widest_time + GAP + TICK_LENGTH,
        MARGIN + half(horizontal.ticks.first()),
    );
    let widest_value = widest(colours.ticks.iter().map(|tick| &*tick.label).collect());
    let beside = 2.0 * BAR_WIDTH + TICK_LENGTH + GAP + widest_value + MARGIN;
    let right = math::max(beside, MARGIN + half(horizontal.ticks.last()));
    let width = size.width - left - right;
    ensure!(width > 0.0, "a scene {} pixels wide has no room for its frame", size.width);
    let names = width_of(TIME_LABEL) + GAP + width_of(&diagram.request.variable);
    ensure!(
        names + 2.0 * MARGIN <= size.width,
        "the name of the variable {:?} does not fit in a scene {} pixels wide",
        diagram.request.variable,
        size.width
    );
    let frame = Rect { left, top, width, height };
    let bar = Rect { left: frame.right() + BAR_WIDTH, width: BAR_WIDTH, ..frame };
    Ok(Places { frame, bar })
}

/// The colourbar's pixels: one column with a row for each entry of the colormap, the highest at
/// the top.
fn bar_pixels() -> RgbaImage {
    let pixels = RgbaImage::from_fn(1, colormap::ENTRIES, |_, row| {
        let index = u8::try_from(u32::from(u8::MAX) - row).expect("a row for each entry");
        let Colour { red, green, blue } = COLORMAP.colour(index);
        Rgba([red, green, blue, u8::MAX])
    });
    let entries = COLORMAP.entries().len();
    assert_eq!(usize::try_from(pixels.height()), Ok(entries), "a row for each entry");
    pixels
}

/// Pushes the ticks of `axis` below `frame`, each with its label centred beneath.
fn push_horizontal_ticks(items: &mut Vec<Item>, frame: Rect, axis: &Axis, font: &Font) {
    let bottom = frame.bottom();
    let baseline = bottom + TICK_LENGTH + GAP + font.size;
    assert!(axis.ticks.len() >= 2, "an axis has two ticks at least");
    for tick in &axis.ticks {
        let left = frame.left + axis.fraction(tick.value) * frame.width;
        items.push(rule([Point { left, top: bottom }, Point { left, top: bottom + TICK_LENGTH }]));
        items.push(text(Point { left, top: baseline }, Anchor::Middle, &tick.label, font));
    }
    assert!(baseline > bottom, "the labels lie below the frame");
}

/// Pushes the ticks of `axis`, the colourbar's, right of `bar`, each with its label after it.
fn push_bar_ticks(items: &mut Vec<Item>, bar: Rect, axis: &Axis, font: &Font) {
    let left = bar.right();
    assert!(axis.ticks.len() >= 2, "an axis has two ticks at least");
    for tick in &axis.ticks {
        let top = bar.top + axis.fraction_from_high(tick.value) * bar.height;
        assert!(top <= bar.bottom(), "{tick:?} stands beside the bar");
        items.push(rule([Point { left, top }, Point { left: left + TICK_LENGTH, top }]));
        let baseline = top + DIGIT_MIDDLE * font.size;
        let start = Point { left: left + TICK_LENGTH + GAP, top: baseline };
        items.push(text(start, Anchor::Start, &tick.label, font));
    }
}

/// Pushes the names of the horizontal axis, below `frame`, of the rows, at the top left, and of the
/// variable, at the top right, above the colourbar.
fn push_names(items: &mut Vec<Item>, diagram: &SpaceTime, style: &Style, frame: Rect) {
    let Style { size, font, intervals: _ } = style;
    let baseline = frame.bottom() + TICK_LENGTH + GAP + font.size + GAP + font.size;
    assert!(baseline <= size.height, "the axis's name lies inside the scene");
    let centre = Point { left: frame.left + frame.width / 2.0, top: baseline };
    items.push(text(centre, Anchor::Middle, diagram.first().axis.name(), font));
    let above = MARGIN + font.size;
    assert!(above < frame.top, "the names lie above the frame");
    items.push(text(Point { left: MARGIN, top: above }, Anchor::Start, TIME_LABEL, font));
    let corner = Point { left: size.width - MARGIN, top: above };
    items.push(text(corner, Anchor::End, &diagram.request.variable, font));
}

/// A tick's line between its two `ends`.
fn rule(ends: [Point; 2]) -> Item {
    for end in ends {
        assert!(end.left.is_finite(), "a rule's ends are finite points, got {ends:?}");
        assert!(end.top.is_finite(), "a rule's ends are finite points, got {ends:?}");
    }
    Item::Polyline(Polyline { points: Box::new(ends), stroke: RULE })
}

/// A line of text in ink, `content` in `font`, anchored at `position` by `anchor`.
fn text(position: Point, anchor: Anchor, content: &str, font: &Font) -> Item {
    assert!(position.left.is_finite(), "a text lies at a finite point, got {position:?}");
    assert!(position.top.is_finite(), "a text lies at a finite point, got {position:?}");
    let owned = content.to_owned();
    Item::Text(Text { position, anchor, content: owned, font: font.clone(), colour: INK })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use ndf::names::INDEX_FILE;
    use ndf::write::Values;

    use super::*;
    use crate::run::support::{Scratch, Written, scratch, write};

    /// A measurer that gives every character the same advance, 0.6 of the font's size.
    #[derive(Debug)]
    struct Monospace;

    impl MeasureText for Monospace {
        fn width(&self, text: &str, font: &Font) -> f64 {
            let count = u32::try_from(text.chars().count()).expect("a short text");
            f64::from(count) * 0.6 * font.size
        }
    }

    /// A measurer that gives the texts of its table their widths, and every other text none.
    #[derive(Debug)]
    struct Table(&'static [(&'static str, f64)]);

    impl MeasureText for Table {
        fn width(&self, text: &str, _: &Font) -> f64 {
            self.0.iter().find(|(known, _)| *known == text).map_or(0.0, |&(_, width)| width)
        }
    }

    /// The request for every cell of `density` in the output `field` of `run`.
    fn asked(run: &Scratch) -> SpaceTimeRequest {
        SpaceTimeRequest {
            run: run.0.clone(),
            output: "field".into(),
            variable: "density".into(),
            samples: u32::MAX,
        }
    }

    /// Writes the output time `number` of `run`, at `time`, with the cells' `values`.
    fn write_time(run: &Scratch, (number, time): (u32, f64), values: &[f64]) {
        write(&run.0, &Written { number, time, ..Written::new(Values::F64(values)) });
    }

    /// The whole chain of the error that refuses `request`.
    fn refusal(request: &SpaceTimeRequest) -> String {
        format!("{:#}", space_time(request).expect_err("the request is refused"))
    }

    /// The style of the tests: a scene of `width` by 300 pixels.
    fn style(width: f64) -> Style {
        let font = Font { family: "DejaVu Sans".to_owned(), size: 12.0 };
        Style { size: Size { width, height: 300.0 }, font, intervals: 4 }
    }

    /// A style with text of size 10 and at most five intervals: a scene of `width` by 308 pixels.
    fn style_of_ten(width: f64) -> Style {
        let font = Font { family: "DejaVu Sans".to_owned(), size: 10.0 };
        Style { size: Size { width, height: 308.0 }, font, intervals: 5 }
    }

    /// Each item of `scene` in words, with its places to a thousandth of a pixel.
    fn drawn(scene: &Scene) -> Vec<String> {
        let spot = |point: Point| format!("{:.3} {:.3}", point.left, point.top);
        let around = |area: Rect| {
            let Rect { left, top, width, height } = area;
            format!("{left:.3} {top:.3} {width:.3} {height:.3}")
        };
        let words = scene.items.iter().map(|item| match item {
            Item::Raster(raster) => format!("raster {}", around(raster.area)),
            Item::Rectangle(rectangle) => format!("outline {}", around(rectangle.area)),
            Item::Polyline(line) => {
                let ends: Vec<String> = line.points.iter().copied().map(spot).collect();
                format!("line {}", ends.join(" to "))
            }
            Item::Text(text) => {
                format!("{:?} {:?} {}", text.anchor, text.content, spot(text.position))
            }
            Item::Markers(_) => panic!("a diagram has no markers"),
        });
        words.collect()
    }

    /// The rasters of `scene`, in the order they are drawn.
    fn rasters(scene: &Scene) -> Vec<&Raster> {
        let found = scene.items.iter().filter_map(|item| match item {
            Item::Raster(raster) => Some(raster),
            Item::Polyline(_) | Item::Markers(_) | Item::Rectangle(_) | Item::Text(_) => None,
        });
        found.collect()
    }

    /// The texts of `scene` that `anchor` anchors.
    fn texts(scene: &Scene, anchor: Anchor) -> Vec<&Text> {
        let found = scene.items.iter().filter_map(|item| match item {
            Item::Text(text) if text.anchor == anchor => Some(text),
            Item::Polyline(_)
            | Item::Markers(_)
            | Item::Rectangle(_)
            | Item::Raster(_)
            | Item::Text(_) => None,
        });
        found.collect()
    }

    // Goal: a diagram has one row for each output time, in the order of their numbers and times,
    // each the run's own profile at the samples asked for; in the raster the first is at the
    // bottom. Method: three times unevenly apart, written out of order, with values from 0 to 4,
    // whose colours by hand are the entries 0, 64, 128, 192 and 255 of the map; then two samples.
    #[test]
    fn one_row_per_output_time_in_order() {
        let run = scratch("one_row_per");
        for (time, values) in
            [((2, 1.0), [4.0, 0.0]), ((0, 0.0), [0.0, 1.0]), ((1, 0.125), [2.0, 3.0])]
        {
            write_time(&run, time, &values);
        }
        let diagram = space_time(&asked(&run)).expect("a 1D run");
        let rows: Vec<(u32, f64, &[f64])> = diagram
            .rows
            .iter()
            .map(|row| (row.request.number, row.moment.time, &*row.values))
            .collect();
        let expected: [(u32, f64, &[f64]); 3] =
            [(0, 0.0, &[0.0, 1.0]), (1, 0.125, &[2.0, 3.0]), (2, 1.0, &[4.0, 0.0])];
        assert_eq!(rows, expected, "each time's own values");

        let raster = diagram.raster(Extent { low: 0.0, high: 4.0 }).expect("they lie in it");
        assert_eq!(raster.dimensions(), (2, 3), "two cells at three times");
        let places = [(0, 2, 0), (1, 2, 64), (0, 1, 128), (1, 1, 192), (0, 0, 255), (1, 0, 0)];
        for (column, row, index) in places {
            let Colour { red, green, blue } = COLORMAP.colour(index);
            let expected_pixel = Rgba([red, green, blue, u8::MAX]);
            assert_eq!(*raster.get_pixel(column, row), expected_pixel, "{column}, {row}");
        }
        let coarse = space_time(&SpaceTimeRequest { samples: 1, ..asked(&run) }).expect("1D");
        let averages: Vec<f64> = coarse.rows.iter().map(|row| row.values[0]).collect();
        assert_eq!(averages, [0.5, 2.5, 2.0], "one sample of both cells a row");
    }

    // Goal: a value outside the range of the colours is an error, not clamped and not a panic.
    #[test]
    fn a_value_outside_the_colours_is_refused() {
        let run = scratch("a_value_outside");
        write_time(&run, (0, 0.0), &[1.0, 2.0]);
        let diagram = space_time(&asked(&run)).expect("a 1D run");
        let refused = diagram.raster(Extent { low: 0.0, high: 1.5 }).expect_err("2 is above 1.5");
        assert!(refused.to_string().contains("the value 2 in column 1 of row 0"), "{refused}");
    }

    // Goal: a run that is not there is an error, not a panic, and so is the mesh of a profile whose
    // run has gone since it was read.
    #[test]
    fn a_run_that_is_gone_is_an_error() {
        let run = scratch("a_run_that_is_gone");
        write_time(&run, (0, 0.0), &[1.0, 2.0]);
        let diagram = space_time(&asked(&run)).expect("a 1D run");
        let line = line_of(&diagram.rows[0]).expect("the run is there");
        assert_eq!(line, Line { axis: index::Axis::AlongX, cells: 2, lower: 0.0, upper: 1.0 });
        fs::remove_dir_all(&run.0).expect("the run can be removed");
        assert!(line_of(&diagram.rows[0]).is_err(), "the mesh cannot be read");
        assert!(space_time(&asked(&run)).is_err(), "the run cannot be listed");
    }

    // Goal: a run with two or three active axes, or none, is refused, and the message names the
    // run and the axes.
    #[test]
    fn a_run_that_is_not_1d_is_refused() {
        let run = scratch("a_run_that_is_not");
        for (cells, named) in
            [([4, 2, 1], "2: [x, y]"), ([2, 2, 2], "3: [x, y, z]"), ([1, 1, 1], "0: []")]
        {
            let count = usize::try_from(cells.iter().product::<u32>()).expect("a few cells");
            let values = vec![1.0; count];
            let whole = Written::new(Values::F64(&values));
            write(&run.0, &Written { cells, block_cells: cells, ..whole });
            let message = refusal(&asked(&run));
            assert!(message.contains("one active axis"), "it says why: {message}");
            assert!(message.contains(named), "{named} are named: {message}");
            let start = format!("no space-time diagram of {}", run.0.display());
            assert!(message.starts_with(&start), "the run is named: {message}");
        }
    }

    // Goal: outputs that make no one diagram are refused with the reason: an output that the run
    // does not have, times that go back, and a mesh that changes, in its cells or its bounds, also
    // where one sample a row hides it.
    #[test]
    fn outputs_that_make_no_diagram_are_refused() {
        let run = scratch("outputs_that_make");
        write_time(&run, (0, 0.5), &[1.0, 2.0]);
        let missing = refusal(&SpaceTimeRequest { output: "cast".into(), ..asked(&run) });
        assert!(missing.contains("no finished output \"cast\", only [\"field\"]"), "{missing}");
        write_time(&run, (1, 0.25), &[1.0, 2.0]);
        let back = refusal(&asked(&run));
        assert!(back.contains("output 1 at t = 0.25 follows output 0 at t = 0.5"), "{back}");
        write_time(&run, (1, 0.75), &[1.0, 2.0, 3.0, 4.0]);
        for samples in [1, u32::MAX] {
            let mesh = refusal(&SpaceTimeRequest { samples, ..asked(&run) });
            let cells = "2 cells along x from 0.0 to 1.0, then 4 cells along x from 0.0 to 1.0";
            assert!(mesh.contains(cells), "{samples} samples: {mesh}");
        }
        write_time(&run, (1, 0.75), &[1.0, 2.0]);
        assert!(space_time(&asked(&run)).is_ok(), "one mesh");
        let index = run.0.join("field").join("000001.ndf").join(INDEX_FILE);
        let text = fs::read_to_string(&index).expect("the index can be read");
        assert_eq!(text.matches("\nupper.x = 1e0\n").count(), 1, "the bound is there once");
        fs::write(&index, text.replace("\nupper.x = 1e0\n", "\nupper.x = 2e0\n"))
            .expect("the index can be written");
        let bounds = refusal(&SpaceTimeRequest { samples: 1, ..asked(&run) });
        assert!(bounds.contains("then 2 cells along x from 0.0 to 2.0"), "{bounds}");
    }

    // Goal: the raster fills the frame over the domain, the ticks on the left stand at the middle
    // of their rows with the rows' own times, and the colourbar runs from its lowest tick at the
    // bottom to its highest at the top, over the colours of the raster. Method: ten rows, of which
    // at most five have a tick, so every third; the domain, 0 to 1, is the whole horizontal axis.
    #[test]
    fn the_ticks_name_the_rows_and_the_colours() {
        let run = scratch("the_ticks_name");
        for number in 0..10_u32 {
            let time = f64::from(number * number);
            write_time(&run, (number, time), &[f64::from(number), 0.0]);
        }
        let diagram = space_time(&asked(&run)).expect("a 1D run");
        let scene = lay_out(&diagram, &style(400.0), &Monospace).expect("it fits");
        let [raster, bar] = rasters(&scene)[..] else { panic!("a raster and a colourbar") };
        assert_eq!(raster.pixels.dimensions(), (2, 10), "a pixel for each value");
        assert_eq!(bar.pixels.dimensions(), (1, 256), "a pixel for each colour");
        assert!(raster.area.right() < bar.area.left, "the bar lies right of the raster");
        let frame = scene.items.iter().find_map(|item| match item {
            Item::Rectangle(rectangle) => Some(rectangle.area),
            Item::Polyline(_) | Item::Markers(_) | Item::Raster(_) | Item::Text(_) => None,
        });
        let outline = frame.expect("the frame is the first rectangle");
        for (edge, expected) in [
            (raster.area.left, outline.left),
            (raster.area.right(), outline.right()),
            (raster.area.top, outline.top),
            (raster.area.bottom(), outline.bottom()),
        ] {
            assert!((edge - expected).abs() <= 1.0e-9, "{:?} fills {outline:?}", raster.area);
        }
        let pixel = |index: u8| {
            let Colour { red, green, blue } = COLORMAP.colour(index);
            Rgba([red, green, blue, u8::MAX])
        };
        assert_eq!(*bar.pixels.get_pixel(0, 0), pixel(255), "the highest colour is at the top");
        assert_eq!(*bar.pixels.get_pixel(0, 255), pixel(0), "the lowest is at the bottom");
        // The bar runs from 0 to 10, so the value 9 has the entry 230, 9/10 of 256 rounded down.
        assert_eq!(*raster.pixels.get_pixel(0, 0), pixel(230), "9 has the bar's colour for 9");

        let ends = texts(&scene, Anchor::End);
        let labels: Vec<&str> = ends.iter().map(|text| &*text.content).collect();
        assert_eq!(labels, ["0.0", "9.0", "36.0", "81.0", "density"], "every third row's time");
        for (text, row) in ends.iter().zip([0.5, 3.5, 6.5, 9.5]) {
            let middle = raster.area.bottom() - row / 10.0 * raster.area.height;
            let offset = text.position.top - DIGIT_MIDDLE * 12.0 - middle;
            assert!(offset.abs() <= 1.0e-9, "{text:?} stands at the middle of its row");
        }
        let starts = texts(&scene, Anchor::Start);
        let values: Vec<&str> = starts.iter().map(|text| &*text.content).collect();
        assert_eq!(values, ["0", "5", "10", TIME_LABEL], "the colourbar's values");
        for (text, height) in starts.iter().zip([1.0, 0.5, 0.0]) {
            let place = bar.area.top + height * bar.area.height;
            let offset = text.position.top - DIGIT_MIDDLE * 12.0 - place;
            assert!(offset.abs() <= 1.0e-9, "{text:?} stands at its colour");
        }
    }

    // Goal: the raster covers the domain's place on the horizontal axis, not the whole frame, where
    // the axis's ticks reach past the domain. Method: a domain from 0.1 to 0.9, whose ticks are 0,
    // 0.5 and 1, so that its ends lie a tenth of the way in from the first and the last tick.
    #[test]
    fn a_domain_between_ticks_leaves_room_beside_the_raster() {
        let run = scratch("a_domain_between");
        write_time(&run, (0, 0.0), &[1.0, 2.0]);
        let mut diagram = space_time(&asked(&run)).expect("a 1D run");
        diagram.rows[0].edges = Box::new([0.1, 0.5, 0.9]);
        let scene = lay_out(&diagram, &style(400.0), &Monospace).expect("it fits");
        let labels = texts(&scene, Anchor::Middle);
        let [first, middle, last, name] = labels[..] else { panic!("three ticks and a name") };
        let contents = [first, middle, last, name].map(|text| &*text.content);
        assert_eq!(contents, ["0.0", "0.5", "1.0", "x"], "the axis reaches past the domain");
        let (from, until) = (first.position.left, last.position.left);
        let area = rasters(&scene)[0].area;
        for (edge, along) in [(area.left, 0.1), (area.right(), 0.9)] {
            let expected = from + along * (until - from);
            assert!((edge - expected).abs() <= 1.0e-9, "{area:?} has an edge at {along}");
        }
    }

    // Goal: a field of one value is drawn, on a colourbar around it, and so is a single output
    // time; a scene with no room for the frame, or for the variable's name, is an error.
    #[test]
    fn a_constant_field_is_drawn_and_a_small_scene_refused() {
        let run = scratch("a_constant_field");
        write_time(&run, (0, 0.0), &[3.0, 3.0]);
        let mut diagram = space_time(&asked(&run)).expect("a 1D run");
        let scene = lay_out(&diagram, &style(400.0), &Monospace).expect("it fits");
        assert_eq!(rasters(&scene).len(), 2, "a raster and a colourbar");
        let small = lay_out(&diagram, &style(60.0), &Monospace).expect_err("no room");
        assert!(small.to_string().contains("no room for its frame"), "{small}");
        diagram.request.variable = "x".repeat(60).into();
        let long = lay_out(&diagram, &style(400.0), &Monospace).expect_err("a long name");
        assert!(long.to_string().contains("does not fit"), "{long}");
    }

    // Goal: every item of a scene lies where the layout says. Method: text of size 10, whose
    // characters are 6 wide, and at most five intervals on each axis. By hand, from the margin 8,
    // the gap 4, the tick 5 and the bar's width 16:
    // - the frame's left is 8 + 18 + 4 + 5 = 35, beside the times' three characters, and its right
    //   396 - (2 * 16 + 5 + 4 + 12 + 8) = 335, beside the two characters of the value 10;
    // - its top is 8 + 10 + 4 + 5 = 27, and its bottom 308 - (5 + 4 + 10 + 4 + 10 + 8) = 267;
    // - so the six ticks of the domain, 0 to 1, lie 300 / 5 = 60 apart, those of the values, 0 to
    //   10, 240 / 5 = 48, and the middles of the six rows 240 / 6 = 40, the first 20 above the
    //   bottom;
    // - a label beside a tick has its baseline 0.35 * 10 = 3.5 below it.
    #[test]
    fn every_item_lies_at_its_place() {
        let run = scratch("every_item_lies");
        for number in 0..6_u32 {
            write_time(&run, (number, f64::from(number)), &[2.0 * f64::from(number), 0.0]);
        }
        let diagram = space_time(&asked(&run)).expect("a 1D run");
        let scene = lay_out(&diagram, &style_of_ten(396.0), &Monospace).expect("it fits");

        let mut expected: Vec<String> = [
            "raster 35.000 27.000 300.000 240.000",
            "outline 35.000 27.000 300.000 240.000",
            "raster 351.000 27.000 16.000 240.000",
            "outline 351.000 27.000 16.000 240.000",
        ]
        .map(str::to_owned)
        .into();
        for (index, label) in (0..6_u32).zip(["0.0", "0.2", "0.4", "0.6", "0.8", "1.0"]) {
            let left = 35 + 60 * index;
            expected.push(format!("line {left}.000 267.000 to {left}.000 272.000"));
            expected.push(format!("Middle {label:?} {left}.000 286.000"));
        }
        for (index, label) in (0..6_u32).zip(["0.0", "1.0", "2.0", "3.0", "4.0", "5.0"]) {
            let top = 247 - 40 * index;
            expected.push(format!("line 30.000 {top}.000 to 35.000 {top}.000"));
            expected.push(format!("End {label:?} 26.000 {}.500", top + 3));
        }
        for (index, label) in (0..6_u32).zip(["0", "2", "4", "6", "8", "10"]) {
            let top = 267 - 48 * index;
            expected.push(format!("line 367.000 {top}.000 to 372.000 {top}.000"));
            expected.push(format!("Start {label:?} 376.000 {}.500", top + 3));
        }
        expected.push("Middle \"x\" 185.000 300.000".to_owned());
        expected.push(format!("Start {TIME_LABEL:?} 8.000 18.000"));
        expected.push("End \"density\" 388.000 18.000".to_owned());
        assert_eq!(drawn(&scene), expected, "each item at its place, in the order it is drawn");
    }

    // Goal: the frame leaves room for the wider of what lies on each side of it: on the left the
    // times or half the axis's first label, and on the right the colourbar with its values or half
    // the axis's last label. Method: widths from a table. By hand, with no width at all the left
    // takes 8 + 4 + 5 = 17 and the right 2 * 16 + 5 + 4 + 8 = 49. A first label 40 wide takes
    // 8 + 20 = 28, and a last one 100 wide 8 + 50 = 58.
    #[test]
    fn the_frame_leaves_room_for_the_wider_label() {
        let run = scratch("the_frame_leaves_room");
        write_time(&run, (0, 7.0), &[0.0, 10.0]);
        let diagram = space_time(&asked(&run)).expect("a 1D run");
        let wide = Table(&[("0.0", 40.0), ("1.0", 100.0)]);
        for (table, left, right) in [(Table(&[]), 17.0, 49.0), (wide, 28.0, 58.0)] {
            let scene = lay_out(&diagram, &style_of_ten(400.0), &table).expect("it fits");
            let area = rasters(&scene)[0].area;
            assert!((area.left - left).abs() <= 1.0e-9, "{area:?} starts at {left}");
            let beside = 400.0 - area.right();
            assert!((beside - right).abs() <= 1.0e-9, "{area:?} leaves {right} on its right");
        }
    }

    // Goal: the names above the frame need their widths, the gap between them and the two margins,
    // and no more. Method: widths of 100 and 80 from a table, so 100 + 4 + 80 + 2 * 8 = 200.
    #[test]
    fn the_names_need_a_gap_and_the_margins() {
        let run = scratch("the_names_need");
        write_time(&run, (0, 0.0), &[1.0, 2.0]);
        let diagram = space_time(&asked(&run)).expect("a 1D run");
        let table = Table(&[(TIME_LABEL, 100.0), ("density", 80.0)]);
        assert!(lay_out(&diagram, &style_of_ten(200.0), &table).is_ok(), "the names just fit");
        let tight = lay_out(&diagram, &style_of_ten(199.0), &table).expect_err("a pixel short");
        assert!(tight.to_string().contains("\"density\" does not fit"), "{tight}");
    }

    // Goal: cells without a width, and a domain or values beyond what an axis covers, are errors
    // and not panics.
    #[test]
    fn a_diagram_that_no_axis_covers_is_refused() {
        let run = scratch("a_diagram_that_no_axis");
        write_time(&run, (0, 0.0), &[1.0, 2.0]);
        let diagram = space_time(&asked(&run)).expect("a 1D run");
        let refused = |edges: [f64; 3], values: [f64; 2]| {
            let mut changed = diagram.clone();
            changed.rows[0].edges = Box::new(edges);
            changed.rows[0].values = Box::new(values);
            let error = lay_out(&changed, &style(400.0), &Monospace).expect_err("it is refused");
            error.to_string()
        };
        let narrow = refused([0.0, 1.0, 1.0], [1.0, 2.0]);
        assert!(narrow.contains("too narrow to draw"), "{narrow}");
        let domain = refused([0.0, 1.0, 1.0e301], [1.0, 2.0]);
        assert!(domain.contains("got 1e301"), "{domain}");
        let values = refused([0.0, 0.5, 1.0], [1.0, 2.0e301]);
        assert!(values.contains("got 2e301"), "{values}");
    }

    // Goal: a scene's sizes are checked from its width on, so of two wrong ones the first is named.
    // Method: a width that is finite but negative, and a height that is not finite.
    #[test]
    #[should_panic(expected = "positive sizes")]
    fn the_first_wrong_size_is_named() {
        let run = scratch("the_first_wrong_size");
        write_time(&run, (0, 0.0), &[1.0, 2.0]);
        let diagram = space_time(&asked(&run)).expect("a 1D run");
        let size = Size { width: -1.0, height: f64::NAN };
        let laid_out = lay_out(&diagram, &Style { size, ..style(400.0) }, &Monospace);
        assert!(laid_out.is_err(), "it panics before this");
    }

    // Goal: the JSON holds each row's profile, in order, with its time and the hash of its data.
    #[test]
    fn the_json_holds_every_row() {
        let run = scratch("the_json_holds_every");
        write_time(&run, (0, 0.0), &[1.0, 2.0]);
        write_time(&run, (1, 0.5), &[2.0, 1.0]);
        let diagram = space_time(&asked(&run)).expect("a 1D run");
        let written = json::parse(&diagram.json()).expect("the answer is JSON");
        assert_eq!(written.get("variable").and_then(json::Value::as_str), Some("density"));
        let rows = written.get("rows").and_then(json::Value::as_array).expect("the rows");
        assert_eq!(rows.len(), 2, "a row for each output time");
        for ((row, profile), time) in rows.iter().zip(&diagram.rows).zip(["0e0", "5e-1"]) {
            assert_eq!(row.get("time"), Some(&json::Value::Number(time.to_owned())), "its time");
            let hash = row.get("hash").and_then(json::Value::as_str);
            assert_eq!(hash, Some(&*profile.hash()), "its hash");
        }
    }
}
