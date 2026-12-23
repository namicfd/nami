//! What the app shows, for a reader who cannot see it: its state as JSON, and a text snapshot of
//! the visible elements (ADR-20261201-2115, point 5).
//!
//! The state's JSON is the board's, as `taskui state` prints it, with one more key, `view`. So
//! [`from_json`] reads both: a board without a view is shown as the app starts.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::str::FromStr;

use anyhow::{Context as _, Result, anyhow};
use task_model::json::{self, Value};

use crate::app::{Pan, State, View};
use crate::model::{self, list_json, object_json, string, strings};
use crate::scene::{Area, Element, Kind, Scene};

/// `state` as one line of JSON.
#[must_use]
pub fn to_json(state: &State) -> String {
    let View { selected, pan, zoom, folded } = state.view();
    let names: Vec<String> = folded.iter().cloned().collect();
    let distance = [("left", pan.left.to_string()), ("top", pan.top.to_string())];
    let view = object_json(&[
        ("selected", selected.as_deref().map_or_else(|| "null".to_owned(), json::quote)),
        ("pan", object_json(&distance)),
        ("zoom", zoom.to_string()),
        ("folded", list_json(&names)),
    ]);
    let plans = model::plans_json(state.board());
    let text = object_json(&[("plans", plans), ("view", view)]) + "\n";
    assert_eq!(text.lines().count(), 1, "the state is one line");
    text
}

/// The state that `text` holds, as [`to_json`] or [`model::to_json`] writes it.
///
/// # Errors
///
/// As [`model::from_json`], when a key of the view is missing or holds another kind of value, or
/// as [`State::new`].
pub fn from_json(text: &str) -> Result<State> {
    let board = model::from_json(text)?;
    let document = json::parse(text)
        .map_err(|error| anyhow!("the state's line {}: {}", error.line, error.message))?;
    let view = document.get("view").map(view_from).transpose().context("the state's `view`")?;
    State::new(board, view.unwrap_or_else(View::initial))
}

/// The view that `value` describes.
fn view_from(value: &Value) -> Result<View> {
    Ok(View {
        selected: match value.get("selected") {
            Some(Value::Null) => None,
            _ => Some(string(value, "selected")?),
        },
        pan: pan_from(value.get("pan").context("there is no `pan`")?)?,
        zoom: integer(value, "zoom")?,
        folded: strings(value, "folded")?.into_iter().collect::<BTreeSet<String>>(),
    })
}

/// The distance that `value` holds under `left` and `top`.
///
/// # Errors
///
/// When either is missing or no integer.
pub(crate) fn pan_from(value: &Value) -> Result<Pan> {
    Ok(Pan { left: integer(value, "left")?, top: integer(value, "top")? })
}

/// The integer that `value` holds under `key`.
///
/// # Errors
///
/// When it is missing, no number, or no integer that the type holds.
pub(crate) fn integer<Integer: FromStr>(value: &Value, key: &str) -> Result<Integer> {
    let Some(Value::Number(digits)) = value.get(key) else {
        return Err(anyhow!("`{key}` is not a number"));
    };
    digits.parse().map_err(|_| anyhow!("`{key}` is {digits}, which is no integer in its range"))
}

/// `scene` as text, one line per visible element with its kind, ID, text and place.
///
/// A line is such as `card a-held "claimed 5 hours ago" at 16,108 260x48`. The line of the selected
/// card ends in ` selected`. Places are in logical pixels, of which each is two by two pixels of
/// the PNG.
#[must_use]
pub fn text(scene: &Scene) -> String {
    let mut lines = String::new();
    for element in &scene.elements {
        writeln!(lines, "{}", describe(element)).expect("a String takes any text");
    }
    assert_eq!(lines.lines().count(), scene.elements.len(), "a line for each element: {lines}");
    lines
}

/// `element` as one line of text.
fn describe(element: &Element) -> String {
    let (kind, mark) = match &element.kind {
        Kind::Lane => ("lane", ""),
        Kind::Card { selected: false, .. } => ("card", ""),
        Kind::Card { selected: true, .. } => ("card", " selected"),
    };
    let Area { left, top, width, height } = element.area;
    // An ID comes from a file, and one that holds a line break must not start a line.
    let name = element.identifier.escape_debug();
    format!("{kind} {name} {:?} at {left},{top} {width}x{height}{mark}", element.text)
}

#[cfg(test)]
mod tests {
    use super::{from_json, text, to_json};
    use crate::app::testing::state;
    use crate::app::{Action, Pan, State, WINDOW};
    use crate::model;

