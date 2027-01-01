//! Scripts of actions, which drive the app without a window on a screen (ADR-20261201-2115,
//! point 5).
//!
//! A script is a JSON array of one object per action, whose `action` names it:
//!
//! - `select`, with the ID of a task as `task`, and `deselect`;
//! - `pan`, which moves the board `left` pixels to the right and `top` pixels down;
//! - `zoom`, with the zoom to set as `percent`;
//! - `zoom-at`, which also keeps in its place what lies `left` pixels right and `top` pixels down
//!   from the window's corner;
//! - `scroll-details`, which scrolls the selected task's details down by `lines`, or up;
//! - `theme`, with `dark` or `light` as `theme`;
//! - `toggle-lane`, with the name of a plan as `plan`, which folds its lane or unfolds it. An
//!   active and a completed plan of one name fold together;
//! - `show`, with `now` or `everything` as `scope`;
//! - `search`, with the text to search for as `text`, and `end-search`;
//! - `toggle-critical-path`, which highlights the critical path, or no longer;
//! - `refresh`, which reads the plans and claims, or the file that the state came from, again.

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use task_model::json::{self, Value};

use crate::app::{Action, State};
use crate::model::string;
use crate::snapshot::{integer, pan_from, point_from, scope_from, theme_from};

/// The actions' forms, for the message that refuses another.
const FORMS: &str = "{\"action\": \"select\", \"task\": \"<id>\"}, \
                     {\"action\": \"deselect\"}, \
                     {\"action\": \"pan\", \"left\": <pixels>, \"top\": <pixels>}, \
                     {\"action\": \"zoom\", \"percent\": <percent>}, \
                     {\"action\": \"zoom-at\", \"percent\": <percent>, \"left\": <pixels>, \
                     \"top\": <pixels>}, \
                     {\"action\": \"scroll-details\", \"lines\": <lines>}, \
                     {\"action\": \"theme\", \"theme\": \"dark\" or \"light\"}, \
                     {\"action\": \"toggle-lane\", \"plan\": \"<name>\"}, \
                     {\"action\": \"show\", \"scope\": \"now\" or \"everything\"}, \
                     {\"action\": \"search\", \"text\": \"<text>\"}, \
                     {\"action\": \"end-search\"}, \
                     {\"action\": \"toggle-critical-path\"}, \
                     {\"action\": \"refresh\"}";

/// The actions of `script`, in order.
///
/// # Errors
///
/// Text that is no JSON array, an empty one, or an element that is no action, named by its
/// place, counted from one, with what is wrong in it.
pub fn parse(script: &str) -> Result<Vec<Action>> {
    let document = json::parse(script)
        .map_err(|error| anyhow!("the script's line {}: {}", error.line, error.message))?;
    let steps = document.as_array().context("the script is not a JSON array of actions")?;
    ensure!(!steps.is_empty(), "the script holds no action; the actions are: {FORMS}");
    let numbered = steps.iter().zip(1_u32..);
    let actions: Vec<Action> = numbered
        .map(|(step, place)| action(step).with_context(|| format!("step {place} of the script")))
        .collect::<Result<_>>()?;
    assert_eq!(actions.len(), steps.len(), "an action for each step");
    Ok(actions)
}

/// The action that `value` describes.
///
/// # Errors
///
/// When it describes none; the message says why, and lists the actions' forms if it names none.
fn action(value: &Value) -> Result<Action> {
    let Some(name) = value.get("action").and_then(Value::as_str) else {
        bail!("it has no `action` that is a string; the actions are: {FORMS}");
    };
    match name {
        "select" => Ok(Action::Select(string(value, "task")?)),
        "deselect" => Ok(Action::Deselect),
        "pan" => Ok(Action::Pan(pan_from(value)?)),
        "zoom" => Ok(Action::Zoom(integer(value, "percent")?)),
        "zoom-at" => {
            let percent = integer(value, "percent")?;
            Ok(Action::ZoomAt { percent, place: point_from(value)? })
        }
        "scroll-details" => Ok(Action::ScrollDetails(integer(value, "lines")?)),
        "theme" => Ok(Action::SetTheme(theme_from(value)?)),
        "toggle-lane" => Ok(Action::ToggleLane(string(value, "plan")?)),
        "show" => Ok(Action::Show(scope_from(value)?)),
        "search" => Ok(Action::Search(Some(string(value, "text")?))),
        "end-search" => Ok(Action::Search(None)),
        "toggle-critical-path" => Ok(Action::ToggleCriticalPath),
        "refresh" => Ok(Action::Refresh),
        _ => bail!("unknown action {name:?}; the actions are: {FORMS}"),
    }
}

