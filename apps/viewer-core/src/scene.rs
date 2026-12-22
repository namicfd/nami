//! Plot scenes: polylines, markers, rectangles, and text with an anchor and a font, the one
//! description that both back ends draw (ADR-20261217-0004, point 5).
//!
//! A scene is in pixels, measured from its top-left corner. [`lay_out`] builds the scene of a
//! [`Plot`]: its series inside a frame, the frame's axes with their ticks and labels
//! ([`crate::axes`]), and a legend. A line series is a polyline through its samples. A step
//! series draws each cell as a flat segment over the cell's extent, at the cell's value, since
//! the values are cell averages; the segments are joined at the cells' shared edges. Text widths
//! come from a [`MeasureText`] that the back end supplies, so that the window and the SVG lay
//! out alike.

use anyhow::{Result, ensure};
use kernels::math;

use crate::axes::{Axis, Extent};

/// The space between the scene's edges and what it holds, and between the frame and the legend.
const MARGIN: f64 = 8.0;

/// The space between a tick and its label, between lines of text, and inside the legend.
const GAP: f64 = 4.0;

/// The length of a tick, outside the frame.
const TICK_LENGTH: f64 = 5.0;

/// The height of a digit's middle above its baseline, as a fraction of the font's size: it
/// centres the vertical axis's labels on their ticks, and the legend's samples on their names.
const DIGIT_MIDDLE: f64 = 0.35;

/// The width of a series' line.
const SERIES_WIDTH: f64 = 1.5;

/// The width of the frame's lines, the ticks and the legend's border.
const RULE_WIDTH: f64 = 1.0;

/// The length of the legend's sample of a series' line.
const LEGEND_SAMPLE: f64 = 20.0;

/// The colour of the frame, the ticks and the text.
const INK: Colour = Colour { red: 0, green: 0, blue: 0 };

/// The colour of the legend's background.
const PAPER: Colour = Colour { red: 255, green: 255, blue: 255 };

/// The colour of the legend's border.
const LEGEND_BORDER: Colour = Colour { red: 160, green: 160, blue: 160 };

/// A point of a scene, in pixels from its top-left corner.
#[derive(Clone, Copy, Debug)]
pub struct Point {
    /// The distance from the scene's left edge.
    pub left: f64,
    /// The distance from the scene's top edge.
    pub top: f64,
}

/// A size, in pixels.
#[derive(Clone, Copy, Debug)]
pub struct Size {
    /// The width.
    pub width: f64,
    /// The height.
    pub height: f64,
}

/// A rectangle of a scene, in pixels: its top-left corner and its size.
#[derive(Clone, Copy, Debug)]
pub struct Rect {
    /// The distance of its left edge from the scene's left edge.
    pub left: f64,
    /// The distance of its top edge from the scene's top edge.
    pub top: f64,
    /// The width.
    pub width: f64,
    /// The height.
    pub height: f64,
}

impl Rect {
    /// The distance of the right edge from the scene's left edge.
    #[must_use]
    pub fn right(self) -> f64 {
        assert!(self.width >= 0.0, "a rectangle's width must not be negative, got {self:?}");
        let right = self.left + self.width;
        assert!(right.is_finite(), "a rectangle's right edge must be finite, got {self:?}");
        right
    }

    /// The distance of the bottom edge from the scene's top edge.
    #[must_use]
    pub fn bottom(self) -> f64 {
        assert!(self.height >= 0.0, "a rectangle's height must not be negative, got {self:?}");
        let bottom = self.top + self.height;
        assert!(bottom.is_finite(), "a rectangle's bottom edge must be finite, got {self:?}");
        bottom
    }
}

/// A colour in sRGB, eight bits a channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colour {
    /// The red channel.
    pub red: u8,
    /// The green channel.
    pub green: u8,
    /// The blue channel.
    pub blue: u8,
}

/// A line's colour and width.
#[derive(Clone, Copy, Debug)]
pub struct Stroke {
    /// The colour.
    pub colour: Colour,
    /// The width, in pixels.
    pub width: f64,
}

/// A font: its family's name and its size.
#[derive(Clone, Debug)]
pub struct Font {
    /// The family's name, such as `DejaVu Sans`.
    pub family: String,
    /// The size, in pixels.
    pub size: f64,
}

/// Where a text's position lies along its baseline: at its start, its middle or its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    /// The text starts at its position.
    Start,
    /// The text is centred on its position.
    Middle,
    /// The text ends at its position.
    End,
}

