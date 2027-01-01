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

use crate::app::{Pan, Point, Rest, Scope, State, Theme, View};
use crate::model::{self, list_json, object_json, string, strings};
use crate::scene::{Area, Element, Emphasis, Kind, Scene};

/// `state` as one line of JSON.
#[must_use]
pub fn to_json(state: &State) -> String {
    let View {
        selected,
        pan,
        rest,
        zoom,
        scroll,
        theme,
        folded,
        scope,
        query,
        critical,
        changed,
        problem,
    } = state.view();
    let names = |set: &BTreeSet<String>| list_json(&set.iter().cloned().collect::<Vec<String>>());
    let optional =
        |text: &Option<String>| text.as_deref().map_or_else(|| "null".to_owned(), json::quote);
    let distance = [("left", pan.left.to_string()), ("top", pan.top.to_string())];
    let part = [("left", rest.left.to_string()), ("top", rest.top.to_string())];
    let view = object_json(&[
        ("selected", optional(selected)),
        ("pan", object_json(&distance)),
        ("rest", object_json(&part)),
        ("zoom", zoom.to_string()),
        ("scroll", scroll.to_string()),
        ("theme", json::quote(theme.name())),
        ("folded", names(folded)),
        ("scope", json::quote(scope.name())),
        ("query", optional(query)),
        ("critical_path", critical.to_string()),
        ("changed", names(changed)),
        ("problem", optional(problem)),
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
/// As [`model::from_json`], when the view lacks `selected`, `pan`, `zoom` or `folded`, when a key
/// holds another kind of value, or as [`State::new`].
pub fn from_json(text: &str) -> Result<State> {
    let board = model::from_json(text)?;
    // #[gamma::skip(try.propagate_to_unwrap, reason = "model::from_json has just parsed it")]
    let document = json::parse(text)
        .map_err(|error| anyhow!("the state's line {}: {}", error.line, error.message))?;
    let view = document.get("view").map(view_from).transpose().context("the state's `view`")?;
    State::new(board, view.unwrap_or_else(View::initial))
}

/// The view that `value` describes. One without `rest`, `scroll` or `theme` has the first
/// view's. One without `scope` shows every task, as each view did before there were scopes; without
/// the other later keys there is no search and nothing changed.
fn view_from(value: &Value) -> Result<View> {
    let first = View::initial();
    Ok(View {
        selected: match value.get("selected") {
            Some(Value::Null) => None,
            _ => Some(string(value, "selected")?),
        },
        pan: pan_from(value.get("pan").context("there is no `pan`")?)?,
        rest: match value.get("rest") {
            None => first.rest,
            Some(part) => Rest { left: integer(part, "left")?, top: integer(part, "top")? },
        },
        zoom: integer(value, "zoom")?,
        scroll: match value.get("scroll") {
            None => first.scroll,
            Some(_) => integer(value, "scroll")?,
        },
        theme: match value.get("theme") {
            None => first.theme,
            Some(_) => theme_from(value)?,
        },
        folded: strings(value, "folded")?.into_iter().collect::<BTreeSet<String>>(),
        scope: match value.get("scope") {
            None => Scope::Everything,
            Some(_) => scope_from(value)?,
        },
        query: optional_string(value, "query")?,
        critical: match value.get("critical_path") {
            None => first.critical,
            Some(shown) => shown.as_bool().context("`critical_path` is not a boolean")?,
        },
        changed: match value.get("changed") {
            None => first.changed,
            Some(_) => strings(value, "changed")?.into_iter().collect(),
        },
        problem: optional_string(value, "problem")?,
    })
}

/// The string that `value` holds under `key`; `None` if it is null or missing.
fn optional_string(value: &Value, key: &str) -> Result<Option<String>> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => string(value, key).map(Some),
    }
}

/// The scope that `value` names under `scope`.
///
/// # Errors
///
/// When it is missing, no string or no scope's name; the message says the names.
pub(crate) fn scope_from(value: &Value) -> Result<Scope> {
    let name = string(value, "scope")?;
    let known = Scope::ALL.into_iter().find(|scope| scope.name() == name);
    known.with_context(|| format!("`scope` is {name:?}; the scopes are: now, everything"))
}

/// The theme that `value` names under `theme`.
///
/// # Errors
///
/// When it is missing, no string or no theme's name; the message says the names.
pub(crate) fn theme_from(value: &Value) -> Result<Theme> {
    let name = string(value, "theme")?;
    let known = Theme::ALL.into_iter().find(|theme| theme.name() == name);
    known.with_context(|| format!("`theme` is {name:?}; the themes are: dark, light"))
}

/// The point that `value` holds under `left` and `top`.
///
/// # Errors
///
/// As [`pan_from`].
pub(crate) fn point_from(value: &Value) -> Result<Point> {
    let Pan { left, top } = pan_from(value)?;
    Ok(Point { left, top })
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
/// Such a line is `card a-held "claimed 5 hours ago" at 16,108 260x48`. The line of the selected
/// card ends in ` selected`, that of a card or an edge outside what is highlighted in ` dimmed`,
/// and that of a changed task's card in ` changed`, in this order. An edge is named
/// `<dependency>-><dependent>` and has no text; the status line is named `status`; the details are
/// named after their task, and their text is every line from the first one that the panel shows,
/// with those below its end. Places are in logical pixels, of which each is two by two pixels of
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
    let plain = (false, Emphasis::Plain, false);
    let (kind, (selected, emphasis, changed)) = match &element.kind {
        Kind::Lane => ("lane", plain),
        Kind::Card { selected, emphasis, changed, .. } => {
            ("card", (*selected, *emphasis, *changed))
        }
        Kind::Edge { emphasis, .. } => ("edge", (false, *emphasis, false)),
        Kind::Status => ("status", plain),
        Kind::Details(_) => ("details", plain),
    };
    let marks =
        [(selected, " selected"), (emphasis == Emphasis::Dimmed, " dimmed"), (changed, " changed")];
    let mark: String = marks.into_iter().filter(|(set, _)| *set).map(|(_, word)| word).collect();
    let Area { left, top, width, height } = element.area;
    // An ID comes from a file, and one that holds a line break must not start a line.
    let name = element.identifier.escape_debug();
    format!("{kind} {name} {:?} at {left},{top} {width}x{height}{mark}", element.text)
}

#[cfg(test)]
mod tests {
    use task_model::json;

    use super::{from_json, point_from, text, to_json};
    use crate::app::testing::state;
    use crate::app::{Action, Pan, Point, Rest, Scope, State, Theme, View, WINDOW};
    use crate::model;

    /// The state after `actions`.
    fn after(actions: &[Action]) -> State {
        let run = |shown: State, action: &Action| shown.after(action).expect("a valid action");
        actions.iter().fold(state(), run)
    }

    // Goal: the snapshot has one line for each element that the window shows, a card with its
    // task's ID, its state and its place, and none for a card outside the window or in a folded
    // lane. Method: the lines written out by hand for the whole board, then for a view that
    // cuts the headings, folds the second lane and selects a card, and for one that cuts that card.
    #[test]
    fn the_text_snapshot_names_every_visible_card() {
        let whole = "edge a-done->a-held \"\" at 44,100 1x9\n\
                     edge a-held->a-wait \"\" at 44,156 1x9\n\
                     lane alpha \"alpha\" at 16,16 260x28\n\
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
        let details = "details a-held \"a-held\\nThe task a-held\\nclaimed 5 hours ago\\n\
                   held by ada\\nsession s-1\\nsince 2026-12-22T10:00:00Z\\nbranch tip \
                   ffffffffffffffffffffffffffffffffffffffff\\nin plan alpha\\nDepends on\\n\
                   a-done\" at 900,0 380x800\n";
        let cut = "edge a-done->a-held \"\" at 44,60 1x9\n\
                   edge a-held->a-wait \"\" at 44,116 1x9\n\
                   lane alpha \"alpha\" at 16,-24 260x28\n\
                   card a-done \"done\" at 16,12 260x48\n\
                   card a-held \"claimed 5 hours ago\" at 16,68 260x48 selected\n\
                   card a-wait \"blocked\" at 16,124 260x48\n\
                   lane beta \"beta: 1 folded\" at 292,-24 260x28\n";
        assert_eq!(
            text(&changed.scene(WINDOW)),
            format!("{cut}{details}"),
            "one card selected, one lane folded"
        );
        let away = changed.after(&Action::Pan(Pan { left: 0, top: -80 })).expect("a pan");
        let rest = "edge a-held->a-wait \"\" at 44,36 1x9\n\
                    card a-held \"claimed 5 hours ago\" at 16,-12 260x48 selected\n\
                    card a-wait \"blocked\" at 16,44 260x48\n";
        assert_eq!(
            text(&away.scene(WINDOW)),
            format!("{rest}{details}"),
            "the cards above the window are gone"
        );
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
        let first = State::new(state().board().clone(), View::initial()).expect("a valid state");
        assert_eq!(from_json(&bare).expect("a board"), first, "the first state");
    }

    // Goal: a view that lacks a key that it needs, holds another kind of value or does not fit the
    // board is an error that says which. Method: spoil the JSON of a state.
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

    // Goal: what rounding the pan cut off is in the state's JSON, so that a zoom goes on from a
    // file as it would have without one, and a view without it has none.
    #[test]
    fn the_rest_of_the_pan_round_trips() {
        let place = Point { left: 13, top: -13 };
        let changed = after(&[Action::ZoomAt { percent: 104, place }]);
        let json = to_json(&changed);
        // The corner lies 0.52 pixels to the left, which is 0.48 right of a whole pixel.
        let rest = "\"rest\": {\"left\": 31457, \"top\": -31457}, ";
        assert!(json.contains(rest), "{json}");
        assert_eq!(from_json(&json).expect("its own JSON"), changed, "{json}");
        let bare = from_json(&json.replace(rest, "")).expect("a state");
        assert_eq!(bare.view().rest, Rest { left: 0, top: 0 }, "the first view's");
        let error = from_json(&json.replace("31457", "40000")).expect_err("over half a pixel");
        assert!(format!("{error:#}").contains("no integer in its range"), "{error:#}");
    }

    // Goal: the scroll and the theme are in the state's JSON, a view without them has the first
    // view's, and another value is refused.
    #[test]
    fn the_scroll_and_the_theme_round_trip() {
        let changed = after(&[
            Action::Select("a-held".to_owned()),
            Action::ScrollDetails(2),
            Action::SetTheme(Theme::Light),
        ]);
        let json = to_json(&changed);
        assert_eq!(from_json(&json).expect("its own JSON"), changed, "{json}");
        let (scroll, theme) = ("\"scroll\": 2, ", "\"theme\": \"light\", ");
        assert!(json.contains(&format!("{scroll}{theme}")), "{json}");
        let bare = from_json(&json.replace(scroll, "").replace(theme, "")).expect("a state");
        assert_eq!((bare.view().scroll, bare.view().theme), (0, Theme::Dark), "the first view's");
        for (from, into, expected) in [
            (scroll, "\"scroll\": 10, ", "the details scroll by at most 9 lines, not 10"),
            (scroll, "\"scroll\": -1, ", "`scroll` is -1, which is no integer in its range"),
            (theme, "\"theme\": \"blue\", ", "`theme` is \"blue\"; the themes are: dark, light"),
        ] {
            let error = from_json(&json.replacen(from, into, 1)).expect_err("it is spoiled");
            assert!(format!("{error:#}").ends_with(expected), "{error:#}");
        }
    }

    // Goal: the scope, the search, the critical path, the changed tasks and a failed refresh are in
    // the state's JSON. A view without them, as older ones are, shows every task, and another value
    // is refused.
    #[test]
    fn the_live_parts_of_a_view_round_trip() {
        let mut plans = state().board().plans().to_vec();
        plans[1].tasks[0].title.push('!');
        let board = model::Board::new(plans).expect("a valid board");
        let changed = after(&[
            Action::Show(Scope::Now),
            Action::Search(Some("a \"b\"".to_owned())),
            Action::ToggleCriticalPath,
        ]);
        let failed = changed.refreshed(board).expect("valid").not_refreshed("no\nway".to_owned());
        let json = to_json(&failed);
        assert_eq!(from_json(&json).expect("its own JSON"), failed, "{json}");
        let live = ", \"scope\": \"now\", \"query\": \"a \\\"b\\\"\", \"critical_path\": true, \
                    \"changed\": [\"b-ready\"], \"problem\": \"no\\nway\"";
        assert!(json.contains(live), "{json}");
        let old = from_json(&json.replace(live, "")).expect("an older state");
        assert_eq!(old.view(), state().view(), "every task, and nothing else");
        for (from, into, expected) in [
            ("\"now\"", "\"soon\"", "`scope` is \"soon\"; the scopes are: now, everything"),
            ("\"critical_path\": true", "\"critical_path\": 1", "`critical_path` is not a boolean"),
            ("[\"b-ready\"]", "[\"x\"]", "the board has no task `x`"),
            ("\"no\\nway\"", "1", "`problem` is not a string"),
        ] {
            assert!(json.contains(from), "the state's JSON holds {from}");
            let error = from_json(&json.replacen(from, into, 1)).expect_err("it is spoiled");
            assert!(format!("{error:#}").ends_with(expected), "{error:#}");
        }
    }

    // Goal: the state is a whole line, and its pan names the distance to the right first.
    #[test]
    fn the_state_is_one_whole_line() {
        let json = to_json(&after(&[Action::Pan(Pan { left: 7, top: -40 })]));
        assert!(json.contains("\"pan\": {\"left\": 7, \"top\": -40}, "), "{json}");
        assert!(json.ends_with("}\n"), "{json}");
    }

    // Goal: a text that is no JSON is an error and not a panic, and so is a part of a view of
    // another kind, whose error says that it is about the view.
    #[test]
    fn another_kind_of_value_is_an_error() {
        let error = from_json("{").expect_err("no JSON").to_string();
        assert!(error.starts_with("the board's line 1: "), "{error}");
        let json = to_json(&state());
        for (from, into, expected) in [
            ("\"top\": 0}, \"zoom\"", "\"top\": []}, \"zoom\"", "`top` is not a number"),
            ("\"query\": null", "\"query\": 1", "`query` is not a string"),
            ("\"changed\": []", "\"changed\": [1]", "`changed` holds more than strings"),
            ("\"scope\": \"everything\"", "\"scope\": 1", "`scope` is not a string"),
            ("\"theme\": \"dark\"", "\"theme\": 1", "`theme` is not a string"),
        ] {
            assert!(json.contains(from), "the state's JSON holds {from}");
            let spoiled = from_json(&json.replacen(from, into, 1)).expect_err("it is spoiled");
            assert_eq!(format!("{spoiled:#}"), format!("the state's `view`: {expected}"), "{from}");
        }
        let point = json::parse("{\"left\": 1}").expect("valid JSON");
        let missing = point_from(&point).expect_err("half a point").to_string();
        assert_eq!(missing, "`top` is not a number", "a point");
    }
}
