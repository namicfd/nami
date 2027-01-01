//! SVG export of any view, through `viewer-core`'s SVG writer (ADR-20261217-0004, points 5 and 10).

use std::fs;
use std::path::Path;

use anyhow::{Context as _, Result};
use viewer_core::scene::MeasureText;
use viewer_core::svg;

use crate::app::State;

/// Writes the scene that `state` shows, without the switcher's bar, as SVG to `path`. With the
/// window's own measurer as `measure`, the file's layout is the window's.
///
/// # Errors
///
/// The state shows no scene, such as in a window too small for it, or the file cannot be written.
pub fn write<M: MeasureText>(state: &State, path: &Path, measure: &M) -> Result<()> {
    let text = svg::write(&state.scene(measure)?)?;
    assert!(text.ends_with("</svg>\n"), "the SVG text is complete");
    fs::write(path, text).with_context(|| format!("write {}", path.display()))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::{env, fs, process};

    use viewer_core::svg;

    use crate::app::testing::Monospace;
    use crate::app::{Action, State};
    use crate::headless::WindowSize;
    use crate::script;
    use crate::views::profile::testing::Scratch;

    // Goal: the export action writes the SVG of the scene shown when it runs, not of the state
    // the script starts or ends in, to a path below the script's output directory, and leaves
    // the state as it is; a file that cannot be written is an error that names it. Method:
    // resize, export and resize again, and compare the file with the writer's text for the
    // middle state's scene; then export into a directory that does not exist.
    #[test]
    fn the_export_action_writes_the_scenes_svg() {
        let directory = env::temp_dir().join(format!("viewer-export-{}", process::id()));
        fs::create_dir_all(&directory).expect("a directory for the test");
        let shown = WindowSize { width: 400, height: 300 };
        let export = Action::Export(PathBuf::from("plot.svg"));
        let last = Action::Resize(WindowSize { width: 500, height: 350 });
        let actions = [Action::Resize(shown), export, last];
        let steps = script::run(State::initial(), &actions, &directory, &Monospace);
        let written = fs::read_to_string(directory.join("plot.svg"));
        let lost = [Action::Export(PathBuf::from("missing/plot.svg"))];
        let refused = script::run(State::initial(), &lost, &directory, &Monospace);
        fs::remove_dir_all(&directory).expect("the test's directory is removed");

        let states: Vec<State> =
            steps.expect("it runs").iter().map(|step| step.state.clone()).collect();
        let exported = State { window: shown, ..State::initial() };
        assert_eq!(states.get(1), Some(&exported), "an export leaves the state as it is");
        let scene = exported.scene(&Monospace).expect("the window holds its scene");
        let expected = svg::write(&scene).expect("the scene's text has no control characters");
        assert_eq!(written.expect("the file is written"), expected, "the scene's SVG");
        assert!(expected.contains(r#"width="400.00" height="272.00""#), "{expected}");
        assert!(expected.contains(">steps</text>"), "the legend is in it: {expected}");
        let error = format!("{:#}", refused.expect_err("its directory does not exist"));
        assert!(error.contains("plot.svg"), "the error names the file: {error}");
    }

    // Goal: a state without a scene, and a scene whose text SVG cannot hold, are errors that give
    // the reason, not panics, and write no file. Method: a window of no width; then a run whose
    // directory has a control character in its name, which the legend shows.
    #[test]
    fn a_state_that_svg_cannot_show_is_refused() {
        let scratch = Scratch::new("export-refused");
        scratch.write("bell\u{7}", (0, 0.0), &[1.0, 2.0]);
        let open = Action::Profile(scratch.overlay(&["bell\u{7}"]));
        let belled = State::initial().after(&open).expect("the run opens");
        let narrow = State { window: WindowSize { width: 0, height: 300 }, ..State::initial() };
        let path = PathBuf::from(&*scratch.run("plot.svg"));
        for (state, reason) in [(narrow, "no room for a scene"), (belled, "control character")] {
            let error = super::write(&state, &path, &Monospace).expect_err(reason);
            assert!(format!("{error:#}").contains(reason), "{reason}: {error:#}");
            assert!(!path.exists(), "{reason}: no file is written");
        }
    }
}