/// A line through points, in their order.
#[derive(Clone, Debug)]
pub struct Polyline {
    /// The points, at least one.
    pub points: Box<[Point]>,
    /// The line's colour and width.
    pub stroke: Stroke,
}

/// Filled circles of one radius, one at each centre.
#[derive(Clone, Debug)]
pub struct Markers {
    /// The centres.
    pub centres: Box<[Point]>,
    /// The radius, in pixels.
    pub radius: f64,
    /// The circles' colour.
    pub fill: Colour,
}

/// A rectangle, filled, outlined, or both.
#[derive(Clone, Debug)]
pub struct Rectangle {
    /// Where it lies.
    pub area: Rect,
    /// Its colour inside, if it is filled.
    pub fill: Option<Colour>,
    /// Its outline, if it has one.
    pub stroke: Option<Stroke>,
}

/// A line of text.
#[derive(Clone, Debug)]
pub struct Text {
    /// The point on its baseline that `anchor` names.
    pub position: Point,
    /// Where `position` lies along the text.
    pub anchor: Anchor,
    /// The text: one line, with no control characters.
    pub content: String,
    /// Its font.
    pub font: Font,
    /// Its colour.
    pub colour: Colour,
}

/// An item of a scene. Later items are drawn over earlier ones.
#[derive(Clone, Debug)]
pub enum Item {
    /// A line through points.
    Polyline(Polyline),
    /// Filled circles.
    Markers(Markers),
    /// A rectangle.
    Rectangle(Rectangle),
    /// A line of text.
    Text(Text),
}

/// A scene: its size and its items, in the order they are drawn.
#[derive(Clone, Debug)]
pub struct Scene {
    /// The size, in pixels.
    pub size: Size,
    /// The items, drawn first to last.
    pub items: Box<[Item]>,
}

/// Measures text as a back end sets it, so that a layout leaves the room its text takes.
pub trait MeasureText {
    /// The advance width of `text` set in `font`, in pixels: finite and not negative.
    fn width(&self, text: &str, font: &Font) -> f64;
}

/// A sample of a line, in the plot's coordinates.
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    /// The horizontal coordinate.
    pub abscissa: f64,
    /// The vertical coordinate.
    pub ordinate: f64,
}

/// Cells and their averages, for a step plot.
#[derive(Clone, Debug)]
pub struct Cells {
    /// The cells' edges, increasing: cell `i` lies from edge `i` to edge `i + 1`.
    pub edges: Box<[f64]>,
    /// Each cell's average, one fewer than the edges.
    pub averages: Box<[f64]>,
}

/// The shape of a series.
#[derive(Clone, Debug)]
pub enum Curve {
    /// A line through samples, in their order.
    Line(Box<[Sample]>),
    /// A step plot: each cell drawn as a flat segment over its extent, at its average.
    Steps(Cells),
}

/// A series of a plot: a curve, its colour and its name in the legend.
#[derive(Clone, Debug)]
pub struct Series {
    /// The name in the legend.
    pub name: String,
    /// The colour of its line.
    pub colour: Colour,
    /// The curve.
    pub curve: Curve,
}

/// What a plot says about one of its axes.
#[derive(Clone, Debug)]
pub struct AxisSettings {
    /// The axis's label, such as the variable it shows.
    pub label: String,
    /// The most intervals its ticks divide it into, from 2 to 100.
    pub intervals: u32,
}

/// A plot to lay out: its series, its axes and the scene's size and font.
#[derive(Clone, Debug)]
pub struct Plot {
    /// The scene's size.
    pub size: Size,
    /// The font of all its text.
    pub font: Font,
    /// The horizontal axis.
    pub horizontal: AxisSettings,
    /// The vertical axis.
    pub vertical: AxisSettings,
    /// The series, at least one, drawn in their order.
    pub series: Box<[Series]>,
}

/// The frame of a plot: where it lies in the scene, and the axes that map values into it.
#[derive(Clone, Debug)]
pub struct Frame {
    /// The frame's rectangle.
    pub area: Rect,
    /// The axis along its bottom edge, from its left edge to its right.
    pub horizontal: Axis,
    /// The axis along its left edge, from its bottom edge to its top.
    pub vertical: Axis,
}

