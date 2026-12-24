//! The app's state written as JSON with a text snapshot (ADR-20261217-0004, point 7).
//!
//! The JSON holds the whole [`State`], so [`from_json`] restores it: of open runs it holds their
//! directories and the slider's position, and of an open scalars file its path and what is plotted
//! of it; of a comparison it holds what is compared, of a convergence its runs and what is plotted
//! of them, and of a space-time diagram its run and what is drawn of it. Reading it opens the runs
//! and the file again, but those of a comparison, a convergence or a diagram only when it is shown.
//! So it restores the same view only while the files are the same: a run's new output time can move
//! the later positions, and a scalars file may have grown. Where a path is relative, it does so
//! only from the same current directory.
//!
//! The text says what the window shows, one line for each item of the scene, in the order they are
//! drawn.

use std::fmt::Write as _;

use anyhow::{Context as _, Result, anyhow};
use task_model::json::{self, Value};
use viewer_core::scalars::{Against, Quantity};
use viewer_core::scene::{Anchor, Colour, Item, Point, Scene};

use crate::app::{State, ViewKind};
use crate::headless::WindowSize;
use crate::views::compare::Comparison;
use crate::views::convergence::Study;
use crate::views::profile::{Overlay, Profiles};
use crate::views::scalars::{OpenScalars, ScalarsChoice};
use crate::views::spacetime::Diagram;

