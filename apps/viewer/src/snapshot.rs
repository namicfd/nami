//! The app's state written as JSON with a text snapshot (ADR-20261217-0004, point 7).
//!
//! The JSON holds the whole [`State`], so [`from_json`] restores it. The text says what the
//! window shows, one line for each item of the scene, in the order they are drawn.

use std::fmt::Write as _;

use anyhow::{Context as _, Result, anyhow};
use task_model::json::{self, Value};
use viewer_core::scene::{Anchor, Colour, Item, Point, Scene};

use crate::app::{State, ViewKind};
use crate::headless::WindowSize;

/// `state` as one line of JSON.
#[must_use]
pub fn to_json(state: State) -> String {
    let view = json::quote(state.view.name());
    let WindowSize { width, height } = state.window;
    let text =
        format!(r#"{{"view": {view}, "window": {{"width": {width}, "height": {height}}}}}"#) + "\n";
    assert_eq!(text.lines().count(), 1, "the state is one line: {text}");
    text
}

/// The state that `text`, as [`to_json`] writes it, holds.
///
/// # Errors
///
/// Text that is not JSON, a key that is missing or holds another kind of value, a name that no
/// view has, or a side that is not a whole number from 0 to 65535.
pub fn from_json(text: &str) -> Result<State> {
    let document = json::parse(text)
        .map_err(|error| anyhow!("the state's line {}: {}", error.line, error.message))?;
    let name = document.get("view").and_then(Value::as_str);
    let view = ViewKind::from_name(name.context("the state's `view` is not a string")?)?;
    let window = document.get("window").context("the state has no `window`")?;
    let window_size = WindowSize { width: side(window, "width")?, height: side(window, "height")? };
    Ok(State { view, window: window_size })
}

/// The side of the window that `window` holds under `key`.
fn side(window: &Value, key: &str) -> Result<u16> {
    let Some(Value::Number(digits)) = window.get(key) else {
        return Err(anyhow!("the window's `{key}` is not a number"));
    };
    digits.parse().with_context(|| format!("the window's `{key}` is {digits}"))
}

/// What `state` shows, as text: the view and the window, then `scene`, a line for each item.
/// Coordinates are in pixels from the scene's top-left corner, with one decimal.
#[must_use]
pub fn text(state: State, scene: &Scene) -> String {
    let WindowSize { width, height } = state.window;
    let mut lines = format!("view {} in a window {width}x{height}\n", state.view.name());
    for item in &scene.items {
        writeln!(lines, "{}", describe(item)).expect("a String takes any text");
    }
    assert_eq!(lines.lines().count(), scene.items.len() + 1, "a line for each item: {lines}");
    lines
}

/// `item` as one line of text.
fn describe(item: &Item) -> String {
    match item {
        Item::Polyline(line) => {
            let first = line.points.first().expect("a polyline has at least one point");
            let last = line.points.last().expect("a polyline has at least one point");
            let count = line.points.len();
            let ends = format!("from {} to {}", place(*first), place(*last));
            format!("polyline {} of {count} points {ends}", hex(line.stroke.colour))
        }
        Item::Markers(markers) => {
            format!("markers {} at {} centres", hex(markers.fill), markers.centres.len())
        }
        Item::Rectangle(rectangle) => {
            let area = rectangle.area;
            let corner = place(Point { left: area.left, top: area.top });
            let fill = rectangle.fill.map_or_else(|| "unfilled".to_owned(), hex);
            format!("rectangle {fill} at {corner}, {:.1}x{:.1}", area.width, area.height)
        }
        Item::Text(text) => {
            let anchor = match text.anchor {
                Anchor::Start => "starts",
                Anchor::Middle => "is centred",
                Anchor::End => "ends",
            };
            format!("text {:?} {anchor} at {}", text.content, place(text.position))
        }
    }
}

/// `point` as `left,top`, each with one decimal.
fn place(point: Point) -> String {
    assert!(point.left.is_finite(), "a point of a scene is finite: {point:?}");
    assert!(point.top.is_finite(), "a point of a scene is finite: {point:?}");
    format!("{:.1},{:.1}", point.left, point.top)
}

/// `colour` as `#rrggbb`.
fn hex(colour: Colour) -> String {
    format!("#{:02x}{:02x}{:02x}", colour.red, colour.green, colour.blue)
}

#[cfg(test)]
mod tests {
    use viewer_core::scene::{
        Anchor, Colour, Font, Item, Markers, Point, Polyline, Rect, Rectangle, Scene, Size, Stroke,
        Text,
    };

    use super::{from_json, text, to_json};
    use crate::app::{State, ViewKind};
    use crate::headless::WindowSize;

    // Goal: the JSON holds the whole state: reading back what was written gives the same state,
    // for every view and for sizes whose width and height differ, so that swapped or dropped
    // keys fail; and the text is the documented one. A document that lacks a key, or holds
    // another kind of value, an unknown view or a side past 65535, is an error.
    #[test]
    fn the_state_round_trips_through_json() {
        for view in ViewKind::ALL {
            for (width, height) in [(640, 480), (1, u16::MAX)] {
                let state = State { view, window: WindowSize { width, height } };
                let json = to_json(state);
                assert_eq!(from_json(&json).expect("its own JSON"), state, "{json}");
            }
        }
        let written = to_json(State::initial());
        let expected = "{\"view\": \"test\", \"window\": {\"width\": 640, \"height\": 480}}\n";
        assert_eq!(written, expected, "the initial state");
        for wrong in [
            "",
            r#"{"window": {"width": 1, "height": 1}}"#,
            r#"{"view": "nothing", "window": {"width": 1, "height": 1}}"#,
            r#"{"view": "test"}"#,
            r#"{"view": "test", "window": {"width": 1}}"#,
            r#"{"view": "test", "window": {"width": "1", "height": 1}}"#,
            r#"{"view": "test", "window": {"width": 1, "height": 65536}}"#,
        ] {
            assert!(from_json(wrong).is_err(), "{wrong} is no state");
        }
    }

    // Goal: the text snapshot says what every kind of item is and what it says, in the order
    // drawn, and where it lies, but for markers, of which it gives the number. Method: a scene with
    // one of each kind, against the text written out.
    #[test]
    fn the_text_has_a_line_for_each_item() {
        let red = Colour { red: 255, green: 0, blue: 10 };
        let stroke = Stroke { colour: red, width: 1.0 };
        let (start, end) = (Point { left: 1.0, top: 2.0 }, Point { left: 30.25, top: 4.0 });
        let area = Rect { left: 5.0, top: 6.0, width: 7.0, height: 8.0 };
        let label = Text {
            position: end,
            anchor: Anchor::Middle,
            content: "u \"mean\"".to_owned(),
            font: Font { family: "DejaVu Sans".to_owned(), size: 12.0 },
            colour: red,
        };
        let items = Box::new([
            Item::Polyline(Polyline { points: Box::new([start, start, end]), stroke }),
            Item::Markers(Markers { centres: Box::new([start, end]), radius: 2.0, fill: red }),
            Item::Rectangle(Rectangle { area, fill: None, stroke: Some(stroke) }),
            Item::Rectangle(Rectangle { area, fill: Some(red), stroke: None }),
            Item::Text(label),
        ]);
        let scene = Scene { size: Size { width: 640.0, height: 452.0 }, items };
        let expected = "view test in a window 640x480\n\
                        polyline #ff000a of 3 points from 1.0,2.0 to 30.2,4.0\n\
                        markers #ff000a at 2 centres\n\
                        rectangle unfilled at 5.0,6.0, 7.0x8.0\n\
                        rectangle #ff000a at 5.0,6.0, 7.0x8.0\n\
                        text \"u \\\"mean\\\"\" is centred at 30.2,4.0\n";
        assert_eq!(text(State::initial(), &scene), expected, "a line for each item");
    }
}