impl Frame {
    /// The distance from the scene's left edge of `abscissa`, a value on the horizontal axis.
    #[must_use]
    pub fn left_of(&self, abscissa: f64) -> f64 {
        let axis = &self.horizontal;
        assert!(abscissa >= axis.low, "{abscissa} lies below the axis from {}", axis.low);
        assert!(abscissa <= axis.high, "{abscissa} lies above the axis up to {}", axis.high);
        let fraction = (abscissa - axis.low) / (axis.high - axis.low);
        self.area.left + fraction * self.area.width
    }

    /// The distance from the scene's top edge of `ordinate`, a value on the vertical axis.
    #[must_use]
    pub fn top_of(&self, ordinate: f64) -> f64 {
        let axis = &self.vertical;
        assert!(ordinate >= axis.low, "{ordinate} lies below the axis from {}", axis.low);
        assert!(ordinate <= axis.high, "{ordinate} lies above the axis up to {}", axis.high);
        let fraction = (axis.high - ordinate) / (axis.high - axis.low);
        self.area.top + fraction * self.area.height
    }

    /// The point of the scene where `sample` lies.
    #[must_use]
    pub fn place(&self, sample: Sample) -> Point {
        let point =
            Point { left: self.left_of(sample.abscissa), top: self.top_of(sample.ordinate) };
        assert!(point.left <= self.area.right(), "{sample:?} must lie inside the frame");
        assert!(point.top <= self.area.bottom(), "{sample:?} must lie inside the frame");
        point
    }
}

/// A plot laid out: its scene, and the frame that maps its values into the scene.
#[derive(Clone, Debug)]
pub struct Figure {
    /// The scene.
    pub scene: Scene,
    /// The frame.
    pub frame: Frame,
}

/// Lays `plot` out as a scene, with its text measured by `measure`. The series come first, so
/// that the frame, the ticks, the labels and the legend are drawn over them.
///
/// # Errors
///
/// An axis that cannot cover its series' values ([`Axis::linear`]), or a scene too small to
/// hold its frame beside the axes' labels.
pub fn lay_out<M: MeasureText>(plot: &Plot, measure: &M) -> Result<Figure> {
    assert_plot(plot);
    let frame = frame(plot, measure)?;
    let mut items = Vec::new();
    for series in &plot.series {
        let points = curve_points(&series.curve, &frame);
        let stroke = Stroke { colour: series.colour, width: SERIES_WIDTH };
        items.push(Item::Polyline(Polyline { points, stroke }));
    }
    let outline = Stroke { colour: INK, width: RULE_WIDTH };
    items.push(Item::Rectangle(Rectangle { area: frame.area, fill: None, stroke: Some(outline) }));
    push_horizontal_ticks(&mut items, &frame, &plot.font);
    push_vertical_ticks(&mut items, &frame, &plot.font);
    push_axis_labels(&mut items, &frame, plot);
    push_legend(&mut items, &frame, plot, measure);
    assert!(items.len() > plot.series.len(), "a figure holds more than its series");
    let scene = Scene { size: plot.size, items: items.into() };
    Ok(Figure { scene, frame })
}

/// Asserts what [`lay_out`] takes: a scene and a font of positive size, and at least one series,
/// each of finite values, whose cells' edges increase.
fn assert_plot(plot: &Plot) {
    let size = plot.size;
    assert!(size.width.is_finite(), "a scene has a finite width, got {size:?}");
    assert!(size.width > 0.0, "a scene has a positive width, got {size:?}");
    assert!(size.height.is_finite(), "a scene has a finite height, got {size:?}");
    assert!(size.height > 0.0, "a scene has a positive height, got {size:?}");
    let font = plot.font.size;
    assert!(font.is_finite(), "a font has a finite size, got {font}");
    assert!(font > 0.0, "a font has a positive size, got {font}");
    assert!(!plot.series.is_empty(), "a plot has at least one series");
    for series in &plot.series {
        let name = &series.name;
        match &series.curve {
            Curve::Line(samples) => {
                assert!(!samples.is_empty(), "the line {name} has at least one sample");
                for sample in samples {
                    assert!(sample.abscissa.is_finite(), "the line {name} has {sample:?}");
                    assert!(sample.ordinate.is_finite(), "the line {name} has {sample:?}");
                }
            }
            Curve::Steps(cells) => assert_cells(cells, name),
        }
    }
}

