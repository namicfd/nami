//! Scripts of actions that the app runs, headlessly for agents and tests
//! (ADR-20261217-0004, point 7), or before it opens a window.
//!
//! A script is text with one action a line, its words separated by spaces. Empty lines, and
//! lines that start with `#`, are skipped. The actions are:
//!
//! - `view <name>`: shows the view of that name;
//! - `resize <width> <height>`: gives the window that size, in logical pixels;
//! - `profile <output> <variable> <run>...`: opens the runs in those directories, and shows the
//!   variable's profiles in that output of each, at the first of their times. A relative path is
//!   taken from the directory the app was started in, and holds no spaces;
//! - `time <position>`: moves the time slider to that position, from 0;
//! - `scalars <quantity> <step|time> <file>`: reads that scalars file, such as
//!   `<run>/<name>.jsonl`, and plots the quantity, `drift` (of the totals), `time_step` or
//!   `activations`, against the step or the time. The path is as a run's;
//! - `compare <output> <number> <variable> <run> [<other run>]`: shows the difference of the
//!   variable, in the output time of that number, from the other run at the same time, or without
//!   one from the run's exact solution, with its norms. The paths are as a run's;
//! - `convergence <output> <number> <variable> <run>...`: shows the errors of the runs, which are
//!   of one problem at two resolutions or more, against their cell counts, with the fitted orders.
//!   Each run is compared with its exact solution, at the time of the first run's output of that
//!   number. The paths are as a run's;
//!
//!   A run has an exact solution if it is one of the solver's example `advection`, or a shock tube
//!   of its example `euler` until the first wave reaches a boundary; [`viewer_core::producer`]
//!   holds the limits, and a run outside them is refused with the one that it breaks;
//! - `spacetime <output> <variable> <run>`: shows the variable of a 1D run at every time of that
//!   output, a row of colours for each. The path is as a run's;
//! - `export <file>`: writes the current scene as SVG. The path holds no spaces, and a relative one
//!   is taken from the output directory of `viewer run`, or from the directory that `viewer open`
//!   was started in.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail, ensure};
use viewer_core::scalars::{Against, Quantity};
use viewer_core::scene::MeasureText;

use crate::app::{Action, State, ViewKind};
use crate::headless::WindowSize;
use crate::views::compare::Comparison;
use crate::views::convergence::Study;
use crate::views::profile::Overlay;
use crate::views::scalars::ScalarsChoice;
use crate::views::spacetime::Diagram;
use crate::{export, snapshot};

/// The actions' forms, for the message that refuses another.
const FORMS: &str = "view <name>, resize <width> <height>, \
                     profile <output> <variable> <run>..., time <position>, \
                     scalars <quantity> <step|time> <file>, \
                     compare <output> <number> <variable> <run> [<other run>], \
                     convergence <output> <number> <variable> <run>..., \
                     spacetime <output> <variable> <run>, export <file>";

/// One action of a script, done.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    /// The action.
    pub action: Action,
    /// The state after it.
    pub state: State,
    /// The text snapshot of what that state shows.
    pub text: String,
}

/// The actions of the script in the file `path`, in order.
///
/// # Errors
///
/// A file that cannot be read, or text that [`parse`] refuses.
pub fn read(path: &Path) -> Result<Vec<Action>> {
    let text = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    parse(&text)
}

/// The actions of `script`, in order.
///
/// # Errors
///
/// A line that is no action, named by its number with what is wrong in it, or a script that
/// holds no action.
pub fn parse(script: &str) -> Result<Vec<Action>> {
    let mut actions = Vec::new();
    for (line, number) in script.lines().zip(1_u32..) {
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.first().is_none_or(|word| word.starts_with('#')) {
            continue;
        }
        actions.push(action(&words).with_context(|| format!("line {number} of the script"))?);
    }
    ensure!(!actions.is_empty(), "the script holds no action; the actions are: {FORMS}");
    assert!(actions.len() <= script.lines().count(), "at most one action a line");
    Ok(actions)
}

