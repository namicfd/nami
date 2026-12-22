//! The app's state and its actions, as plain Rust, which the window and the headless renderer share
//! (ADR-20261217-0004, point 7).
//!
//! A [`State`] is all that decides what the app shows: the view and the window's size. An
//! [`Action`] is what a person or a script does to it. The switcher, a bar above the scene, names
//! every view of [`ViewKind::ALL`]; the only one so far is a fixed test scene.

use std::path::PathBuf;

use anyhow::{Result, ensure};
use viewer_core::scene::{
    AxisSettings, Cells, Colour, Curve, Font, MeasureText, Plot, Sample, Scene, Series, Size,
    lay_out,
};

use crate::headless::WindowSize;

/// The height of the view switcher's bar above the scene, in logical pixels.
pub const BAR_HEIGHT: u16 = 28;

/// The font of the app's text.
pub const FONT_FAMILY: &str = "DejaVu Sans";

/// The size of the scenes' text, in logical pixels.
const FONT_SIZE: f64 = 12.0;

/// The most intervals that an axis's ticks divide it into.
const INTERVALS: u32 = 5;

/// The colour of the test scene's line.
const LINE: Colour = Colour { red: 31, green: 119, blue: 180 };

/// The colour of the test scene's steps.
const STEPS: Colour = Colour { red: 214, green: 39, blue: 40 };

/// A view that the app can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewKind {
    /// A fixed plot of a line and of steps, which needs no run.
    Test,
}

impl ViewKind {
    /// Every view, in the switcher's order.
    pub const ALL: [Self; 1] = [Self::Test];

    /// The view's name, in the switcher, in scripts and in the state's JSON.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Test => "test",
        }
    }

    /// The view called `name`.
    ///
    /// # Errors
    ///
    /// No view has that name; the message lists those there are.
    pub fn from_name(name: &str) -> Result<Self> {
        let known = Self::ALL.map(Self::name);
        let found = Self::ALL.into_iter().find(|view| view.name() == name);
        ensure!(found.is_some(), "unknown view {name:?}; the views are: {}", known.join(", "));
        let view = found.expect("just checked");
        assert_eq!(view.name(), name, "the view found has the name asked for");
        Ok(view)
    }
}

/// What a person or a script does to the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Shows a view.
    View(ViewKind),
    /// Gives the window a size.
    Resize(WindowSize),
    /// Writes the current scene as SVG to a file. It leaves the state as it is.
    Export(PathBuf),
}

/// The app's state: all that decides what it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct State {
    /// The view it shows.
    pub view: ViewKind,
    /// The window's size.
    pub window: WindowSize,
}

impl State {
    /// The state the app starts in.
    #[must_use]
    pub const fn initial() -> Self {
        Self { view: ViewKind::Test, window: WindowSize { width: 640, height: 480 } }
    }

    /// The state after `action`. The effect of an export, its file, is
    /// [`export`](crate::export)'s to write.
    #[must_use]
    pub fn after(self, action: &Action) -> Self {
        match action {
            Action::View(view) => Self { view: *view, ..self },
            Action::Resize(window) => Self { window: *window, ..self },
            Action::Export(_) => self,
        }
    }

    /// The scene that the state shows below the switcher's bar, its text measured by `measure`.
    ///
    /// # Errors
    ///
    /// The window is too small to hold the bar and the view's scene.
    pub fn scene<M: MeasureText>(self, measure: &M) -> Result<Scene> {
        let WindowSize { width, height } = self.window;
        ensure!(width > 0, "a window {width}x{height} has no room for a scene");
        ensure!(height > BAR_HEIGHT, "a window {width}x{height} has no room below its bar");
        let size = Size { width: f64::from(width), height: f64::from(height - BAR_HEIGHT) };
        let plot = match self.view {
            ViewKind::Test => test_plot(size),
        };
        let scene = lay_out(&plot, measure)?.scene;
        assert!(!scene.items.is_empty(), "a view draws something");
        Ok(scene)
    }
}

/// The test view's plot: a line through three samples and the steps of four cells.
fn test_plot(size: Size) -> Plot {
    assert!(size.width > 0.0, "a scene has a positive width, got {size:?}");
    assert!(size.height > 0.0, "a scene has a positive height, got {size:?}");
    let samples = [(0.0, 0.0), (0.5, 1.0), (1.0, 4.0)]
        .map(|(abscissa, ordinate)| Sample { abscissa, ordinate });
    let cells = Cells {
        edges: Box::new([0.0, 0.25, 0.5, 0.75, 1.0]),
        averages: Box::new([1.0, 3.0, 2.0, 0.5]),
    };
    let line = Curve::Line(Box::new(samples));
    Plot {
        size,
        font: Font { family: FONT_FAMILY.to_owned(), size: FONT_SIZE },
        horizontal: AxisSettings { label: "x".to_owned(), intervals: INTERVALS },
        vertical: AxisSettings { label: "u".to_owned(), intervals: INTERVALS },
        series: Box::new([
            Series { name: "line".to_owned(), colour: LINE, curve: line },
            Series { name: "steps".to_owned(), colour: STEPS, curve: Curve::Steps(cells) },
        ]),
    }
}

/// What the tests of several modules share.
#[cfg(test)]
pub(crate) mod testing {
    use viewer_core::scene::{Font, MeasureText};

    /// A measurer that gives every character the same advance, 0.6 of the font's size, so that
    /// a test that draws nothing needs no text system and runs on macOS too.
    #[derive(Debug)]
    pub(crate) struct Monospace;

    impl MeasureText for Monospace {
        fn width(&self, text: &str, font: &Font) -> f64 {
            let count = u32::try_from(text.chars().count()).expect("a short text");
            f64::from(count) * 0.6 * font.size
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::Monospace;
    use super::{BAR_HEIGHT, State, ViewKind};
    use crate::headless::WindowSize;

    // Goal: a scene fills the window below the switcher's bar, and a window with no room for it
    // is an error, not a panic, since a script may ask for any size. Method: lay out the initial
    // state, then windows of no width, of the bar's height alone, and one pixel higher.
    #[test]
    fn a_scene_fills_the_window_below_the_bar() {
        let state = State::initial();
        let scene = state.scene(&Monospace).expect("the initial window holds its scene");
        assert_eq!(scene.size.width.to_bits(), 640.0_f64.to_bits(), "the window's width");
        assert_eq!(scene.size.height.to_bits(), 452.0_f64.to_bits(), "480 less the bar's 28");
        for (width, height) in [(0, 480), (640, BAR_HEIGHT), (640, BAR_HEIGHT + 1)] {
            let small = State { window: WindowSize { width, height }, ..state };
            assert!(small.scene(&Monospace).is_err(), "{width}x{height} holds no scene");
        }
    }

    // Goal: every view is found by its name, as scripts and the JSON name it, and another name
    // is refused with the names there are.
    #[test]
    fn a_view_is_found_by_its_name() {
        for view in ViewKind::ALL {
            assert_eq!(ViewKind::from_name(view.name()).expect("a known name"), view, "{view:?}");
        }
        let error = ViewKind::from_name("nothing").expect_err("no such view");
        assert_eq!(error.to_string(), "unknown view \"nothing\"; the views are: test", "named");
    }
}
