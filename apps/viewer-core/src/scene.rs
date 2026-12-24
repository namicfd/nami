//! Plot scenes: polylines, markers, rectangles, raster images, and text with an anchor and a font,
//! the one description that both back ends draw (ADR-20261217-0004, point 5).
//!
//! A scene is in pixels, measured from its top-left corner. [`lay_out`] builds the scene of a
//! [`Plot`]: its series inside a frame, the frame's axes with their ticks and labels
//! ([`crate::axes`]), and a legend. A line series is a polyline through its samples. A step
//! series draws each cell as a flat segment over the cell's extent, at the cell's value, since
//! the values are cell averages; the segments are joined at the cells' shared edges. Text widths
//! come from a [`MeasureText`] that the back end supplies, so that the window and the SVG lay
//! out alike.

use std::sync::Arc;

use anyhow::{Result, ensure};
use image::RgbaImage;
use kernels::math;

use crate::axes::{Axis, Extent, Scale};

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

/// The largest width or height of a scene, in pixels: far beyond any figure or window, and
/// small enough that the gaps and margins of a few pixels never round away beside it.
const SIDE_LIMIT: f64 = 100_000.0;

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

/// A raster image, stretched over a rectangle.
///
/// Each of its pixels, which holds one value of the data ([`crate::raster`]), is a block of one
/// colour, with no smoothing between blocks. A back end need not draw every block where they are
/// smaller than its own pixels.
#[derive(Clone, Debug)]
pub struct Raster {
    /// Where it lies. The pixels divide its width and its height evenly.
    pub area: Rect,
    /// The pixels, at least one, all opaque. The first row lies at the top.
    pub pixels: Arc<RgbaImage>,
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
    /// A raster image.
    Raster(Raster),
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
    /// How its values are spread along it. A logarithmic axis takes values above zero only.
    pub scale: Scale,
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
        let left = self.area.left + self.horizontal.fraction(abscissa) * self.area.width;
        assert!(left.is_finite(), "{abscissa} must lie at a finite place, got {left}");
        left
    }

    /// The distance from the scene's top edge of `ordinate`, a value on the vertical axis.
    #[must_use]
    pub fn top_of(&self, ordinate: f64) -> f64 {
        let top = self.area.top + self.vertical.fraction_from_high(ordinate) * self.area.height;
        assert!(top.is_finite(), "{ordinate} must lie at a finite place, got {top}");
        top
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
/// - a scene wider or higher than 100 000 pixels;
/// - an axis that cannot cover its series' values ([`Axis::linear`], [`Axis::logarithmic`]);
/// - a scene too small to hold its frame beside the axes' labels;
/// - an axis's label that does not fit in the scene;
/// - a legend that does not fit in the frame, for a long name or many series.
///
/// # Panics
///
/// If the scene's size or the font's size is not finite and positive, if the plot has no
/// series, if a series has no value or a value that is not finite (NaN is a bug: refuse such a
/// series before plotting it), if a step series' edges do not increase or are not one more than
/// its averages, if an axis asks for fewer than 2 or more than 100 intervals, or if `measure`
/// gives a width that is negative or not finite.
pub fn lay_out<M: MeasureText>(plot: &Plot, measure: &M) -> Result<Figure> {
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    assert_plot(plot);
    let size = plot.size;
    ensure!(
        size.width <= SIDE_LIMIT && size.height <= SIDE_LIMIT,
        "a scene is at most {SIDE_LIMIT} pixels wide and high, got {size:?}"
    );
    let frame = frame(plot, measure)?;
    let mut items = Vec::new();
    for series in &plot.series {
        let points = curve_points(&series.curve, &frame);
        let stroke = Stroke { colour: series.colour, width: SERIES_WIDTH };
        items.push(Item::Polyline(Polyline { points, stroke }));
    }
    let outline = Stroke { colour: INK, width: RULE_WIDTH };
    items.push(Item::Rectangle(Rectangle { area: frame.area, fill: None, stroke: Some(outline) }));
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    push_horizontal_ticks(&mut items, &frame, &plot.font);
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    push_vertical_ticks(&mut items, &frame, &plot.font);
    push_axis_labels(&mut items, &frame, plot, measure)?;
    push_legend(&mut items, &frame, plot, measure)?;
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
            // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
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

/// The axis over `extent` on the scale and with the intervals that `settings` ask for.
///
/// # Errors
///
/// The axis cannot cover `extent`, as [`Axis::linear`] and [`Axis::logarithmic`] say.
fn axis_over(extent: Extent, settings: &AxisSettings) -> Result<Axis> {
    let axis = match settings.scale {
        Scale::Linear => Axis::linear(extent, settings.intervals)?,
        Scale::Logarithmic => Axis::logarithmic(extent, settings.intervals)?,
    };
    assert_eq!(axis.scale, settings.scale, "the axis has the scale asked for");
    assert!(axis.ticks.len() >= 2, "an axis has two ticks at least, got {axis:?}");
    Ok(axis)
}

/// The frame of `plot`: its axes over the series' values, and the rectangle that the margins
/// leave. On the left they leave room for the widest label of the vertical axis, and for half
/// the first label of the horizontal axis, which is centred on the frame's left edge, whichever
/// is wider; on the right, for half the last label of the horizontal axis, centred on the
/// frame's right edge.
fn frame<M: MeasureText>(plot: &Plot, measure: &M) -> Result<Frame> {
    let horizontal_extent = plot_extent(&plot.series, Side::Horizontal);
    let horizontal = axis_over(horizontal_extent, &plot.horizontal)?;
    let vertical_extent = plot_extent(&plot.series, Side::Vertical);
    let vertical = axis_over(vertical_extent, &plot.vertical)?;
    let font = &plot.font;
    let widest = vertical
        .ticks
        .iter()
        .fold(0.0, |widest, tick| math::max(widest, width_of(measure, &tick.label, font)));
    let first = horizontal.ticks.first().expect("an axis has two ticks at least");
    let underhang = width_of(measure, &first.label, font) / 2.0;
    let last = horizontal.ticks.last().expect("an axis has two ticks at least");
    let overhang = width_of(measure, &last.label, font) / 2.0;
    let left = math::max(MARGIN + widest + GAP + TICK_LENGTH, MARGIN + underhang);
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

/// A rule of the frame's ink between its two `ends`, from the first to the second.
fn rule(ends: [Point; 2]) -> Item {
    for end in ends {
        assert!(end.left.is_finite(), "a rule's ends are finite points, got {ends:?}");
        assert!(end.top.is_finite(), "a rule's ends are finite points, got {ends:?}");
    }
    let stroke = Stroke { colour: INK, width: RULE_WIDTH };
    Item::Polyline(Polyline { points: Box::new(ends), stroke })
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
        items.push(rule([Point { left, top: bottom }, below]));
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
        items.push(rule([Point { left: left - TICK_LENGTH, top }, Point { left, top }]));
        let baseline = top + DIGIT_MIDDLE * font.size;
        items.push(text(Point { left: end, top: baseline }, Anchor::End, &tick.label, font));
    }
    assert!(end < left, "the labels lie left of the frame");
}

/// Pushes the axes' labels: the horizontal one centred below the ticks' labels, the vertical
/// one at the scene's top left, above its axis.
///
/// # Errors
///
/// A label that does not fit in the scene's width, the horizontal one centred on the frame.
fn push_axis_labels<M: MeasureText>(
    items: &mut Vec<Item>,
    frame: &Frame,
    plot: &Plot,
    measure: &M,
) -> Result<()> {
    let font = &plot.font;
    let area = frame.area;
    let scene_width = plot.size.width;
    let baseline = area.bottom() + TICK_LENGTH + GAP + font.size + GAP + font.size;
    let centre = Point { left: area.left + area.width / 2.0, top: baseline };
    let across = &plot.horizontal.label;
    let half = width_of(measure, across, font) / 2.0;
    ensure!(
        centre.left - half >= 0.0 && centre.left + half <= scene_width,
        "the horizontal axis's label {across:?} does not fit in a scene {scene_width} pixels wide"
    );
    items.push(text(centre, Anchor::Middle, across, font));
    let corner = Point { left: MARGIN, top: MARGIN + font.size };
    let upward = &plot.vertical.label;
    ensure!(
        corner.left + width_of(measure, upward, font) <= scene_width,
        "the vertical axis's label {upward:?} does not fit in a scene {scene_width} pixels wide"
    );
    items.push(text(corner, Anchor::Start, upward, font));
    assert!(baseline <= plot.size.height, "the horizontal label lies inside the scene");
    assert!(corner.top < area.top, "the vertical label lies above the frame");
    Ok(())
}

/// Pushes the legend inside the frame's top right corner: a box with a row for each series,
/// a sample of its line and its name.
///
/// # Errors
///
/// A legend that does not fit in the frame: too wide for its longest name, or too high for
/// its number of series.
fn push_legend<M: MeasureText>(
    items: &mut Vec<Item>,
    frame: &Frame,
    plot: &Plot,
    measure: &M,
) -> Result<()> {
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
    assert_eq!(rows.len(), 2 * plot.series.len(), "a sample and a name for each series");
    let area = Rect { left, top, width, height };
    let inside = frame.area;
    ensure!(
        area.left >= inside.left && area.bottom() <= inside.bottom(),
        "the legend, {width:.1} by {height:.1} pixels, does not fit in the frame, {:.1} by {:.1} \
         pixels: shorten the series' names, or plot fewer series",
        inside.width,
        inside.height
    );
    let border = Stroke { colour: LEGEND_BORDER, width: RULE_WIDTH };
    items.push(Item::Rectangle(Rectangle { area, fill: Some(PAPER), stroke: Some(border) }));
    items.append(&mut rows);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        Anchor, AxisSettings, Cells, Colour, Curve, DIGIT_MIDDLE, Figure, Font, GAP, INK, Item,
        LEGEND_BORDER, LEGEND_SAMPLE, MARGIN, MeasureText, PAPER, Plot, Point, Rectangle, Sample,
        Scale, Series, Size, TICK_LENGTH, Text, lay_out,
    };

    /// The colour of the series under test, which no other line of a plot has but its legend's.
    const RED: Colour = Colour { red: 200, green: 30, blue: 30 };

    /// The colour of a second series.
    const BLUE: Colour = Colour { red: 30, green: 30, blue: 200 };

    /// A measurer that gives every character the same advance, this fraction of the font's size.
    #[derive(Debug)]
    struct Advance(f64);

    impl MeasureText for Advance {
        fn width(&self, text: &str, font: &Font) -> f64 {
            let count = u32::try_from(text.chars().count()).expect("a short text");
            f64::from(count) * self.0 * font.size
        }
    }

    /// The measurer of most tests: 0.6 of the font's size a character, 7.2 pixels at 12.
    const MONOSPACE: Advance = Advance(0.6);

    /// A series named `name`, of colour `colour`, through `samples`.
    fn line(name: &str, colour: Colour, points: &[(f64, f64)]) -> Series {
        let samples: Box<[Sample]> =
            points.iter().map(|&(abscissa, ordinate)| Sample { abscissa, ordinate }).collect();
        Series { name: name.to_owned(), colour, curve: Curve::Line(samples) }
    }

    /// A plot of `series` in a scene 400 by 300 pixels, at most four intervals on each axis.
    fn plot_of(series: Vec<Series>) -> Plot {
        let font = Font { family: "DejaVu Sans".to_owned(), size: 12.0 };
        Plot {
            size: Size { width: 400.0, height: 300.0 },
            font,
            horizontal: AxisSettings { label: "x".to_owned(), intervals: 4, scale: Scale::Linear },
            vertical: AxisSettings { label: "u".to_owned(), intervals: 4, scale: Scale::Linear },
            series: series.into(),
        }
    }

    /// The plot of most tests: one red series `run` through (0, 0), (1, 1) and (2, 4).
    fn parabola() -> Plot {
        plot_of(vec![line("run", RED, &[(0.0, 0.0), (1.0, 1.0), (2.0, 4.0)])])
    }

    /// The points of the first red polyline of `figure`, the series: its legend's comes later.
    fn series_points(figure: &Figure) -> &[Point] {
        let mut red = figure.scene.items.iter().filter_map(|item| match item {
            Item::Polyline(polyline) if polyline.stroke.colour == RED => Some(&polyline.points),
            Item::Polyline(_)
            | Item::Markers(_)
            | Item::Raster(_)
            | Item::Rectangle(_)
            | Item::Text(_) => None,
        });
        let points = red.next().expect("the series' polyline");
        let legend = red.next().expect("the legend's sample of the series");
        assert_eq!(legend.len(), 2, "the legend's sample is one segment");
        assert!(red.next().is_none(), "no other red line");
        points
    }

    /// The texts of `figure`, in the order they are drawn.
    fn texts(figure: &Figure) -> Vec<&Text> {
        let found = figure.scene.items.iter().filter_map(|item| match item {
            Item::Text(text) => Some(text),
            Item::Polyline(_) | Item::Markers(_) | Item::Raster(_) | Item::Rectangle(_) => None,
        });
        found.collect()
    }

    /// The points of the polylines of `figure` in ink, two each: the ticks.
    fn ticks(figure: &Figure) -> Vec<&[Point]> {
        let found = figure.scene.items.iter().filter_map(|item| match item {
            Item::Polyline(polyline) if polyline.stroke.colour == INK => Some(&*polyline.points),
            Item::Polyline(_)
            | Item::Markers(_)
            | Item::Raster(_)
            | Item::Rectangle(_)
            | Item::Text(_) => None,
        });
        found.collect()
    }

    /// The bits of `point`'s two coordinates, to compare points exactly.
    fn bits(point: Point) -> [u64; 2] {
        [point.left.to_bits(), point.top.to_bits()]
    }

    /// Asserts that every text of `figure`, measured by `measure`, lies inside its scene: across,
    /// by its anchor and its width, and down, from a font's size above its baseline to it.
    fn assert_texts_inside(figure: &Figure, measure: &Advance) {
        let size = figure.scene.size;
        for text in texts(figure) {
            let width = measure.width(&text.content, &text.font);
            let left = match text.anchor {
                Anchor::Start => text.position.left,
                Anchor::Middle => text.position.left - width / 2.0,
                Anchor::End => text.position.left - width,
            };
            assert!(left >= 0.0, "{text:?} starts inside the scene");
            assert!(left + width <= size.width, "{text:?} ends inside the scene");
            assert!(text.position.top - text.font.size >= 0.0, "{text:?} is below the top");
            assert!(text.position.top <= size.height, "{text:?} is above the bottom");
        }
    }

    // Goal: a line plot maps each sample linearly into the frame, the axes' low ends to the
    // frame's left and bottom edges and their high ends to its right and top edges, and the
    // frame lies inside the scene. Method: lay out samples whose ranges are round, so that the
    // axes end at the data, and pin each point of the series' polyline, bit for bit, to the
    // frame's edges and the fractions between them.
    #[test]
    fn a_line_plot_maps_samples_into_the_frame() {
        let figure = lay_out(&parabola(), &MONOSPACE).expect("laid out");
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
        let low = Point { left: area.left, top: area.bottom() };
        assert_eq!(bits(points[0]), bits(low), "(0, 0) at the bottom left: {points:?}");
        assert_eq!(bits(points[1]), bits(middle), "(1, 1) between: {points:?}");
        let high = Point { left: area.right(), top: area.top };
        assert_eq!(bits(points[2]), bits(high), "(2, 4) at the top right: {points:?}");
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
        let steps = Series { name: "run".to_owned(), colour: RED, curve: Curve::Steps(cells) };
        let figure = lay_out(&plot_of(vec![steps]), &MONOSPACE).expect("laid out");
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
            assert_eq!(bits(first), bits(from), "a cell's segment starts at its left edge");
            assert_eq!(bits(second), bits(until), "a cell's segment ends at its right edge");
        }
    }

    // Goal: each tick is a rule outside the frame, down from its bottom edge on the horizontal
    // axis and in to its left edge on the vertical one, with its label beside it: centred below
    // the horizontal ticks, and ending a gap before the vertical ones; the horizontal axis's
    // label stands centred below the ticks' labels, the vertical one's at the top left. Method:
    // lay out the parabola and pin every tick's points in their order, and the text, anchor and
    // position of every tick's label and of both axes' labels, bit for bit.
    #[test]
    fn ticks_and_labels_stand_beside_the_frame() {
        let figure = lay_out(&parabola(), &MONOSPACE).expect("laid out");
        let (frame, area) = (&figure.frame, figure.frame.area);
        let (rules, labels) = (ticks(&figure), texts(&figure));
        let (horizontal, vertical) = (&frame.horizontal.ticks, &frame.vertical.ticks);
        assert_eq!(rules.len(), horizontal.len() + vertical.len(), "a rule for each tick");
        assert_eq!(labels.len(), rules.len() + 3, "a label for each tick, two axes, one name");
        let baseline = area.bottom() + TICK_LENGTH + GAP + 12.0;
        for ((rule, label), tick) in rules.iter().zip(&labels).zip(horizontal.iter()) {
            let left = frame.left_of(tick.value);
            let ends = [
                Point { left, top: area.bottom() },
                Point { left, top: area.bottom() + TICK_LENGTH },
            ];
            assert_eq!(
                rule.iter().map(|&end| bits(end)).collect::<Vec<_>>(),
                ends.map(bits),
                "the tick of {tick:?}"
            );
            assert_eq!(label.content, tick.label, "the label of {tick:?}");
            assert_eq!(label.anchor, Anchor::Middle, "a horizontal label is centred");
            assert_eq!(bits(label.position), bits(Point { left, top: baseline }), "{label:?}");
        }
        let contents: Vec<&str> = labels.iter().map(|label| label.content.as_str()).collect();
        assert_eq!(contents[..5], ["0.0", "0.5", "1.0", "1.5", "2.0"], "the labels of x");
        assert_eq!(contents[5..], ["0", "1", "2", "3", "4", "x", "u", "run"], "the rest");
        let later = rules.iter().zip(&labels).skip(horizontal.len()).zip(vertical.iter());
        for ((rule, label), tick) in later {
            let top = frame.top_of(tick.value);
            let ends =
                [Point { left: area.left - TICK_LENGTH, top }, Point { left: area.left, top }];
            assert_eq!(
                rule.iter().map(|&end| bits(end)).collect::<Vec<_>>(),
                ends.map(bits),
                "the tick of {tick:?}"
            );
            assert_eq!(label.content, tick.label, "the label of {tick:?}");
            assert_eq!(label.anchor, Anchor::End, "a vertical label ends before its tick");
            let position = Point { left: ends[0].left - GAP, top: top + DIGIT_MIDDLE * 12.0 };
            assert_eq!(bits(label.position), bits(position), "{label:?}");
        }
        let below = area.bottom() + TICK_LENGTH + GAP + 12.0 + GAP + 12.0;
        let centre = Point { left: area.left + area.width / 2.0, top: below };
        assert_eq!(bits(labels[10].position), bits(centre), "the horizontal axis's label");
        assert_eq!(labels[10].anchor, Anchor::Middle, "the horizontal axis's label is centred");
        let corner = Point { left: MARGIN, top: MARGIN + 12.0 };
        assert_eq!(bits(labels[11].position), bits(corner), "the vertical axis's label");
        assert_eq!(labels[11].anchor, Anchor::Start, "the vertical axis's label starts there");
        assert_texts_inside(&figure, &MONOSPACE);
    }

    // Goal: the layout takes every text's width from the measurer that the back end supplies:
    // the frame leaves room for the widest label of the vertical axis on its left and half the
    // last horizontal label on its right, and the legend for its longest name. Method: lay out
    // the parabola with three measurers, and pin the frame's edges and the legend's width to the
    // widths each measurer gives.
    #[test]
    fn the_layout_takes_text_widths_from_the_measurer() {
        let font = Font { family: "DejaVu Sans".to_owned(), size: 12.0 };
        for measure in [Advance(0.6), Advance(1.0), Advance(1.5)] {
            let figure = lay_out(&parabola(), &measure).expect("laid out");
            let area = figure.frame.area;
            let left = MARGIN + measure.width("4", &font) + GAP + TICK_LENGTH;
            assert_eq!(area.left.to_bits(), left.to_bits(), "{measure:?}: room for `4`");
            let width = 400.0 - left - (MARGIN + measure.width("2.0", &font) / 2.0);
            assert_eq!(area.width.to_bits(), width.to_bits(), "{measure:?}: half of `2.0`");
            let found = figure.scene.items.iter().find_map(|item| match item {
                Item::Rectangle(rectangle) if rectangle.fill == Some(PAPER) => Some(rectangle.area),
                Item::Polyline(_)
                | Item::Markers(_)
                | Item::Raster(_)
                | Item::Rectangle(_)
                | Item::Text(_) => None,
            });
            let legend_width = GAP + LEGEND_SAMPLE + GAP + measure.width("run", &font) + GAP;
            let legend = found.expect("the legend's box");
            assert_eq!(
                legend.width.to_bits(),
                legend_width.to_bits(),
                "{measure:?}: room for `run`"
            );
            assert_texts_inside(&figure, &measure);
        }
    }

    // Goal: the legend lies inside the frame's top right corner, with a row for each series in
    // its order: a sample of the series' line in its colour and its name, one row a font's size
    // and a gap below the last. Method: lay out two series and pin the legend's box and rows.
    #[test]
    fn the_legend_names_each_series_inside_the_frame() {
        let exact = line("exact", BLUE, &[(0.0, 0.5), (2.0, 3.5)]);
        let plot = plot_of(vec![line("run", RED, &[(0.0, 0.0), (2.0, 4.0)]), exact]);
        let figure = lay_out(&plot, &MONOSPACE).expect("laid out");
        let area = figure.frame.area;
        let items = &figure.scene.items;
        let position = items.iter().position(|item| match item {
            Item::Rectangle(rectangle) => rectangle.fill == Some(PAPER),
            Item::Polyline(_) | Item::Markers(_) | Item::Raster(_) | Item::Text(_) => false,
        });
        let boxed = position.expect("the legend's box");
        let Some(Item::Rectangle(legend)) = items.get(boxed) else { unreachable!("a rectangle") };
        let box_area = legend.area;
        assert!(box_area.left >= area.left, "the legend lies inside the frame: {box_area:?}");
        assert!(box_area.bottom() <= area.bottom(), "the legend lies inside the frame");
        let right = area.right() - MARGIN - box_area.width;
        assert_eq!(box_area.left.to_bits(), right.to_bits(), "at the frame's right, a margin in");
        assert_eq!(box_area.top.to_bits(), (area.top + MARGIN).to_bits(), "at the top");
        let (rows, rest) =
            items.get(boxed + 1..).expect("the rows follow the box").as_chunks::<2>();
        assert!(rest.is_empty(), "the rows come in pairs");
        assert_eq!(rows.len(), 2, "a sample and a name for each series");
        for (index, (pair, (name, colour))) in
            (0..).zip(rows.iter().zip([("run", RED), ("exact", BLUE)]))
        {
            let baseline = box_area.top + GAP + 12.0 + f64::from(index) * (12.0 + GAP);
            let [Item::Polyline(sample), Item::Text(text)] = pair else { unreachable!("a row") };
            assert_eq!(sample.stroke.colour, colour, "the sample of {name} has its colour");
            assert_eq!(text.content, name, "the rows follow the series");
            assert_eq!(text.position.top.to_bits(), baseline.to_bits(), "row {index}");
        }
    }

    // Goal: the first horizontal label, centred on the frame's left edge, stays inside the scene
    // even when it is wider than the vertical axis's labels, as the last does on the right.
    // Method: lay out a range whose labels are long (`1000.0001`) beside short ones (`0` to
    // `4`), pin the frame's left edge to half the first label, and check every text.
    #[test]
    fn the_first_horizontal_label_stays_inside_the_scene() {
        let plot = plot_of(vec![line("run", RED, &[(1000.0001, 0.0), (1000.0005, 4.0)])]);
        let figure = lay_out(&plot, &MONOSPACE).expect("laid out");
        let first = figure.frame.horizontal.ticks.first().expect("a tick");
        assert_eq!(first.label, "1000.0001", "the first label is the long one");
        let half = MONOSPACE.width(&first.label, &plot.font) / 2.0;
        let left = MARGIN + half;
        assert_eq!(figure.frame.area.left.to_bits(), left.to_bits(), "room for half the label");
        assert_texts_inside(&figure, &MONOSPACE);
    }

    // Goal: a plot that does not fit is refused with an error that says why, and never clipped:
    // a legend too wide for its longest name or too high for its series, an axis's label wider
    // than the scene, and a scene beyond its size limit. Method: lay out each such plot.
    #[test]
    fn a_plot_that_does_not_fit_is_refused() {
        let samples = [(0.0, 0.0), (2.0, 4.0)];
        let long = "a series whose name is fifty characters long, nine";
        assert_eq!(long.chars().count(), 50, "a name of fifty characters");
        let too_wide = lay_out(&plot_of(vec![line(long, RED, &samples)]), &MONOSPACE);
        let wide = too_wide.expect_err("a legend too wide");
        assert!(wide.to_string().contains("legend"), "the refusal says why: {wide}");
        let many: Vec<Series> = (0..14).map(|_| line("run", RED, &samples)).collect();
        let high = lay_out(&plot_of(many), &MONOSPACE).expect_err("a legend too high");
        assert!(high.to_string().contains("legend"), "the refusal says why: {high}");
        let mut labelled = parabola();
        labelled.horizontal.label = "x".repeat(60);
        let label = lay_out(&labelled, &MONOSPACE).expect_err("a label too wide");
        assert!(label.to_string().contains("axis's label"), "the refusal says why: {label}");
        let mut huge = parabola();
        huge.size.height = 1.0e18;
        let refused = lay_out(&huge, &MONOSPACE).expect_err("a scene too high");
        assert!(refused.to_string().contains("at most"), "the refusal says why: {refused}");
    }

    // Goal: each axis has the scale that its settings ask for: on logarithmic axes a power law is a
    // straight line and the ticks are powers of ten, one axis may be logarithmic alone, and a value
    // without a logarithm is refused. Method: 1 / x at 1, 10 and 100 on both axes, whose points lie
    // at the frame's corners and centre; then with the vertical axis linear, where the middle
    // point lies at nine tenths of the height; then the parabola through (0, 0).
    #[test]
    fn a_logarithmic_axis_spreads_its_values_by_their_ratios() {
        let mut plot = plot_of(vec![line("run", RED, &[(1.0, 1.0), (10.0, 0.1), (100.0, 0.01)])]);
        plot.horizontal.scale = Scale::Logarithmic;
        plot.vertical.scale = Scale::Logarithmic;
        let figure = lay_out(&plot, &MONOSPACE).expect("laid out");
        let labels: Vec<&str> = texts(&figure).iter().map(|text| &*text.content).collect();
        assert_eq!(labels[..6], ["1", "10", "100", "0.01", "0.1", "1"], "powers of ten");
        let assert_places = |shown: &Figure, expected: [(f64, f64); 3]| {
            let area = shown.frame.area;
            let points = series_points(shown);
            assert_eq!(points.len(), 3, "a point for each sample");
            for (point, (across, down)) in points.iter().zip(expected) {
                let left = area.left + across * area.width;
                let top = area.top + down * area.height;
                assert!((point.left - left).abs() <= 1.0e-9, "{point:?} lies {across} across");
                assert!((point.top - top).abs() <= 1.0e-9, "{point:?} lies {down} down");
            }
        };
        assert_places(&figure, [(0.0, 0.0), (0.5, 0.5), (1.0, 1.0)]);

        plot.vertical.scale = Scale::Linear;
        let mixed = lay_out(&plot, &MONOSPACE).expect("laid out");
        assert_places(&mixed, [(0.0, 0.0), (0.5, 0.9), (1.0, 0.99)]);

        let mut zero = parabola();
        zero.vertical.scale = Scale::Logarithmic;
        let refused = lay_out(&zero, &MONOSPACE).expect_err("0 has no logarithm");
        assert!(refused.to_string().contains("above zero"), "the refusal says why: {refused}");
    }

    /// The rectangles of `figure`, in the order they are drawn.
    fn rectangles(figure: &Figure) -> Vec<&Rectangle> {
        let found = figure.scene.items.iter().filter_map(|item| match item {
            Item::Rectangle(rectangle) => Some(rectangle),
            Item::Polyline(_) | Item::Markers(_) | Item::Raster(_) | Item::Text(_) => None,
        });
        found.collect()
    }

    // Goal: a font without a size is a bug, which `lay_out` reports.
    #[test]
    #[should_panic(expected = "a font has a positive size")]
    fn a_font_without_a_size_is_a_bug() {
        let mut plot = parabola();
        plot.font.size = 0.0;
        let _figure = lay_out(&plot, &MONOSPACE).expect("laid out");
    }

    // Goal: a step plot whose cells' edges are out of order, also past the first two, is a bug.
    #[test]
    #[should_panic(expected = "the steps run have edges 2 and 1 out of order")]
    fn cells_out_of_order_are_a_bug() {
        let cells = Cells { edges: Box::new([0.0, 2.0, 1.0]), averages: Box::new([1.0, 2.0]) };
        let steps = Series { name: "run".to_owned(), colour: RED, curve: Curve::Steps(cells) };
        let _figure = lay_out(&plot_of(vec![steps]), &MONOSPACE).expect("laid out");
    }

    // Goal: the frame leaves the room that its texts take above and below it, and is outlined in
    // ink. Method: at a font of 12 pixels, 8 + 12 + 4 + 6 pixels lie above the frame and
    // 5 + 4 + 12 + 4 + 12 + 8 below it, in a scene 300 pixels high.
    #[test]
    fn the_frame_leaves_room_above_and_below() {
        let figure = lay_out(&parabola(), &MONOSPACE).expect("laid out");
        let area = figure.frame.area;
        assert_eq!(area.top.to_bits(), 30.0_f64.to_bits(), "the room above");
        assert_eq!(area.bottom().to_bits(), 255.0_f64.to_bits(), "the room below");
        let drawn = rectangles(&figure);
        let [outline, _legend] = &drawn[..] else { unreachable!("the frame and the legend") };
        assert_eq!(outline.area.left.to_bits(), area.left.to_bits(), "around the frame");
        assert_eq!(outline.area.top.to_bits(), area.top.to_bits(), "around the frame");
        assert_eq!(outline.area.width.to_bits(), area.width.to_bits(), "around the frame");
        assert_eq!(outline.area.height.to_bits(), area.height.to_bits(), "around the frame");
        assert_eq!(outline.fill, None, "the frame is not filled");
        let stroke = outline.stroke.expect("the frame has an outline");
        assert_eq!(stroke.colour, INK, "the frame is drawn in ink");
    }

    // Goal: texts of no width take no room. Method: lay out the parabola with a measurer that
    // gives every text the width zero, and pin the frame's left edge and the legend's width to
    // the gaps alone.
    #[test]
    fn texts_of_no_width_take_no_room() {
        let figure = lay_out(&parabola(), &Advance(0.0)).expect("laid out");
        let left = MARGIN + GAP + TICK_LENGTH;
        assert_eq!(figure.frame.area.left.to_bits(), left.to_bits(), "only the gaps");
        let drawn = rectangles(&figure);
        let [_outline, legend] = &drawn[..] else { unreachable!("the frame and the legend") };
        let width = GAP + LEGEND_SAMPLE + GAP + GAP;
        assert_eq!(legend.area.width.to_bits(), width.to_bits(), "only the sample and the gaps");
    }

    // Goal: the room on the frame's left is for half the first horizontal label, not the last.
    // Method: powers of ten from `0.0001` to `1`, beside the vertical axis's short labels.
    #[test]
    fn the_first_horizontal_label_sets_the_room_on_the_left() {
        let mut plot = plot_of(vec![line("run", RED, &[(1.0e-4, 0.0), (1.0, 4.0)])]);
        plot.horizontal.scale = Scale::Logarithmic;
        let figure = lay_out(&plot, &MONOSPACE).expect("laid out");
        let half = MONOSPACE.width("0.0001", &plot.font) / 2.0;
        assert_eq!(figure.frame.area.left.to_bits(), (MARGIN + half).to_bits(), "half `0.0001`");
        assert_texts_inside(&figure, &MONOSPACE);
    }

    // Goal: each axis has at most the intervals asked for, and as many as fit, on both scales.
    // Method: at most four intervals over ranges that five would divide more finely (0 to 1 by
    // 0.2, and five decades one by one), and over four decades, which three would not divide one
    // by one.
    #[test]
    fn an_axis_has_the_intervals_asked_for() {
        let labels = |high: f64, scale: Scale| -> Vec<String> {
            let low = if scale == Scale::Linear { 0.0 } else { 1.0 };
            let mut plot = plot_of(vec![line("run", RED, &[(low, 0.0), (high, 4.0)])]);
            plot.horizontal.scale = scale;
            let figure = lay_out(&plot, &MONOSPACE).expect("laid out");
            figure.frame.horizontal.ticks.iter().map(|tick| tick.label.clone()).collect()
        };
        assert_eq!(labels(1.0, Scale::Linear), ["0.0", "0.5", "1.0"], "0 to 1");
        let decades = labels(1.0e4, Scale::Logarithmic);
        assert_eq!(decades, ["1", "10", "100", "1000", "10000"], "four decades");
        assert_eq!(labels(1.0e5, Scale::Logarithmic), ["1e0", "1e2", "1e4", "1e6"], "five");
    }

    // Goal: a value too large for an axis is refused with an error, not a panic.
    #[test]
    fn a_value_too_large_for_an_axis_is_refused() {
        let plot = plot_of(vec![line("run", RED, &[(0.0, 0.0), (1.0e301, 4.0)])]);
        let refused = lay_out(&plot, &MONOSPACE).expect_err("beyond the axis");
        assert!(refused.to_string().contains("magnitude up to"), "it says why: {refused}");
    }

    // Goal: the horizontal axis's label needs half its width on each side of the frame's centre,
    // and no more. Method: a label of 216 pixels, whose whole width would not fit on one side.
    #[test]
    fn a_label_that_fits_around_the_centre_is_laid_out() {
        let mut plot = parabola();
        plot.horizontal.label = "x".repeat(30);
        let figure = lay_out(&plot, &MONOSPACE).expect("the label fits");
        assert_texts_inside(&figure, &MONOSPACE);
    }

    // Goal: the legend's box has a border and ends a gap below its last row, and each row's
    // sample runs from a gap inside the box, at the middle of the digits, to a gap before the
    // name. Method: lay out two series and pin the box's height, its border, and each row's
    // points, in their order, and its name's position.
    #[test]
    fn the_legend_places_each_sample_before_its_name() {
        let exact = line("exact", BLUE, &[(0.0, 0.5), (2.0, 3.5)]);
        let plot = plot_of(vec![line("run", RED, &[(0.0, 0.0), (2.0, 4.0)]), exact]);
        let figure = lay_out(&plot, &MONOSPACE).expect("laid out");
        let drawn = rectangles(&figure);
        let [_outline, legend] = &drawn[..] else { unreachable!("the frame and the legend") };
        let height = GAP + 12.0 + GAP + 12.0 + GAP;
        assert_eq!(legend.area.height.to_bits(), height.to_bits(), "two rows and their gaps");
        let border = legend.stroke.expect("the legend has a border");
        assert_eq!(border.colour, LEGEND_BORDER, "the border's colour");
        let items = &figure.scene.items;
        let rows = items.get(items.len() - 4..).expect("the legend's rows are drawn last");
        for (row, baseline) in rows
            .as_chunks::<2>()
            .0
            .iter()
            .zip([legend.area.top + GAP + 12.0, legend.area.top + GAP + 12.0 + 12.0 + GAP])
        {
            let [Item::Polyline(sample), Item::Text(name)] = row else { unreachable!("a row") };
            let top = baseline - DIGIT_MIDDLE * 12.0;
            let start = Point { left: legend.area.left + GAP, top };
            let end = Point { left: start.left + LEGEND_SAMPLE, top };
            let points: Vec<[u64; 2]> = sample.points.iter().map(|&point| bits(point)).collect();
            assert_eq!(points, [bits(start), bits(end)], "the sample of {name:?}");
            let position = Point { left: end.left + GAP, top: baseline };
            assert_eq!(bits(name.position), bits(position), "{name:?}");
        }
    }
}