/// Runs `actions` in order from the state `start`, and calls `after` with each action's place,
/// counted from one, and the state it leads to, before the next action runs. Returns the last
/// state.
///
/// # Errors
///
/// As [`run_with`], and a refresh, for which a state alone has nothing to read.
pub fn run<After>(start: State, actions: &[Action], after: After) -> Result<State>
where
    After: FnMut(u32, &State) -> Result<()>,
{
    run_with(start, actions, State::after, after)
}

/// Runs `actions` as [`run`] does, where `step` gives the state after an action, as
/// [`crate::live::step`] does for one that can refresh.
///
/// # Errors
///
/// An action that `step` refuses, named by its place, or an error of `after`. The actions before
/// it have run.
pub fn run_with<Step, After>(
    start: State,
    actions: &[Action],
    step: Step,
    mut after: After,
) -> Result<State>
where
    Step: Fn(&State, &Action) -> Result<State>,
    After: FnMut(u32, &State) -> Result<()>,
{
    let mut state = start;
    for (action, place) in actions.iter().zip(1_u32..) {
        let name = || format!("step {place} of the script, {action:?}");
        state = step(&state, action).with_context(name)?;
        after(place, &state).with_context(name)?;
    }
    Ok(state)
}

#[cfg(test)]
mod tests {
    use anyhow::bail;

    use super::{FORMS, parse, run};
    use crate::app::testing::state;
    use crate::app::{Action, Pan, Point, Scope, State, Theme};