/// `state` as one line of JSON.
///
/// It has a key `profile` only if runs are open, `scalars` only if a scalars file is, `compare`
/// only if something is compared, `convergence` only if its runs are named, and `spacetime` only if
/// its run is.
#[must_use]
pub fn to_json(state: &State) -> String {
    let view = json::quote(state.view.name());
    let WindowSize { width, height } = state.window;
    let profile = state.profile.as_ref().map_or_else(String::new, profile_json);
    let scalars = state.scalars.as_ref().map_or_else(String::new, scalars_json);
    let compare = state.compare.as_ref().map_or_else(String::new, compare_json);
    let convergence = state.convergence.as_ref().map_or_else(String::new, convergence_json);
    let spacetime = state.spacetime.as_ref().map_or_else(String::new, spacetime_json);
    let open = [profile, scalars, compare, convergence, spacetime].concat();
    let sides = format!(r#"{{"width": {width}, "height": {height}}}"#);
    let text = format!(r#"{{"view": {view}, "window": {sides}{open}}}"#) + "\n";
    assert_eq!(text.lines().count(), 1, "the state is one line: {text}");
    text
}

/// The key `profile` of the state's JSON, after a comma: what `profiles` shows, and the slider's
/// position.
fn profile_json(profiles: &Profiles) -> String {
    let Overlay { output, variable, runs } = profiles.overlay();
    assert!(!runs.is_empty(), "an open overlay has a run");
    let quoted: Vec<String> = runs.iter().map(|run| json::quote(run)).collect();
    format!(
        r#", "profile": {{"output": {}, "variable": {}, "runs": [{}], "position": {}}}"#,
        json::quote(output),
        json::quote(variable),
        quoted.join(", "),
        profiles.position()
    )
}

/// The key `scalars` of the state's JSON, after a comma: the file of `open` and what is plotted.
fn scalars_json(open: &OpenScalars) -> String {
    let ScalarsChoice { file, quantity, against } = open.choice();
    assert!(!file.is_empty(), "an open file has a path");
    format!(
        r#", "scalars": {{"file": {}, "quantity": {}, "against": {}}}"#,
        json::quote(file),
        json::quote(quantity.name()),
        json::quote(against.name())
    )
}

/// The key `compare` of the state's JSON, after a comma: what `comparison` compares, with `other`
/// `null` for the exact solution.
fn compare_json(comparison: &Comparison) -> String {
    let Comparison { output, number, variable, run, other } = comparison;
    let subtracted = other.as_ref().map_or_else(|| "null".to_owned(), |path| json::quote(path));
    let named = format!(r#""output": {}, "number": {number}"#, json::quote(output));
    let sides = format!(r#""run": {}, "other": {subtracted}"#, json::quote(run));
    assert!(!sides.contains('\n'), "a quoted path is one line");
    format!(r#", "compare": {{{named}, "variable": {}, {sides}}}"#, json::quote(variable))
}

/// The key `convergence` of the state's JSON, after a comma: the runs of `study` and what is
/// plotted of them.
fn convergence_json(study: &Study) -> String {
    let Study { output, number, variable, runs } = study;
    let quoted: Vec<String> = runs.iter().map(|run| json::quote(run)).collect();
    let listed = quoted.join(", ");
    assert!(!listed.contains('\n'), "quoted paths are one line");
    let named = format!(r#""output": {}, "number": {number}"#, json::quote(output));
    let shown = format!(r#"{named}, "variable": {}"#, json::quote(variable));
    format!(r#", "convergence": {{{shown}, "runs": [{listed}]}}"#)
}

/// The key `spacetime` of the state's JSON, after a comma: the run of `diagram` and what is drawn
/// of it.
fn spacetime_json(diagram: &Diagram) -> String {
    let Diagram { output, variable, run } = diagram;
    let text = format!(
        r#", "spacetime": {{"output": {}, "variable": {}, "run": {}}}"#,
        json::quote(output),
        json::quote(variable),
        json::quote(run)
    );
    assert!(!text.contains('\n'), "quoted names are one line");
    text
}

/// The state that `text`, as [`to_json`] writes it, holds, with its runs and its
/// scalars file opened.
///
/// # Errors
///
/// Text that is not JSON, a key that is missing or holds another kind of value, a name that no
/// view has, a side that is not a whole number from 0 to 65535, runs that [`Profiles::open`]
/// refuses, a position past the slider's last, or a scalars file that [`OpenScalars::open`]
/// refuses.
pub fn from_json(text: &str) -> Result<State> {
    let document = json::parse(text)
        .map_err(|error| anyhow!("the state's line {}: {}", error.line, error.message))?;
    let name = document.get("view").and_then(Value::as_str);
    let view = ViewKind::from_name(name.context("the state's `view` is not a string")?)?;
    let window = document.get("window").context("the state has no `window`")?;
    let window_size = WindowSize { width: side(window, "width")?, height: side(window, "height")? };
    let profile = document.get("profile").map(profiles).transpose()?;
    let scalars = document.get("scalars").map(open_scalars).transpose()?;
    let compare = document.get("compare").map(comparison).transpose()?;
    let convergence = document.get("convergence").map(study).transpose()?;
    let spacetime = document.get("spacetime").map(diagram).transpose()?;
    Ok(State { view, window: window_size, profile, scalars, compare, convergence, spacetime })
}

/// The open runs that `value`, the state's `profile`, describes.
fn profiles(value: &Value) -> Result<Profiles> {
    let text = |key: &str| {
        let found = value.get(key).and_then(Value::as_str);
        found.with_context(|| format!("the profile's `{key}` is not a string"))
    };
    let listed = value.get("runs").and_then(Value::as_array);
    let runs = listed
        .context("the profile's `runs` is not an array")?
        .iter()
        .map(|run| run.as_str().map(Box::from).context("a run of the profile is not a string"))
        .collect::<Result<Box<[Box<str>]>>>()?;
    let overlay =
        Overlay { output: text("output")?.into(), variable: text("variable")?.into(), runs };
    let Some(Value::Number(digits)) = value.get("position") else {
        return Err(anyhow!("the profile's `position` is not a number"));
    };
    let position =
        digits.parse().with_context(|| format!("the profile's `position` is {digits}"))?;
    Profiles::open(overlay)?.moved_to(position)
}

/// The open scalars that `value`, the state's `scalars`, describes.
fn open_scalars(value: &Value) -> Result<OpenScalars> {
    let text = |key: &str| {
        let found = value.get(key).and_then(Value::as_str);
        found.with_context(|| format!("the scalars' `{key}` is not a string"))
    };
    OpenScalars::open(ScalarsChoice {
        file: text("file")?.into(),
        quantity: Quantity::from_name(text("quantity")?)?,
        against: Against::from_name(text("against")?)?,
    })
}

/// The comparison that `value`, the state's `compare`, describes.
fn comparison(value: &Value) -> Result<Comparison> {
    let text = |key: &str| {
        let found = value.get(key).and_then(Value::as_str);
        found.with_context(|| format!("the comparison's `{key}` is not a string"))
    };
    let Some(Value::Number(digits)) = value.get("number") else {
        return Err(anyhow!("the comparison's `number` is not a number"));
    };
    let number =
        digits.parse().with_context(|| format!("the comparison's `number` is {digits}"))?;
    let other = match value.get("other") {
        Some(Value::Null) => None,
        _ => Some(text("other")?.into()),
    };
    Ok(Comparison {
        output: text("output")?.into(),
        number,
        variable: text("variable")?.into(),
        run: text("run")?.into(),
        other,
    })
}

/// The runs and what is plotted of them that `value`, the state's `convergence`, describes.
fn study(value: &Value) -> Result<Study> {
    let text = |key: &str| {
        let found = value.get(key).and_then(Value::as_str);
        found.with_context(|| format!("the convergence's `{key}` is not a string"))
    };
    let Some(Value::Number(digits)) = value.get("number") else {
        return Err(anyhow!("the convergence's `number` is not a number"));
    };
    let number =
        digits.parse().with_context(|| format!("the convergence's `number` is {digits}"))?;
    let listed = value.get("runs").and_then(Value::as_array);
    let runs = listed
        .context("the convergence's `runs` is not an array")?
        .iter()
        .map(|run| run.as_str().map(Box::from).context("a run of the convergence is not a string"))
        .collect::<Result<Box<[Box<str>]>>>()?;
    Ok(Study { output: text("output")?.into(), number, variable: text("variable")?.into(), runs })
}

/// The diagram that `value`, the state's `spacetime`, describes.
fn diagram(value: &Value) -> Result<Diagram> {
    let text = |key: &str| {
        let found = value.get(key).and_then(Value::as_str);
        found.with_context(|| format!("the space-time diagram's `{key}` is not a string"))
    };
    Ok(Diagram {
        output: text("output")?.into(),
        variable: text("variable")?.into(),
        run: text("run")?.into(),
    })
}

/// The side of the window that `window` holds under `key`.
fn side(window: &Value, key: &str) -> Result<u16> {
    let Some(Value::Number(digits)) = window.get(key) else {
        return Err(anyhow!("the window's `{key}` is not a number"));
    };
    digits.parse().with_context(|| format!("the window's `{key}` is {digits}"))
}

/// What `state` shows, as text: the view and the window, the slider's time if the view has one,
/// then `scene`, a line for each item.
///
/// Coordinates are in pixels from the scene's top-left corner, with one decimal.
#[must_use]
pub fn text(state: &State, scene: &Scene) -> String {
    let WindowSize { width, height } = state.window;
    let mut lines = format!("view {} in a window {width}x{height}\n", state.view.name());
    let shown = state.profile.as_ref().filter(|_| state.view == ViewKind::Profile);
    if let Some(profiles) = shown {
        writeln!(lines, "slider at {}", profiles.caption()).expect("a String takes any text");
    }
    let heading = lines.lines().count();
    for item in &scene.items {
        writeln!(lines, "{}", describe(item)).expect("a String takes any text");
    }
    let count = lines.lines().count();
    assert_eq!(count, scene.items.len() + heading, "a line for each item: {lines}");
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
        Item::Raster(raster) => {
            let area = raster.area;
            let corner = place(Point { left: area.left, top: area.top });
            let (columns, rows) = raster.pixels.dimensions();
            let size = format!("{:.1}x{:.1}", area.width, area.height);
            format!("raster of {columns}x{rows} values at {corner}, {size}")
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
    use std::sync::Arc;

    use image::RgbaImage;
    use viewer_core::scene::{
        Anchor, Colour, Font, Item, Markers, Point, Polyline, Raster, Rect, Rectangle, Scene, Size,
        Stroke, Text,
    };

    use super::{from_json, text, to_json};
    use crate::app::{Action, State, ViewKind};
    use crate::headless::WindowSize;
    use crate::views::compare::Comparison;
    use crate::views::convergence::Study;
    use crate::views::profile::testing::Scratch;
    use crate::views::scalars::testing::ScalarsFile;
    use crate::views::spacetime::Diagram;

    // Goal: the JSON holds the whole state: reading back what was written gives the same state,
    // for every view and for sizes whose width and height differ, so that swapped or dropped
    // keys fail; and the text is the documented one. A document that lacks a key, or holds
    // another kind of value, an unknown view or a side past 65535, is an error.
    #[test]
    fn the_state_round_trips_through_json() {
        for view in ViewKind::ALL {
            for (width, height) in [(640, 480), (1, u16::MAX)] {
                let window = WindowSize { width, height };
                let state = State { view, window, ..State::initial() };
                let json = to_json(&state);
                assert_eq!(from_json(&json).expect("its own JSON"), state, "{json}");
            }
        }
        let written = to_json(&State::initial());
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

    // Goal: the JSON also holds the open runs and the slider's position, so that reading it back
    // opens the same runs at the same time. A document whose runs, names or position are
    // missing or of another kind is an error, and so is a position past the last.
    #[test]
    fn open_runs_round_trip_through_json() {
        let scratch = Scratch::new("json");
        for (number, time) in [(0, 0.0), (1, 0.5)] {
            scratch.write("one", (number, time), &[1.0, 2.0]);
            scratch.write("two", (number, time), &[3.0, 4.0]);
        }
        let open = Action::Profile(scratch.overlay(&["one", "two"]));
        let opened = State::initial().after(&open).expect("both runs open");
        let state = opened.after(&Action::Time(1)).expect("the second time");
        let json = to_json(&state);
        assert_eq!(from_json(&json).expect("its own JSON"), state, "{json}");
        for (right, wrong) in [
            (r#""output": "field""#, r#""output": 1"#),
            (r#""variable": "u""#, r#""name": "u""#),
            (r#""runs": ["#, r#""runs": [1, "#),
            (r#""runs""#, r#""run""#),
            (r#""position": 1"#, r#""position": 2"#),
            (r#""position": 1"#, r#""position": "1""#),
            (r#""position""#, r#""place""#),
        ] {
            assert!(json.contains(right), "{json} has {right}");
            assert!(from_json(&json.replace(right, wrong)).is_err(), "{wrong} is refused");
        }
    }

    // Goal: the JSON also holds the open scalars file and what is plotted of it, so that reading
    // it back opens the same plot; a missing key or an unknown name is an error.
    #[test]
    fn open_scalars_round_trip_through_json() {
        let file = ScalarsFile::new("json-scalars", &["mass"]);
        let open = Action::Scalars(file.drift());
        let state = State::initial().after(&open).expect("the file opens");
        let json = to_json(&state);
        assert_eq!(from_json(&json).expect("its own JSON"), state, "{json}");
        for (right, wrong) in [
            (r#""file""#, r#""path""#),
            (r#""quantity": "drift""#, r#""quantity": "mass""#),
            (r#""against": "time""#, r#""against": 1"#),
        ] {
            assert!(json.contains(right), "{json} has {right}");
            assert!(from_json(&json.replace(right, wrong)).is_err(), "{wrong} is refused");
        }
    }

    // Goal: the JSON also holds what is compared, with another run or with the exact solution, so
    // that reading it back compares the same; a missing key or another kind of value is an error.
    #[test]
    fn a_comparison_round_trips_through_json() {
        for other in [Some("runs/two".into()), None] {
            let comparison = Comparison {
                output: "field".into(),
                number: 3,
                variable: "u".into(),
                run: "runs/one".into(),
                other,
            };
            let open = Action::Compare(comparison);
            let state = State::initial().after(&open).expect("a comparison");
            let json = to_json(&state);
            assert_eq!(from_json(&json).expect("its own JSON"), state, "{json}");
            for (right, wrong) in [
                (r#""output": "field""#, r#""output": 1"#),
                (r#""number": 3"#, r#""number": "3""#),
                (r#""number": 3"#, r#""number": -3"#),
                (r#""variable""#, r#""name""#),
                (r#""run""#, r#""runs""#),
                (r#""other""#, r#""against""#),
            ] {
                assert!(json.contains(right), "{json} has {right}");
                assert!(from_json(&json.replace(right, wrong)).is_err(), "{wrong} is refused");
            }
        }
    }

    // Goal: the JSON also holds the runs of a convergence and what is plotted of them, so that
    // reading it back plots the same; a missing key or another kind of value is an error.
    #[test]
    fn a_convergence_round_trips_through_json() {
        let study = Study {
            output: "field".into(),
            number: 3,
            variable: "u".into(),
            runs: Box::new(["runs/coarse".into(), "runs/fine".into()]),
        };
        let state = State::initial().after(&Action::Convergence(study)).expect("a convergence");
        let json = to_json(&state);
        assert_eq!(from_json(&json).expect("its own JSON"), state, "{json}");
        for (right, wrong) in [
            (r#""output": "field""#, r#""output": 1"#),
            (r#""number": 3"#, r#""number": "3""#),
            (r#""number": 3"#, r#""number": -3"#),
            (r#""variable""#, r#""name""#),
            (r#""runs": ["#, r#""runs": [1, "#),
            (r#""runs""#, r#""run""#),
        ] {
            assert!(json.contains(right), "{json} has {right}");
            assert!(from_json(&json.replace(right, wrong)).is_err(), "{wrong} is refused");
        }
    }

    // Goal: the JSON also holds the run of a space-time diagram and what is drawn of it, so that
    // reading it back draws the same; a missing key or another kind of value is an error.
    #[test]
    fn a_space_time_diagram_round_trips_through_json() {
        let diagram =
            Diagram { output: "field".into(), variable: "u".into(), run: "runs/one".into() };
        let state = State::initial().after(&Action::SpaceTime(diagram)).expect("a diagram");
        let json = to_json(&state);
        assert_eq!(from_json(&json).expect("its own JSON"), state, "{json}");
        for (right, wrong) in [
            (r#""output": "field""#, r#""output": 1"#),
            (r#""variable""#, r#""name""#),
            (r#""run""#, r#""runs""#),
        ] {
            assert!(json.contains(right), "{json} has {right}");
            assert!(from_json(&json.replace(right, wrong)).is_err(), "{wrong} is refused");
        }
    }

    // Goal: the text snapshot says what every kind of item is and what it says, in the order
    // drawn, and where it lies, but for markers, of which it gives the number. Method: a scene with
    // one of each kind but a raster, which has a test of its own, against the text written out.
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
        assert_eq!(text(&State::initial(), &scene), expected, "a line for each item");
    }

    // Goal: the text snapshot describes a raster in one line: its size in values, not in pixels of
    // the scene, and its place. Method: a scene with one raster of unequal sides, against the text
    // written out.
    #[test]
    fn a_raster_is_described_by_its_size_and_place() {
        let area = Rect { left: 5.0, top: 6.25, width: 90.0, height: 40.5 };
        let raster = Raster { area, pixels: Arc::new(RgbaImage::new(3, 2)) };
        let items = Box::new([Item::Raster(raster)]);
        let scene = Scene { size: Size { width: 640.0, height: 452.0 }, items };
        let expected = "view test in a window 640x480\n\
                        raster of 3x2 values at 5.0,6.2, 90.0x40.5\n";
        assert_eq!(text(&State::initial(), &scene), expected, "one line for the raster");
    }
}