    /// The state after `actions`.
    fn after(actions: &[Action]) -> State {
        let run = |shown: State, action: &Action| shown.after(action).expect("a valid action");
        actions.iter().fold(state(), run)
    }

    // Goal: the snapshot has one line for each element that the window shows, a card with its
    // task's ID, its state and its place, and none for a card outside the window or in a folded
    // lane. Method: the lines written out by hand for the whole board, then for a view that
    // cuts the first card, folds the second lane and selects a card.
    #[test]
    fn the_text_snapshot_names_every_visible_card() {
        let whole = "lane alpha \"alpha\" at 16,16 260x28\n\
                     card a-done \"done\" at 16,52 260x48\n\
                     card a-held \"claimed 5 hours ago\" at 16,108 260x48\n\
                     card a-wait \"blocked\" at 16,164 260x48\n\
                     lane beta \"beta\" at 292,16 260x28\n\
                     card b-ready \"ready\" at 292,52 260x48\n";
        assert_eq!(text(&state().scene(WINDOW)), whole, "the whole board");
        let changed = after(&[
            Action::Select("a-held".to_owned()),
            Action::ToggleLane("beta".to_owned()),
            Action::Pan(Pan { left: 0, top: -40 }),
        ]);
        let cut = "lane alpha \"alpha\" at 16,-24 260x28\n\
                   card a-done \"done\" at 16,12 260x48\n\
                   card a-held \"claimed 5 hours ago\" at 16,68 260x48 selected\n\
                   card a-wait \"blocked\" at 16,124 260x48\n\
                   lane beta \"beta: 1 folded\" at 292,-24 260x28\n";
        assert_eq!(text(&changed.scene(WINDOW)), cut, "one card selected, one lane folded");
        let away = changed.after(&Action::Pan(Pan { left: 0, top: -80 })).expect("a pan");
        let rest = "card a-held \"claimed 5 hours ago\" at 16,-12 260x48 selected\n\
                    card a-wait \"blocked\" at 16,44 260x48\n";
        assert_eq!(text(&away.scene(WINDOW)), rest, "the cards above the window are gone");
    }

    // Goal: the JSON holds the whole state, so that `taskui shot` renders any step of a script
    // again, and the JSON of `taskui state`, which has no view, reads as the app's first state.
    #[test]
    fn the_state_round_trips_with_its_view() {
        let changed = after(&[
            Action::Select("a-held".to_owned()),
            Action::ToggleLane("beta".to_owned()),
            Action::Pan(Pan { left: 7, top: -40 }),
            Action::Zoom(150),
        ]);
        for shown in [state(), changed] {
            let json = to_json(&shown);
            assert_eq!(from_json(&json).expect("its own JSON"), shown, "{json}");
        }
        let bare = model::to_json(state().board());
        assert!(!bare.contains("view"), "the board's JSON has no view: {bare}");
        assert_eq!(from_json(&bare).expect("a board"), state(), "the first state");
    }

    // Goal: a view that lacks a key, holds another kind of value or does not fit the board is an
    // error that says which. Method: spoil the JSON of a state.
    #[test]
    fn a_spoiled_view_is_refused() {
        let json = to_json(&after(&[Action::Select("a-held".to_owned())]));
        for (from, into, expected) in [
            ("\"selected\": \"a-held\", ", "", "`selected` is not a string"),
            ("\"selected\": \"a-held\"", "\"selected\": \"x\"", "the board has no task `x`"),
            ("\"pan\"", "\"pin\"", "there is no `pan`"),
            ("\"left\": 0", "\"left\": \"0\"", "`left` is not a number"),
            ("\"top\": 0", "\"top\": 0.5", "`top` is 0.5, which is no integer in its range"),
            ("\"zoom\": 100", "\"zoom\": 70000", "`zoom` is 70000"),
            ("\"zoom\": 100", "\"zoom\": 10", "a zoom is from 25 to 400 percent, not 10"),
            ("\"folded\": []", "\"folded\": [1]", "`folded` holds more than strings"),
            ("\"folded\": []", "\"folded\": [\"x\"]", "the board has no plan `x`"),
        ] {
            assert!(json.contains(from), "the state's JSON holds {from}");
            let error = from_json(&json.replacen(from, into, 1)).expect_err("it is spoiled");
            assert!(format!("{error:#}").contains(expected), "{from}: {error:#}");
        }
    }
}