    /// A script of actions in an order that matters: the zoom and the selection are set twice, and
    /// a lane folded and unfolded.
    const SCRIPT: &str = r#"[
        {"action": "select", "task": "a-held"},
        {"action": "zoom", "percent": 50},
        {"action": "pan", "left": -40, "top": 12},
        {"action": "toggle-lane", "plan": "beta"},
        {"action": "zoom", "percent": 200},
        {"action": "toggle-lane", "plan": "beta"},
        {"action": "select", "task": "b-ready"},
        {"action": "deselect"}
    ]"#;

    // Goal: a script's objects become its actions in their order, and running them applies each
    // to the state that the one before left, and hands over the state after it before the next
    // one runs. Method: the actions of a script that changes each, and what is selected, the
    // zoom and the number of folded lanes after each, written out by hand.
    #[test]
    fn a_script_runs_its_actions_in_order() {
        let actions = parse(SCRIPT).expect("a valid script");
        let expected = [
            Action::Select("a-held".to_owned()),
            Action::Zoom(50),
            Action::Pan(Pan { left: -40, top: 12 }),
            Action::ToggleLane("beta".to_owned()),
            Action::Zoom(200),
            Action::ToggleLane("beta".to_owned()),
            Action::Select("b-ready".to_owned()),
            Action::Deselect,
        ];
        assert_eq!(actions, expected, "every action, in order");
        let mut seen = Vec::new();
        let last = run(state(), &actions, |place, shown: &State| {
            let view = shown.view();
            seen.push((place, view.selected.clone(), view.zoom, view.folded.len()));
            Ok(())
        });
        let held = || Some("a-held".to_owned());
        let steps = [
            (1, held(), 100, 0),
            (2, held(), 50, 0),
            (3, held(), 50, 0),
            (4, held(), 50, 1),
            (5, held(), 200, 1),
            (6, held(), 200, 0),
            (7, Some("b-ready".to_owned()), 200, 0),
            (8, None, 200, 0),
        ];
        assert_eq!(seen, steps, "the state after each action");
        let view = last.expect("the script runs").view().clone();
        assert_eq!(view.pan, Pan { left: -40, top: 12 }, "the pan stays");
    }

    // Goal: an action of no known name is refused with its place and every action's form, so
    // that an agent can correct its script. So are a step without a name and an empty script,
    // and a known action with a wrong or missing key says which key.
    #[test]
    fn an_unknown_action_names_the_known_ones() {
        let refusal = |script: &str| format!("{:#}", parse(script).expect_err(script));
        let unknown = r#"[{"action": "deselect"}, {"action": "fly"}]"#;
        let expected =
            format!("step 2 of the script: unknown action \"fly\"; the actions are: {FORMS}");
        assert_eq!(refusal(unknown), expected, "an unknown action");
        for name in ["select", "deselect", "pan", "zoom", "toggle-lane"] {
            let form = format!("{{\"action\": \"{name}\"");
            assert!(refusal(unknown).contains(&form), "the message names {name}");
        }
        for script in ["[]", "[{}]", "[1]", r#"[{"action": 1}]"#] {
            assert!(refusal(script).ends_with(FORMS), "{script}: {}", refusal(script));
        }
        for (script, wrong) in [
            (r#"[{"action": "select"}]"#, "`task` is not a string"),
            (r#"[{"action": "toggle-lane", "plan": 1}]"#, "`plan` is not a string"),
            (r#"[{"action": "pan", "left": 1}]"#, "`top` is not a number"),
            (r#"[{"action": "zoom", "percent": 1.5}]"#, "`percent` is 1.5, which is no integer"),
            ("{}", "not a JSON array"),
            ("[", "the script's line 1"),
        ] {
            assert!(refusal(script).contains(wrong), "{script}: {}", refusal(script));
        }
    }

    // Goal: a script stops at the first action that the state refuses, or whose step cannot be
    // written, with an error that names its place, and the steps before it have been handed over.
    #[test]
    fn a_failing_step_ends_the_script() {
        let actions = [Action::Zoom(50), Action::Select("x".to_owned()), Action::Deselect];
        let mut places = Vec::new();
        let refused = run(state(), &actions, |place, _: &State| {
            places.push(place);
            Ok(())
        });
        let message = format!("{:#}", refused.expect_err("there is no task x"));
        assert!(message.starts_with("step 2 of the script"), "{message}");
        assert!(message.ends_with("the board has no task `x`"), "{message}");
        assert_eq!(places, [1], "the step before it");
        let unwritten = run(state(), &actions, |_, _: &State| bail!("the disk is full"));
        let reason = format!("{:#}", unwritten.expect_err("no step can be written"));
        assert!(reason.starts_with("step 1 of the script"), "{reason}");
        assert!(reason.ends_with("the disk is full"), "{reason}");
    }

    // Goal: the zoom around a point, the details' scroll and the theme parse from their objects,
    // and the message for an unknown action names them. A theme of another name is refused with
    // the names of the themes.
    #[test]
    fn the_boards_actions_parse() {
        let script = r#"[
            {"action": "zoom-at", "percent": 80, "left": 300, "top": -2},
            {"action": "scroll-details", "lines": -3},
            {"action": "theme", "theme": "light"},
            {"action": "theme", "theme": "dark"}
        ]"#;
        let expected = [
            Action::ZoomAt { percent: 80, place: Point { left: 300, top: -2 } },
            Action::ScrollDetails(-3),
            Action::SetTheme(Theme::Light),
            Action::SetTheme(Theme::Dark),
        ];
        assert_eq!(parse(script).expect("a valid script"), expected, "every action, in order");
        for name in ["zoom-at", "scroll-details", "theme"] {
            assert!(FORMS.contains(&format!("{{\"action\": \"{name}\"")), "the forms name {name}");
        }
        let blue = parse(r#"[{"action": "theme", "theme": "blue"}]"#).expect_err("no theme");
        let expected_message =
            "step 1 of the script: `theme` is \"blue\"; the themes are: dark, light";
        assert_eq!(format!("{blue:#}"), expected_message);
    }

    // Goal: the actions of the live board parse from their objects, and the message for an unknown
    // action names them. A scope of another name is refused with the names of the scopes.
    #[test]
    fn the_live_actions_parse() {
        let script = r#"[
            {"action": "show", "scope": "everything"},
            {"action": "show", "scope": "now"},
            {"action": "search", "text": "rust"},
            {"action": "end-search"},
            {"action": "toggle-critical-path"},
            {"action": "refresh"}
        ]"#;
        let expected = [
            Action::Show(Scope::Everything),
            Action::Show(Scope::Now),
            Action::Search(Some("rust".to_owned())),
            Action::Search(None),
            Action::ToggleCriticalPath,
            Action::Refresh,
        ];
        assert_eq!(parse(script).expect("a valid script"), expected, "every action, in order");
        for name in ["show", "search", "end-search", "toggle-critical-path", "refresh"] {
            assert!(FORMS.contains(&format!("{{\"action\": \"{name}\"")), "the forms name {name}");
        }
        let soon = parse(r#"[{"action": "show", "scope": "soon"}]"#).expect_err("no scope");
        let message = "step 1 of the script: `scope` is \"soon\"; the scopes are: now, everything";
        assert_eq!(format!("{soon:#}"), message);
    }

    // Goal: an action whose key is missing is an error that names the key, and no panic, for each
    // action that reads one and that the tests above leave out.
    #[test]
    fn a_missing_key_is_named() {
        for (step, wrong) in [
            (r#"{"action": "zoom-at", "left": 1, "top": 1}"#, "`percent` is not a number"),
            (r#"{"action": "zoom-at", "percent": 80, "left": 1}"#, "`top` is not a number"),
            (r#"{"action": "scroll-details"}"#, "`lines` is not a number"),
            (r#"{"action": "search"}"#, "`text` is not a string"),
        ] {
            let error = parse(&format!("[{step}]")).expect_err(step);
            assert_eq!(format!("{error:#}"), format!("step 1 of the script: {wrong}"), "{step}");
        }
    }
}