/// Asserts that `cells`, of the series `name`, has one more edge than averages, at least one
/// average, increasing edges and finite values.
fn assert_cells(cells: &Cells, name: &str) {
    assert!(!cells.averages.is_empty(), "the steps {name} have at least one cell");
    assert_eq!(cells.edges.len(), cells.averages.len() + 1, "the steps {name} have an edge more");
    for (start, end) in cells.edges.iter().zip(cells.edges.iter().skip(1)) {
        assert!(start.is_finite(), "the steps {name} have an edge {start}");
        assert!(end.is_finite(), "the steps {name} have an edge {end}");
        assert!(start < end, "the steps {name} have edges {start} and {end} out of order");
    }
    for average in &cells.averages {
        assert!(average.is_finite(), "the steps {name} have an average {average}");
    }
}

/// One of a plot's two directions.
#[derive(Clone, Copy, Debug)]
enum Side {
    /// Across, along the horizontal axis.
    Horizontal,
    /// Up, along the vertical axis.
    Vertical,
}

impl Curve {
    /// The extent of the curve's values along `side`: its abscissas or ordinates, or its
    /// cells' edges or averages.
    fn extent(&self, side: Side) -> Extent {
        let extent = match (self, side) {
            (Self::Line(samples), Side::Horizontal) => {
                extent_of(samples.iter().map(|sample| sample.abscissa))
            }
            (Self::Line(samples), Side::Vertical) => {
                extent_of(samples.iter().map(|sample| sample.ordinate))
            }
            (Self::Steps(cells), Side::Horizontal) => extent_of(cells.edges.iter().copied()),
            (Self::Steps(cells), Side::Vertical) => extent_of(cells.averages.iter().copied()),
        };
        assert!(extent.low.is_finite(), "a curve's extent is finite, got {extent:?}");
        assert!(extent.high.is_finite(), "a curve's extent is finite, got {extent:?}");
        extent
    }
}

/// The extent of `values`, of which there is at least one.
fn extent_of<I: Iterator<Item = f64>>(mut values: I) -> Extent {
    let first = values.next().expect("a curve has at least one value");
    let extent = values.fold(Extent::single(first), Extent::including);
    assert!(extent.low <= first, "the extent {extent:?} holds its first value");
    assert!(extent.high >= first, "the extent {extent:?} holds its first value");
    extent
}

/// The extent of all the series' values along `side`.
fn plot_extent(series: &[Series], side: Side) -> Extent {
    assert!(!series.is_empty(), "a plot has at least one series");
    let mut each = series.iter().map(|one| one.curve.extent(side));
    let first = each.next().expect("a plot has at least one series");
    let extent = each.fold(first, |extent, next| extent.including(next.low).including(next.high));
    assert!(extent.low <= first.low, "the extent {extent:?} holds the first series'");
    assert!(extent.high >= first.high, "the extent {extent:?} holds the first series'");
    extent
}

/// The width of `text` in `font`, as `measure` gives it, checked.
fn width_of<M: MeasureText>(measure: &M, text: &str, font: &Font) -> f64 {
    let width = measure.width(text, font);
    assert!(width.is_finite(), "the width of {text:?} must be finite, got {width}");
    assert!(width >= 0.0, "the width of {text:?} must not be negative, got {width}");
    width
}

/// The frame of `plot`: its axes over the series' values, and the rectangle that the margins
/// leave, wide enough on the left for the widest label of the vertical axis, and on the right
/// for half the last label of the horizontal axis, which is centred on the frame's right edge.
fn frame<M: MeasureText>(plot: &Plot, measure: &M) -> Result<Frame> {
    let horizontal_extent = plot_extent(&plot.series, Side::Horizontal);
    let horizontal = Axis::linear(horizontal_extent, plot.horizontal.intervals)?;
    let vertical_extent = plot_extent(&plot.series, Side::Vertical);
    let vertical = Axis::linear(vertical_extent, plot.vertical.intervals)?;
    let font = &plot.font;
    let widest = vertical
        .ticks
        .iter()
        .fold(0.0, |widest, tick| math::max(widest, width_of(measure, &tick.label, font)));
    let last = horizontal.ticks.last().expect("an axis has two ticks at least");
    let overhang = width_of(measure, &last.label, font) / 2.0;
    let left = MARGIN + widest + GAP + TICK_LENGTH;
    // The vertical axis's label, a gap, and half the label of its top tick.
    let top = MARGIN + font.size + GAP + font.size / 2.0;
    let right = MARGIN + overhang;
    // The ticks, their labels, and the horizontal axis's label.
    let bottom = TICK_LENGTH + GAP + font.size + GAP + font.size + MARGIN;
    let width = plot.size.width - left - right;
    let height = plot.size.height - top - bottom;
    ensure!(width > 0.0, "a scene {} pixels wide has no room for its frame", plot.size.width);
    ensure!(height > 0.0, "a scene {} pixels high has no room for its frame", plot.size.height);
    Ok(Frame { area: Rect { left, top, width, height }, horizontal, vertical })
}

