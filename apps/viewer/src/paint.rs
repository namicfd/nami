//! The gpui painter of scenes, which measures text with gpui's text system so that the layout
//! matches the SVG's (ADR-20261217-0004, point 5).
//!
//! A polyline is a stroked path, mitred as SVG's are; a marker is a quad with round corners; a
//! rectangle is a quad whose outline is centred on its edges, as SVG's is; a text is a line that
//! gpui shapes, placed by its baseline. gpui rounds the edges of quads, though not of paths, to
//! whole device pixels, so a marker or a rectangle can lie half a device pixel from its place in
//! the SVG.

use std::fmt;
use std::rc::Rc;

use anyhow::Result;
use gpui::{
    App, BorderStyle, Bounds, Hsla, IntoElement, PathBuilder, Pixels, Point as Position,
    ShapedLine, SharedString, Styled as _, TextAlign, TextRun, Window, WindowTextSystem, canvas,
    font, point, px, quad, rgb, size, transparent_black,
};
use viewer_core::scene::{
    Anchor, Colour, Font, Item, Markers, MeasureText, Point, Polyline, Rect, Rectangle, Scene, Text,
};

/// Measures text with gpui's text system, which also sets the text that [`element`] paints.
#[derive(Clone)]
pub struct Measurer {
    /// The text system.
    system: Rc<WindowTextSystem>,
}

impl fmt::Debug for Measurer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Measurer").finish_non_exhaustive()
    }
}

impl Measurer {
    /// A measurer that uses `system`, such as a window's.
    #[must_use]
    pub const fn new(system: Rc<WindowTextSystem>) -> Self {
        Self { system }
    }
}

impl MeasureText for Measurer {
    fn width(&self, text: &str, font: &Font) -> f64 {
        let black = Colour { red: 0, green: 0, blue: 0 };
        let width = f64::from(f32::from(shape(&self.system, text, font, black).width()));
        assert!(width.is_finite(), "gpui gives {text:?} a finite width, got {width}");
        assert!(width >= 0.0, "gpui gives {text:?} a width that is not negative, got {width}");
        width
    }
}

/// An element that paints `scene` at its own top-left corner, and has the scene's size.
///
/// An item that gpui cannot paint, such as a glyph it cannot rasterise, is a panic: the scene is
/// the app's own, so it is a bug.
#[must_use]
pub fn element(scene: Scene) -> impl IntoElement {
    let (width, height) = (Pixels::from(scene.size.width), Pixels::from(scene.size.height));
    assert!(width > px(0.0), "a scene has a positive width, got {width:?}");
    assert!(height > px(0.0), "a scene has a positive height, got {height:?}");
    canvas(
        |_, _, _| (),
        move |bounds, (), window, app| {
            paint(&scene, bounds.origin, window, app).expect("gpui paints the app's scene");
        },
    )
    .w(width)
    .h(height)
    .flex_none()
}

/// Paints `scene`'s items in their order, with its top-left corner at `origin`.
fn paint(
    scene: &Scene,
    origin: Position<Pixels>,
    window: &mut Window,
    app: &mut App,
) -> Result<()> {
    for item in &scene.items {
        match item {
            Item::Polyline(polyline) => paint_polyline(polyline, origin, window)?,
            Item::Markers(markers) => paint_markers(markers, origin, window),
            Item::Rectangle(rectangle) => paint_rectangle(rectangle, origin, window),
            Item::Text(text) => paint_text(text, origin, window, app)?,
        }
    }
    Ok(())
}

/// Strokes `polyline`. One of a single point draws nothing, as in SVG.
fn paint_polyline(
    polyline: &Polyline,
    origin: Position<Pixels>,
    window: &mut Window,
) -> Result<()> {
    let stroke = polyline.stroke;
    assert!(stroke.width > 0.0, "a stroke has a positive width, got {}", stroke.width);
    let mut points = polyline.points.iter();
    let first = points.next().expect("a polyline has at least one point");
    if points.len() == 0 {
        return Ok(());
    }
    let mut path = PathBuilder::stroke(Pixels::from(stroke.width));
    path.move_to(placed(*first, origin));
    for next in points {
        path.line_to(placed(*next, origin));
    }
    window.paint_path(path.build()?, colour(stroke.colour));
    Ok(())
}