/// The action that `words`, a line's, spell.
///
/// # Errors
///
/// They spell none; the message says why, or lists the actions' forms.
fn action(words: &[&str]) -> Result<Action> {
    assert!(!words.is_empty(), "a line without words is skipped");
    match words {
        ["view", name] => Ok(Action::View(ViewKind::from_name(name)?)),
        ["resize", width, height] => {
            let window = WindowSize { width: pixels(width)?, height: pixels(height)? };
            Ok(Action::Resize(window))
        }
        ["profile", output, variable, runs @ ..] if !runs.is_empty() => {
            Ok(Action::Profile(Overlay {
                output: (*output).into(),
                variable: (*variable).into(),
                runs: runs.iter().map(|&run| run.into()).collect(),
            }))
        }
        ["time", position] => Ok(Action::Time(
            position
                .parse()
                .with_context(|| format!("{position:?} is not a position of the slider"))?,
        )),
        ["scalars", quantity, against, file] => Ok(Action::Scalars(ScalarsChoice {
            file: (*file).into(),
            quantity: Quantity::from_name(quantity)?,
            against: Against::from_name(against)?,
        })),
        ["compare", output, number, variable, run, other @ ..] if other.len() <= 1 => {
            Ok(Action::Compare(Comparison {
                output: (*output).into(),
                number: output_number(number)?,
                variable: (*variable).into(),
                run: (*run).into(),
                // #[gamma::skip(iter.first_to_last, reason = "there is at most one other run")]
                other: other.first().map(|&directory| directory.into()),
            }))
        }
        ["convergence", output, number, variable, runs @ ..] if !runs.is_empty() => {
            Ok(Action::Convergence(Study {
                output: (*output).into(),
                number: output_number(number)?,
                variable: (*variable).into(),
                runs: runs.iter().map(|&run| run.into()).collect(),
            }))
        }
        ["spacetime", output, variable, run] => Ok(Action::SpaceTime(Diagram {
            output: (*output).into(),
            variable: (*variable).into(),
            run: (*run).into(),
        })),
        ["export", file] => Ok(Action::Export(PathBuf::from(file))),
        _ => bail!("unknown action {:?}; the actions are: {FORMS}", words.join(" ")),
    }
}

/// The number of an output time that `word` writes.
fn output_number(word: &str) -> Result<u32> {
    assert!(!word.is_empty(), "a line's words are not empty");
    word.parse().with_context(|| format!("{word:?} is not an output time's number"))
}

/// The length that `word` writes, a whole number of pixels, at least one.
fn pixels(word: &str) -> Result<u16> {
    let length: u16 =
        word.parse().with_context(|| format!("{word:?} is not a length from 1 to 65535"))?;
    ensure!(length > 0, "a window's side is at least one pixel, not {length}");
    Ok(length)
}

