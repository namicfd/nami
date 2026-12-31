//! What `viewer open <run>...` shows of the runs in those directories, as the actions of a script
//! ([`crate::script`]).
//!
//! The runs name neither an output nor a variable, so the first run chooses: its first output, in
//! the order of their names, and that output's first variable. The profile view overlays the runs,
//! with the slider at their last time, and is the view that is shown. The space-time view and the
//! scalars view show the first run: its diagram, and the drift of the totals in its first scalars
//! file against the time.
//!
//! That scalars file has to read: if its last line is cut off, as a run that was killed leaves it,
//! the whole command is refused, with that line's number. A script of the other views still opens
//! such a run. No other scalars file is read, neither the first run's others nor another run's.

use std::path::Path;

use anyhow::{Context as _, Result};
use viewer_core::run::Run;
use viewer_core::scalars::{Against, Quantity};

use crate::app::Action;
use crate::views::profile::{Overlay, Profiles};
use crate::views::scalars::ScalarsChoice;
use crate::views::spacetime::Diagram;

/// The actions that show the runs in `directories`: the scalars view's, if the first run has a
/// scalars file, then the space-time view's, then the profile view's.
///
/// # Errors
///
/// No directory, a first run that cannot be read or has finished no output, or runs that
/// [`Profiles::open`] refuses, such as one without the first run's output.
pub fn actions(directories: &[Box<str>]) -> Result<Vec<Action>> {
    let first = directories.first().context("name at least one run's directory")?;
    let run =
        Run::open(Path::new(&**first)).with_context(|| format!("cannot open the run {first}"))?;
    let chosen = run
        .outputs()
        .first()
        .with_context(|| format!("{first} holds no finished output: is it a run's directory?"))?;
    let variables =
        run.variables(chosen).with_context(|| format!("cannot read the run {first}"))?;
    let variable = variables.first().context("an output holds a variable")?;
    let mut shown = Vec::new();
    if let Some(scalars) = run.scalars().first() {
        let file = scalars.path.to_str().context("the scalars file's path is not UTF-8")?.into();
        let (quantity, against) = (Quantity::Drift, Against::Time);
        shown.push(Action::Scalars(ScalarsChoice { file, quantity, against }));
    }
    let (output, runs) = (chosen.name.clone(), directories.into());
    shown.push(Action::SpaceTime(Diagram {
        output: output.clone(),
        variable: variable.clone(),
        run: first.clone(),
    }));
    let overlay = Overlay { output, variable: variable.clone(), runs };
    let last = Profiles::open(overlay.clone())?.last();
    shown.extend([Action::Profile(overlay), Action::Time(last)]);
    Ok(shown)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use viewer_core::scalars::{Against, Quantity};

    use super::actions;
    use crate::app::testing::Monospace;
    use crate::app::{Action, State, ViewKind};
    use crate::script;
    use crate::views::profile::testing::Scratch;
    use crate::views::scalars::ScalarsChoice;
    use crate::views::spacetime::Diagram;

    /// One line of a scalars file.
    const RECORD: &str = "{\"step\":1,\"time\":0.5,\"time_step\":0.5,\"totals\":{\"u\":2},\
                          \"activations\":{}}\n";

    // Goal: opening two runs overlays both at their last time, with the first run's diagram and
    // totals ready in the other views, and every one of those views draws. Method: two runs of two
    // times, the first with a scalars file; run the actions as the command does, then switch.
    #[test]
    fn runs_open_on_their_last_profiles() {
        let scratch = Scratch::new("runs-open");
        for (number, time) in [(0, 0.0), (1, 0.5)] {
            scratch.write("one", (number, time), &[1.0, 2.0]);
            scratch.write("two", (number, time), &[3.0, 4.0]);
        }
        let file = Path::new(&*scratch.run("one")).join("log.jsonl");
        fs::write(&file, RECORD).expect("the scalars file is written");
        let shown = actions(&[scratch.run("one"), scratch.run("two")]).expect("two runs");
        let scalars = ScalarsChoice {
            file: file.to_str().expect("a scratch path is UTF-8").into(),
            quantity: Quantity::Drift,
            against: Against::Time,
        };
        let diagram =
            Diagram { output: "field".into(), variable: "u".into(), run: scratch.run("one") };
        let expected = [
            Action::Scalars(scalars),
            Action::SpaceTime(diagram),
            Action::Profile(scratch.overlay(&["one", "two"])),
            Action::Time(1),
        ];
        assert_eq!(shown, expected, "the first output and variable");
        let steps = script::run(State::initial(), &shown, Path::new("unused"), &Monospace);
        let last = steps.expect("every view draws").pop().expect("a step for each action");
        assert_eq!(last.state.view, ViewKind::Profile, "the profile is on top");
        assert!(last.text.contains("slider at t = 0.5 (2 of 2)"), "at the end: {}", last.text);
        for view in [ViewKind::Scalars, ViewKind::SpaceTime] {
            let switched = last.state.after(&Action::View(view)).expect("a view");
            assert!(switched.scene(&Monospace).is_ok(), "{view:?} is ready");
        }
    }

    // Goal: a run without a scalars file opens too, without that view; and what is no run, or a
    // run without the first one's output, is refused with its path.
    #[test]
    fn what_is_no_run_is_refused() {
        let scratch = Scratch::new("runs-refused");
        scratch.write("one", (0, 0.0), &[1.0, 2.0]);
        let shown = actions(&[scratch.run("one")]).expect("a run");
        let opened = shown.first().expect("a run is shown");
        assert!(matches!(opened, Action::SpaceTime(_)), "no scalars: {opened:?}");
        let empty = scratch.run("empty");
        fs::create_dir(&*empty).expect("a directory");
        for (directories, reason) in [
            (vec![empty.clone()], "holds no finished output"),
            (vec![scratch.run("one"), empty.clone()], "has no finished output \"field\""),
        ] {
            let error = format!("{:#}", actions(&directories).expect_err("no run"));
            assert!(error.contains(&*empty), "the path: {error}");
            assert!(error.contains(reason), "the reason: {error}");
        }
        assert!(actions(&[]).is_err(), "no directory");
    }
}