/// Paints a disc at each of `markers`' centres.
fn paint_markers(markers: &Markers, origin: Position<Pixels>, window: &mut Window) {
    let radius = markers.radius;
    assert!(radius > 0.0, "a marker has a positive radius, got {radius}");
    let side = 2.0 * radius;
    for centre in &markers.centres {
        let area = Rect {
            left: centre.left - radius,
            top: centre.top - radius,
            width: side,
            height: side,
        };
        window.paint_quad(quad(
            bounds(area, origin),
            Pixels::from(radius),
            colour(markers.fill),
            px(0.0),
            transparent_black(),
            BorderStyle::Solid,
        ));
    }
}

/// Paints `rectangle`: its fill over its area, then its outline centred on the area's edges.
fn paint_rectangle(rectangle: &Rectangle, origin: Position<Pixels>, window: &mut Window) {
    let area = rectangle.area;
    assert!(area.width >= 0.0, "a rectangle's width must not be negative, got {area:?}");
    assert!(area.height >= 0.0, "a rectangle's height must not be negative, got {area:?}");
    if let Some(fill) = rectangle.fill {
        window.paint_quad(gpui::fill(bounds(area, origin), colour(fill)));
    }
    if let Some(stroke) = rectangle.stroke {
        let half = stroke.width / 2.0;
        let outer = Rect {
            left: area.left - half,
            top: area.top - half,
            width: area.width + stroke.width,
            height: area.height + stroke.width,
        };
        window.paint_quad(quad(
            bounds(outer, origin),
            px(0.0),
            transparent_black(),
            Pixels::from(stroke.width),
            colour(stroke.colour),
            BorderStyle::Solid,
        ));
    }
}

/// Paints `text` on its baseline, where its anchor and its measured width put it.
fn paint_text(
    text: &Text,
    origin: Position<Pixels>,
    window: &mut Window,
    app: &mut App,
) -> Result<()> {
    let line = shape(window.text_system(), &text.content, &text.font, text.colour);
    let width = line.width();
    let before = match text.anchor {
        Anchor::Start => px(0.0),
        Anchor::Middle => width / 2.0,
        Anchor::End => width,
    };
    assert!(before <= width, "a text's position lies on the text");
    let baseline = placed(text.position, origin);
    let corner = point(baseline.x - before, baseline.y - line.ascent);
    // A line exactly as high as the font puts the baseline the ascent below the corner.
    let height = line.ascent + line.descent;
    line.paint(corner, height, TextAlign::Left, None, window, app)
}