/// The points of `curve` in the scene: a line's samples, or two points for each cell of a step
/// plot, at the cell's edges and at the height of its average.
fn curve_points(curve: &Curve, frame: &Frame) -> Box<[Point]> {
    let points: Box<[Point]> = match curve {
        Curve::Line(samples) => samples.iter().map(|&sample| frame.place(sample)).collect(),
        Curve::Steps(cells) => {
            let mut points = Vec::new();
            let spans = cells.edges.iter().zip(cells.edges.iter().skip(1));
            for ((&start, &end), &average) in spans.zip(cells.averages.iter()) {
                let top = frame.top_of(average);
                points.push(Point { left: frame.left_of(start), top });
                points.push(Point { left: frame.left_of(end), top });
            }
            assert_eq!(points.len(), 2 * cells.averages.len(), "two points for each cell");
            points.into()
        }
    };
    assert!(!points.is_empty(), "a curve has at least one point");
    points
}

/// A rule of the frame's ink from `start` to `end`.
///
/// # Symmetric
///
/// A rule is a straight segment, unfilled and with no markers at its ends, so a rule from `end`
/// to `start` draws the same pixels; only the order of its two points in the scene differs.
fn rule(start: Point, end: Point) -> Item {
    assert!(start.left.is_finite(), "a rule starts at a finite point, got {start:?}");
    assert!(start.top.is_finite(), "a rule starts at a finite point, got {start:?}");
    assert!(end.left.is_finite(), "a rule ends at a finite point, got {end:?}");
    assert!(end.top.is_finite(), "a rule ends at a finite point, got {end:?}");
    let stroke = Stroke { colour: INK, width: RULE_WIDTH };
    Item::Polyline(Polyline { points: Box::new([start, end]), stroke })
}

/// A line of text in ink, `content` in `font`, anchored at `position` by `anchor`.
fn text(position: Point, anchor: Anchor, content: &str, font: &Font) -> Item {
    assert!(position.left.is_finite(), "a text lies at a finite point, got {position:?}");
    assert!(position.top.is_finite(), "a text lies at a finite point, got {position:?}");
    let owned = content.to_owned();
    Item::Text(Text { position, anchor, content: owned, font: font.clone(), colour: INK })
}

/// Pushes the horizontal axis's ticks below the frame, each with its label centred beneath.
fn push_horizontal_ticks(items: &mut Vec<Item>, frame: &Frame, font: &Font) {
    let bottom = frame.area.bottom();
    let baseline = bottom + TICK_LENGTH + GAP + font.size;
    assert!(frame.horizontal.ticks.len() >= 2, "an axis has two ticks at least");
    for tick in &frame.horizontal.ticks {
        let left = frame.left_of(tick.value);
        let below = Point { left, top: bottom + TICK_LENGTH };
        items.push(rule(Point { left, top: bottom }, below));
        items.push(text(Point { left, top: baseline }, Anchor::Middle, &tick.label, font));
    }
    assert!(baseline > bottom, "the labels lie below the frame");
}

/// Pushes the vertical axis's ticks left of the frame, each with its label ending before it.
fn push_vertical_ticks(items: &mut Vec<Item>, frame: &Frame, font: &Font) {
    let left = frame.area.left;
    let end = left - TICK_LENGTH - GAP;
    assert!(frame.vertical.ticks.len() >= 2, "an axis has two ticks at least");
    for tick in &frame.vertical.ticks {
        let top = frame.top_of(tick.value);
        items.push(rule(Point { left: left - TICK_LENGTH, top }, Point { left, top }));
        let baseline = top + DIGIT_MIDDLE * font.size;
        items.push(text(Point { left: end, top: baseline }, Anchor::End, &tick.label, font));
    }
    assert!(end < left, "the labels lie left of the frame");
}