/// Runs `actions` in order from the state `start`, and returns each with the state after it and
/// that state's text snapshot. An export's relative path is taken from `directory`, and text is
/// measured by `measure`.
///
/// # Errors
///
/// An action that the state refuses, such as a run that cannot be opened, an export that cannot
/// be written, or a state that shows no scene, such as one whose window is too small. The
/// actions before it have run.
pub fn run<M: MeasureText>(
    start: State,
    actions: &[Action],
    directory: &Path,
    measure: &M,
) -> Result<Vec<Step>> {
    let mut state = start;
    let mut steps = Vec::new();
    for action in actions {
        state = state.after(action).with_context(|| format!("cannot do {action:?}"))?;
        if let Action::Export(file) = action {
            export::write(&state, &directory.join(file), measure)?;
        }
        let scene = state.scene(measure).with_context(|| format!("after {action:?}"))?;
        let text = snapshot::text(&state, &scene);
        steps.push(Step { action: action.clone(), state: state.clone(), text });
    }
    assert_eq!(steps.len(), actions.len(), "a step for each action");
    Ok(steps)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{parse, run};
    use crate::app::testing::Monospace;
    use crate::app::{Action, State, ViewKind};
    use crate::headless::WindowSize;
    use crate::views::compare::Comparison;
    use crate::views::convergence::testing::{study, write_pulses};
    use crate::views::profile::testing::Scratch;
    use crate::views::scalars::testing::ScalarsFile;
    use crate::views::spacetime::Diagram;

    // Goal: a script's lines become its actions in their order, comments and empty lines
    // skipped, and running them applies each to the state that the one before left, so that
    // each step holds the state and the text after its own action. Method: resize twice with a
    // view between, so that running in another order gives other states; an export's place in
    // the order is `export`'s test.
    #[test]
    fn a_script_runs_its_actions_in_order() {
        let small = WindowSize { width: 300, height: 200 };
        let large = WindowSize { width: 800, height: 600 };
        let text = "# Two sizes.\nresize 300 200\n\n  view test\nresize 800 600\n";
        let actions = parse(text).expect("three actions");
        let view = Action::View(ViewKind::Test);
        assert_eq!(actions, [Action::Resize(small), view, Action::Resize(large)], "in order");
        let steps = run(State::initial(), &actions, Path::new("unused"), &Monospace)
            .expect("the script runs");
        let done: Vec<Action> = steps.iter().map(|step| step.action.clone()).collect();
        assert_eq!(done, actions, "a step for each action");
        let windows: Vec<WindowSize> = steps.iter().map(|step| step.state.window).collect();
        assert_eq!(windows, [small, small, large], "the state after each action");
        for (step, size) in steps.iter().zip(["300x200", "300x200", "800x600"]) {
            let heading = format!("view test in a window {size}\n");
            assert!(step.text.starts_with(&heading), "{size}: {}", step.text);
        }
        let export = parse("export a/b.svg").expect("an export");
        assert_eq!(export, [Action::Export(PathBuf::from("a/b.svg"))], "a path as written");
    }

    // Goal: a line that is no action is refused with its number and every action's form, so
    // that an agent can correct its script; a known action with the wrong number of words
    // and a script without actions are refused with those forms. A view or a size that is none is
    // refused too.
    #[test]
    fn an_unknown_action_names_the_known_ones() {
        let forms = "view <name>, resize <width> <height>, \
                     profile <output> <variable> <run>..., time <position>, \
                     scalars <quantity> <step|time> <file>, \
                     compare <output> <number> <variable> <run> [<other run>], \
                     convergence <output> <number> <variable> <run>..., \
                     spacetime <output> <variable> <run>, export <file>";
        let refusal = |script: &str| format!("{:#}", parse(script).expect_err(script));
        assert_eq!(
            refusal("view test\n\nzoom 2"),
            format!("line 3 of the script: unknown action \"zoom 2\"; the actions are: {forms}"),
            "an unknown action"
        );
        for script in ["view", "resize 300", "resize 1 2 3", "export", "export a b", "# none"] {
            assert!(refusal(script).ends_with(forms), "{script}: {}", refusal(script));
        }
        assert!(
            refusal("view nothing").ends_with(
                "the views are: profile, test, scalars, compare, convergence, spacetime"
            ),
            "an unknown view"
        );
        for script in ["resize 0 10", "resize 10 0", "resize -1 10", "resize 10 65536"] {
            assert!(refusal(script).starts_with("line 1 of the script"), "{script}");
        }
    }

    // Goal: a script opens runs and moves the slider, and each step's text gives the slider's
    // time; the forms with a word missing or a position that is none are refused, and so is a
    // time before any run is open.
    #[test]
    fn a_script_opens_runs_and_moves_the_slider() {
        let scratch = Scratch::new("script");
        for (number, time) in [(0, 0.0), (1, 0.5)] {
            scratch.write("one", (number, time), &[1.0, 2.0]);
            scratch.write("two", (number, time), &[3.0, 4.0]);
        }
        let text = format!("profile field u {} {}\ntime 1", scratch.run("one"), scratch.run("two"));
        let actions = parse(&text).expect("two actions");
        let overlay = scratch.overlay(&["one", "two"]);
        assert_eq!(actions, [Action::Profile(overlay), Action::Time(1)], "as written");
        let steps = run(State::initial(), &actions, Path::new("unused"), &Monospace)
            .expect("the script runs");
        for (step, caption) in steps.iter().zip(["t = 0.0 (1 of 2)", "t = 0.5 (2 of 2)"]) {
            let heading = format!("view profile in a window 640x480\nslider at {caption}\n");
            assert!(step.text.starts_with(&heading), "{caption}: {}", step.text);
        }
        for script in ["profile", "profile field u", "time", "time 1 2", "time -1", "time x"] {
            assert!(parse(script).is_err(), "{script} is refused");
        }
        for script in ["time 0", "view profile"] {
            let alone = parse(script).expect("an action");
            let error = run(State::initial(), &alone, Path::new("unused"), &Monospace)
                .expect_err("no run is open");
            assert!(format!("{error:#}").contains("no run is open"), "{script}: {error:#}");
        }
    }

    // Goal: a script opens a scalars file, and the text shows its series; a form with a word
    // missing or a name that is none is refused, and so are the view without an open file and a
    // file that is missing.
    #[test]
    fn a_script_opens_a_scalars_file() {
        let file = ScalarsFile::new("script-scalars", &["mass"]);
        let choice = file.drift();
        let actions = parse(&format!("scalars drift time {}", choice.file)).expect("an action");
        assert_eq!(actions, [Action::Scalars(choice)], "as written");
        let steps = run(State::initial(), &actions, Path::new("unused"), &Monospace)
            .expect("the script runs");
        let text = &steps[0].text;
        assert!(text.starts_with("view scalars in a window 640x480\n"), "{text}");
        assert!(text.contains("text \"mass\""), "its legend entry: {text}");
        for script in ["scalars", "scalars drift time", "scalars mass time f", "scalars drift x f"]
        {
            assert!(parse(script).is_err(), "{script} is refused");
        }
        for (script, reason) in [
            ("view scalars", "no scalars file is open"),
            ("scalars drift time missing.jsonl", "read missing.jsonl"),
        ] {
            let alone = parse(script).expect("an action");
            let error = run(State::initial(), &alone, Path::new("unused"), &Monospace)
                .expect_err("nothing to show");
            assert!(format!("{error:#}").contains(reason), "{script}: {error:#}");
        }
    }

    // Goal: a script compares a run with another or with its exact solution, and the text shows the
    // norms; a form with a word missing or too many, or a number that is none, is refused, and a
    // comparison that cannot be made ends the script with the reason.
    #[test]
    fn a_script_compares_two_runs() {
        let scratch = Scratch::new("script-compare");
        scratch.write("one", (3, 0.5), &[4.0, 1.0, 2.0, -3.0]);
        scratch.write("two", (0, 0.5), &[1.0, 5.0, 2.0, -3.0]);
        let alone = format!("compare field 3 u {}", scratch.run("one"));
        let text = format!("{alone} {}", scratch.run("two"));
        let comparison = Comparison {
            output: "field".into(),
            number: 3,
            variable: "u".into(),
            run: scratch.run("one"),
            other: Some(scratch.run("two")),
        };
        let actions = parse(&text).expect("an action");
        assert_eq!(actions, [Action::Compare(comparison.clone())], "as written");
        let steps = run(State::initial(), &actions, Path::new("unused"), &Monospace)
            .expect("the script runs");
        let shown = &steps[0].text;
        assert!(shown.starts_with("view compare in a window 640x480\n"), "{shown}");
        assert!(shown.contains("L1 = 1.750e0, L2 = 2.500e0, L∞ = 4.000e0"), "{shown}");
        let exact = parse(&alone).expect("an action");
        assert_eq!(exact, [Action::Compare(Comparison { other: None, ..comparison })], "exact");
        let error = run(State::initial(), &exact, Path::new("unused"), &Monospace)
            .expect_err("no producer covers the run");
        assert!(format!("{error:#}").contains("no exact solution"), "{error:#}");
        for script in ["compare", "compare field 3 u", "compare field x u a", "compare f 0 u a b c"]
        {
            assert!(parse(script).is_err(), "{script} is refused");
        }
    }

    // Goal: a script names the runs of a convergence, and the text shows the fitted orders; a form
    // with a word missing or a number that is none is refused, and one run alone ends the script
    // with the reason.
    #[test]
    fn a_script_shows_a_convergence() {
        let scratch = Scratch::new("script-convergence");
        write_pulses(&scratch, &[8, 16]);
        let text = format!("convergence field 0 u {} {}", scratch.run("8"), scratch.run("16"));
        let study = study(&scratch, &["8", "16"]);
        let actions = parse(&text).expect("an action");
        assert_eq!(actions, [Action::Convergence(study)], "as written");
        let steps = run(State::initial(), &actions, Path::new("unused"), &Monospace)
            .expect("the script runs");
        let shown = &steps[0].text;
        assert!(shown.starts_with("view convergence in a window 640x480\n"), "{shown}");
        assert!(shown.contains("L∞, order 1.000"), "{shown}");
        let alone = parse(&format!("convergence field 0 u {}", scratch.run("8"))).expect("one");
        let error = run(State::initial(), &alone, Path::new("unused"), &Monospace)
            .expect_err("one resolution has no order");
        assert!(format!("{error:#}").contains("at least 2 resolutions"), "{error:#}");
        for script in ["convergence", "convergence field 0 u", "convergence field x u a b"] {
            assert!(parse(script).is_err(), "{script} is refused");
        }
    }

    // Goal: a script opens a space-time diagram, and the text shows its raster and its colourbar; a
    // form with a word missing or too many is refused, and a run that is missing ends the script.
    #[test]
    fn a_script_shows_a_space_time_diagram() {
        let scratch = Scratch::new("script-spacetime");
        for (number, time) in [(0, 0.0), (1, 0.5)] {
            scratch.write("one", (number, time), &[1.0, 2.0, 3.0]);
        }
        let diagram =
            Diagram { output: "field".into(), variable: "u".into(), run: scratch.run("one") };
        let actions = parse(&format!("spacetime field u {}", diagram.run)).expect("an action");
        assert_eq!(actions, [Action::SpaceTime(diagram)], "as written");
        let steps = run(State::initial(), &actions, Path::new("unused"), &Monospace)
            .expect("the script runs");
        let shown = &steps[0].text;
        assert!(shown.starts_with("view spacetime in a window 640x480\n"), "{shown}");
        for raster in ["raster of 3x2 values", "raster of 1x256 values"] {
            assert!(shown.contains(raster), "{raster}: {shown}");
        }
        for script in ["spacetime", "spacetime field u", "spacetime field u a b"] {
            assert!(parse(script).is_err(), "{script} is refused");
        }
        let missing = parse(&format!("spacetime field u {}", scratch.run("two"))).expect("one");
        let error = run(State::initial(), &missing, Path::new("unused"), &Monospace)
            .expect_err("no such run");
        assert!(error.to_string().starts_with("after SpaceTime"), "{error:#}");
    }

    // Goal: a window too small for its scene ends the script with an error that names the
    // action, not a panic.
    #[test]
    fn a_window_too_small_for_its_scene_ends_the_script() {
        let actions = parse("resize 20 20").expect("a size");
        let error = run(State::initial(), &actions, Path::new("unused"), &Monospace)
            .expect_err("no room for a scene");
        assert!(error.to_string().starts_with("after Resize"), "{error:#}");
    }

    // Goal: a line that starts with `#` is a comment, also without a space after the `#`, and one
    // that only ends a word with `#` is not.
    #[test]
    fn a_comment_needs_no_space() {
        let actions = parse("#view scalars\n#\nview test\n").expect("one action");
        assert_eq!(actions, [Action::View(ViewKind::Test)], "the comments are skipped");
        let error = parse("view# test").expect_err("no such action");
        assert!(error.to_string().starts_with("line 1 of the script"), "{error:#}");
    }
}