/// `text`, one line, as `system` sets it in `family_and_size` and `ink`.
fn shape(system: &WindowTextSystem, text: &str, family_and_size: &Font, ink: Colour) -> ShapedLine {
    let Font { family, size: height } = family_and_size;
    assert!(*height > 0.0, "a font has a positive size, got {height}");
    assert!(!text.contains('\n'), "a scene's text is one line, got {text:?}");
    let run = TextRun {
        len: text.len(),
        font: font(family.clone()),
        color: colour(ink),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    system.shape_line(SharedString::from(text.to_owned()), Pixels::from(*height), &[run], None)
}

/// The window's position of `place`, a point of a scene whose top-left corner is at `origin`.
fn placed(place: Point, origin: Position<Pixels>) -> Position<Pixels> {
    assert!(place.left.is_finite(), "a point of a scene is finite: {place:?}");
    assert!(place.top.is_finite(), "a point of a scene is finite: {place:?}");
    point(origin.x + Pixels::from(place.left), origin.y + Pixels::from(place.top))
}

/// The window's bounds of `area`, a rectangle of a scene whose top-left corner is at `origin`.
fn bounds(area: Rect, origin: Position<Pixels>) -> Bounds<Pixels> {
    let corner = placed(Point { left: area.left, top: area.top }, origin);
    Bounds::new(corner, size(Pixels::from(area.width), Pixels::from(area.height)))
}

/// `ink` as gpui's opaque colour.
fn colour(ink: Colour) -> Hsla {
    rgb(u32::from_be_bytes([0, ink.red, ink.green, ink.blue])).into()
}

/// The tests that render; on macOS only the main thread renders, so they are not compiled there.
#[cfg(all(test, not(target_os = "macos")))]
mod tests {
    use gpui::{Context, IntoElement, ParentElement as _, Render, Styled as _, Window, div, rgb};
    use image::{Rgba, RgbaImage};
    use viewer_core::scene::{
        Anchor, Colour, Font, Item, Markers, MeasureText as _, Point, Polyline, Rect, Rectangle,
        Scene, Size, Stroke, Text,
    };

    use super::element;
    use crate::headless::{WindowSize, measurer, render};

    /// The window that the tests render in.
    const WINDOW: WindowSize = WindowSize { width: 200, height: 160 };

    /// A view of one scene on white.
    struct Bare {
        /// The scene.
        scene: Scene,
    }

    impl Render for Bare {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().bg(rgb(0x00FF_FFFF)).child(element(self.scene.clone()))
        }
    }

    /// A rendered scene.
    struct Painted {
        /// The window's pixels.
        image: RgbaImage,
        /// Device pixels per logical pixel.
        scale: u32,
    }

    impl Painted {
        /// `items` painted on white.
        fn new(items: Vec<Item>) -> Self {
            let (width, height) = (u32::from(WINDOW.width), u32::from(WINDOW.height));
            let size = Size { width: f64::from(width), height: f64::from(height) };
            let bare = Bare { scene: Scene { size, items: items.into() } };
            let image = render(bare, WINDOW).expect("it renders (see headless.rs's tests)").image;
            let mut scales = 1_u32..=4;
            let scale = scales.find(|scale| scale * width == image.width()).expect("whole");
            assert_eq!(image.height(), scale * height, "one scale for both sides");
            Self { image, scale }
        }

        /// The edges, left, top, right and bottom in device pixels, of the smallest box that
        /// holds every pixel of exactly the colour `ink`; `None` if there is no such pixel.
        fn edges(&self, ink: Colour) -> Option<[u32; 4]> {
            let sought = Rgba([ink.red, ink.green, ink.blue, u8::MAX]);
            let found = self.image.enumerate_pixels().filter(|&(_, _, pixel)| *pixel == sought);
            let boxes = found.map(|(column, row, _)| [column, row, column + 1, row + 1]);
            boxes.reduce(|[left, top, right, bottom], [column, row, column_end, row_end]| {
                [left.min(column), top.min(row), right.max(column_end), bottom.max(row_end)]
            })
        }

        /// Asserts that the pixels of `ink` reach exactly to `edges`, in logical pixels.
        fn assert_edges(&self, ink: Colour, edges: [u32; 4], what: &str) {
            let device = edges.map(|edge| edge * self.scale);
            assert_eq!(self.edges(ink), Some(device), "{what}, at scale {}", self.scale);
        }
    }

    /// A text in `ink` at `(left, top)`.
    fn label(content: &str, anchor: Anchor, (left, top): (f64, f64), ink: Colour) -> Item {
        Item::Text(Text {
            position: Point { left, top },
            anchor,
            content: content.to_owned(),
            font: Font { family: "DejaVu Sans".to_owned(), size: 20.0 },
            colour: ink,
        })
    }

    // Goal: every item of a scene is painted, in its colour and at its place: polylines through
    // all their points, labels, markers, and rectangles filled and outlined; and a later item
    // covers an earlier one. Method: give each item a colour of its own, and pin the edges of the
    // pixels of exactly that colour. The lines' edges lie on whole pixels, so that anti-aliasing
    // leaves them exact; a glyph's and a disc's do not, so those are bounded.
    #[test]
    fn a_painted_scene_draws_every_polyline_and_label() {
        let [red, blue, green, magenta, cyan, black, yellow] = [
            (255, 0, 0),
            (0, 0, 255),
            (0, 128, 0),
            (255, 0, 255),
            (0, 255, 255),
            (0, 0, 0),
            (255, 255, 0),
        ]
        .map(|(red, green, blue)| Colour { red, green, blue });
        let line = |points: &[(f64, f64)], colour| {
            let corners = points.iter().map(|&(left, top)| Point { left, top }).collect();
            let stroke = Stroke { colour, width: 4.0 };
            Item::Polyline(Polyline { points: corners, stroke })
        };
        let area = Rect { left: 120.0, top: 100.0, width: 40.0, height: 30.0 };
        let outline = Stroke { colour: black, width: 2.0 };
        let centres = Box::new([Point { left: 100.0, top: 60.0 }]);
        let painted = Painted::new(vec![
            line(&[(10.0, 10.0), (60.0, 10.0), (60.0, 40.0)], red),
            line(&[(80.0, 20.0), (180.0, 20.0)], blue),
            line(&[(5.0, 5.0)], black),
            label("run", Anchor::Start, (20.0, 80.0), green),
            Item::Markers(Markers { centres, radius: 6.0, fill: magenta }),
            line(&[(110.0, 115.0), (150.0, 115.0)], yellow),
            Item::Rectangle(Rectangle { area, fill: Some(cyan), stroke: Some(outline) }),
        ]);
        // The mitred corner at (60, 10) reaches (62, 8).
        painted.assert_edges(red, [10, 8, 62, 40], "the line of three points");
        painted.assert_edges(blue, [80, 18, 180, 22], "the line of two points");
        painted.assert_edges(yellow, [110, 113, 119, 117], "the line that the rectangle covers");
        painted.assert_edges(cyan, [121, 101, 159, 129], "the rectangle's fill");
        // The single point at (5, 5) draws nothing, or these would start there.
        painted.assert_edges(black, [119, 99, 161, 131], "the outline, centred on its edges");
        let scale = painted.scale;
        let [left, top, right, bottom] = painted.edges(green).expect("the label is drawn");
        assert!(left >= 20 * scale, "the label starts at its position, not at {left}");
        assert!(right < 60 * scale, "three letters of 20 pixels end before {right}");
        assert!(top >= 60 * scale, "the label is at most a font's size high, not from {top}");
        assert!(bottom.abs_diff(80 * scale) <= scale, "it stands on its baseline, not {bottom}");
        let disc = painted.edges(magenta).expect("the marker is drawn");
        assert_eq!((disc[0] + disc[2], disc[1] + disc[3]), (200 * scale, 120 * scale), "centred");
        let width = disc[2] - disc[0];
        assert!(width <= 12 * scale, "a disc of radius 6 is 12 pixels wide, not {width}");
        assert!(width >= 11 * scale, "a disc of radius 6 is 12 pixels wide, not {width}");
        let [corner, centre] = [(94, 54), (100, 60)]
            .map(|(column, row)| *painted.image.get_pixel(column * scale, row * scale));
        assert_ne!(corner, centre, "a disc does not fill its corners");
    }

    // Goal: a text is painted with the width that the measurer gives the layout, so that the
    // window and the SVG lay out alike: it starts at, is centred on or ends at its position by
    // its anchor. Method: paint a row of capitals, whose side bearings are a small part of the
    // width, with each anchor, and require that the ink lies within the measured width from the
    // anchor's start and fills most of it.
    #[test]
    fn text_is_laid_out_with_the_measured_width() {
        let ink = Colour { red: 0, green: 0, blue: 0 };
        let font = Font { family: "DejaVu Sans".to_owned(), size: 20.0 };
        let content = "HHHHH";
        let measure = measurer();
        let width = measure.width(content, &font);
        assert!(width > 50.0, "five capitals of 20 pixels are wider than {width}");
        assert!(width < 100.0, "five capitals of 20 pixels are narrower than {width}");
        let double = measure.width("HHHHHHHHHH", &font);
        assert!((double - 2.0 * width).abs() < 0.5, "ten are twice as wide: {double}");
        for (anchor, start) in [
            (Anchor::Start, 100.0),
            (Anchor::Middle, 100.0 - width / 2.0),
            (Anchor::End, 100.0 - width),
        ] {
            let painted = Painted::new(vec![label(content, anchor, (100.0, 80.0), ink)]);
            let [left, _, right, _] = painted.edges(ink).expect("the text is drawn");
            let [first, last] =
                [left, right].map(|edge| f64::from(edge) / f64::from(painted.scale));
            assert!(first >= start, "{anchor:?}: the ink starts at {first}, before {start}");
            assert!(last <= start + width, "{anchor:?}: the ink ends at {last}, past the width");
            assert!(last - first > 0.8 * width, "{anchor:?}: from {first} to {last} of {width}");
        }
    }
}