/// Pushes the axes' labels: the horizontal one centred below the ticks' labels, the vertical
/// one at the scene's top left, above its axis.
fn push_axis_labels(items: &mut Vec<Item>, frame: &Frame, plot: &Plot) {
    let font = &plot.font;
    let area = frame.area;
    let baseline = area.bottom() + TICK_LENGTH + GAP + font.size + GAP + font.size;
    let centre = Point { left: area.left + area.width / 2.0, top: baseline };
    items.push(text(centre, Anchor::Middle, &plot.horizontal.label, font));
    let corner = Point { left: MARGIN, top: MARGIN + font.size };
    items.push(text(corner, Anchor::Start, &plot.vertical.label, font));
    assert!(baseline <= plot.size.height, "the horizontal label lies inside the scene");
    assert!(corner.top < area.top, "the vertical label lies above the frame");
}

/// Pushes the legend inside the frame's top right corner: a box with a row for each series,
/// a sample of its line and its name.
fn push_legend<M: MeasureText>(items: &mut Vec<Item>, frame: &Frame, plot: &Plot, measure: &M) {
    let font = &plot.font;
    let widest = plot
        .series
        .iter()
        .fold(0.0, |widest, series| math::max(widest, width_of(measure, &series.name, font)));
    let width = GAP + LEGEND_SAMPLE + GAP + widest + GAP;
    let left = frame.area.right() - MARGIN - width;
    let top = frame.area.top + MARGIN;
    let mut rows = Vec::new();
    let mut baseline = top + GAP + font.size;
    for series in &plot.series {
        let middle = baseline - DIGIT_MIDDLE * font.size;
        let start = Point { left: left + GAP, top: middle };
        let end = Point { left: start.left + LEGEND_SAMPLE, top: middle };
        let stroke = Stroke { colour: series.colour, width: SERIES_WIDTH };
        rows.push(Item::Polyline(Polyline { points: Box::new([start, end]), stroke }));
        let name = Point { left: end.left + GAP, top: baseline };
        rows.push(text(name, Anchor::Start, &series.name, font));
        baseline += font.size + GAP;
    }
    // After the last row, `baseline` stands a row below it: the box ends a gap below that row.
    let height = baseline - font.size - top;
    assert!(height > 0.0, "the legend has a row for each series");
    let area = Rect { left, top, width, height };
    let border = Stroke { colour: LEGEND_BORDER, width: RULE_WIDTH };
    items.push(Item::Rectangle(Rectangle { area, fill: Some(PAPER), stroke: Some(border) }));
    items.append(&mut rows);
    assert!(rows.is_empty(), "the rows move into the scene");
}

#[cfg(test)]
mod tests {
    use super::{
        AxisSettings, Cells, Colour, Curve, Figure, Font, Item, MeasureText, Plot, Point, Sample,
        Series, Size, lay_out,
    };

    /// The colour of the series under test, which no other line of a plot has but its legend's.
    const RED: Colour = Colour { red: 200, green: 30, blue: 30 };

    /// A measurer that gives every character the same advance, 0.6 of the font's size.
    #[derive(Debug)]
    struct Monospace;

    impl MeasureText for Monospace {
        fn width(&self, text: &str, font: &Font) -> f64 {
            let count = u32::try_from(text.chars().count()).expect("a short text");
            f64::from(count) * 0.6 * font.size
        }
    }

    /// A plot of one red series, `curve`, in a scene 400 by 300 pixels, at most four intervals on
    /// each axis.
    fn plot_of(curve: Curve) -> Plot {
        let font = Font { family: "DejaVu Sans".to_owned(), size: 12.0 };
        let series = Series { name: "run".to_owned(), colour: RED, curve };
        Plot {
            size: Size { width: 400.0, height: 300.0 },
            font,
            horizontal: AxisSettings { label: "x".to_owned(), intervals: 4 },
            vertical: AxisSettings { label: "u".to_owned(), intervals: 4 },
            series: Box::new([series]),
        }
    }

    /// The points of the first red polyline of `figure`, the series: its legend's comes later.
    fn series_points(figure: &Figure) -> &[Point] {
        let mut red = figure.scene.items.iter().filter_map(|item| match item {
            Item::Polyline(polyline) if polyline.stroke.colour == RED => Some(&polyline.points),
            Item::Polyline(_) | Item::Markers(_) | Item::Rectangle(_) | Item::Text(_) => None,
        });
        let points = red.next().expect("the series' polyline");
        let legend = red.next().expect("the legend's sample of the series");
        assert_eq!(legend.len(), 2, "the legend's sample is one segment");
        assert!(red.next().is_none(), "no other red line");
        points
    }

    /// Asserts that `actual` is `expected`, bit for bit, in both coordinates.
    ///
    /// # Symmetric
    ///
    /// Equality is symmetric: with the two points swapped the assertion holds or fails alike,
    /// and its message shows both.
    fn assert_point(actual: Point, expected: Point, what: &str) {
        let message = format!("{what}: {actual:?}, expected {expected:?}");
        assert_eq!(actual.left.to_bits(), expected.left.to_bits(), "{message}");
        assert_eq!(actual.top.to_bits(), expected.top.to_bits(), "{message}");
    }

    // Goal: a line plot maps each sample linearly into the frame, the axes' low ends to the
    // frame's left and bottom edges and their high ends to its right and top edges, and the
    // frame lies inside the scene. Method: lay out samples whose ranges are round, so that the
    // axes end at the data, and pin each point of the series' polyline, bit for bit, to the
    // frame's edges and the fractions between them.
    #[test]
    fn a_line_plot_maps_samples_into_the_frame() {
        let samples = [(0.0, 0.0), (1.0, 1.0), (2.0, 4.0)]
            .map(|(abscissa, ordinate)| Sample { abscissa, ordinate });
        let figure =
            lay_out(&plot_of(Curve::Line(Box::new(samples))), &Monospace).expect("laid out");
        let frame = &figure.frame;
        let area = frame.area;
        assert!(area.left > 0.0, "the frame lies inside the scene: {area:?}");
        assert!(area.top > 0.0, "the frame lies inside the scene: {area:?}");
        assert!(area.right() < 400.0, "the frame lies inside the scene: {area:?}");
        assert!(area.bottom() < 300.0, "the frame lies inside the scene: {area:?}");
        assert_eq!(frame.horizontal.low.to_bits(), 0.0_f64.to_bits(), "the axis starts at 0");
        assert_eq!(frame.horizontal.high.to_bits(), 2.0_f64.to_bits(), "the axis ends at 2");
        assert_eq!(frame.vertical.low.to_bits(), 0.0_f64.to_bits(), "the axis starts at 0");
        assert_eq!(frame.vertical.high.to_bits(), 4.0_f64.to_bits(), "the axis ends at 4");
        let points = series_points(&figure);
        assert_eq!(points.len(), 3, "a point for each sample");
        let middle =
            Point { left: area.left + 0.5 * area.width, top: area.top + 0.75 * area.height };
        assert_point(points[0], Point { left: area.left, top: area.bottom() }, "(0, 0)");
        assert_point(points[1], middle, "(1, 1)");
        assert_point(points[2], Point { left: area.right(), top: area.top }, "(2, 4)");
    }

    // Goal: a step plot draws each cell as a flat segment over its extent, at the height of its
    // average, since the values are cell averages, and consecutive segments meet at the edge
    // their cells share. Method: lay out four cells on round ranges, and pin the polyline's
    // points in pairs, one pair a cell, bit for bit.
    #[test]
    fn a_step_plot_draws_each_cell_as_a_flat_segment() {
        let edges = [0.0, 0.25, 0.5, 0.75, 1.0];
        let averages = [1.0, 3.0, 2.0, 0.0];
        let cells = Cells { edges: Box::new(edges), averages: Box::new(averages) };
        let figure = lay_out(&plot_of(Curve::Steps(cells)), &Monospace).expect("laid out");
        let area = figure.frame.area;
        assert_eq!(figure.frame.horizontal.high.to_bits(), 1.0_f64.to_bits(), "x ends at 1");
        assert_eq!(figure.frame.vertical.high.to_bits(), 3.0_f64.to_bits(), "u ends at 3");
        let points = series_points(&figure);
        assert_eq!(points.len(), 2 * averages.len(), "two points a cell");
        let spans = edges.iter().zip(edges.iter().skip(1));
        let (pairs, rest) = points.as_chunks::<2>();
        assert!(rest.is_empty(), "the points come in pairs");
        for ((&[first, second], (&start, &end)), &average) in pairs.iter().zip(spans).zip(&averages)
        {
            let top = area.top + (3.0 - average) / 3.0 * area.height;
            let from = Point { left: area.left + start * area.width, top };
            let until = Point { left: area.left + end * area.width, top };
            assert_point(first, from, "a cell's segment starts at its left edge");
            assert_point(second, until, "a cell's segment ends at its right edge, as high");
        }
    }
}
