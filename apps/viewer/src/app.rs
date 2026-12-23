//! The app's state and its actions, as plain Rust, which the window and the headless renderer share
//! (ADR-20261217-0004, point 7).
//!
//! A [`State`] is all that decides what the app shows: the view, the window's size, the runs that
//! the profile view overlays, the file that the scalars view plots, what the compare view compares,
//! the runs whose errors the convergence view plots, and the run of the space-time view. An
//! [`Action`] is what a person or a script does to it. The switcher, a bar above the scene, names
//! every view of [`ViewKind::ALL`].

use std::path::PathBuf;

use anyhow::{Context as _, Result, ensure};
use viewer_core::axes::Scale;
use viewer_core::scene::{
    AxisSettings, Cells, Colour, Curve, Font, MeasureText, Plot, Sample, Scene, Series, Size,
    lay_out,
};

use crate::headless::WindowSize;
use crate::views::compare::Comparison;
use crate::views::convergence::Study;
use crate::views::profile::{Overlay, Profiles, SLIDER_HEIGHT};
use crate::views::scalars::{OpenScalars, ScalarsChoice};
use crate::views::spacetime::Diagram;

/// The height of the view switcher's bar above the scene, in logical pixels.
pub const BAR_HEIGHT: u16 = 28;

/// The font of the app's text.
pub const FONT_FAMILY: &str = "DejaVu Sans";

/// The size of the scenes' text, in logical pixels.
pub(crate) const FONT_SIZE: f64 = 12.0;

/// The most intervals that an axis's ticks divide it into.
pub(crate) const INTERVALS: u32 = 5;

/// The colour of the test scene's line.
const LINE: Colour = Colour { red: 31, green: 119, blue: 180 };

/// The colour of the test scene's steps.
const STEPS: Colour = Colour { red: 214, green: 39, blue: 40 };

/// A view that the app can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewKind {
    /// The profiles of one or more runs, with a time slider.
    Profile,
    /// A fixed plot of a line and of steps, which needs no run.
    Test,
    /// The drift of a run's totals, its time step or its activation counts over time.
    Scalars,
    /// The difference of a run from its exact solution or another run, with its norms.
    Compare,
    /// The errors of runs of one problem against their cell counts, with the fitted orders.
    Convergence,
    /// A run's profiles at every output time, as a raster with a colourbar.
    SpaceTime,
}

impl ViewKind {
    /// Every view, in the switcher's order.
    pub const ALL: [Self; 6] = [
        Self::Profile,
        Self::Test,
        Self::Scalars,
        Self::Compare,
        Self::Convergence,
        Self::SpaceTime,
    ];

    /// The view's name, in the switcher, in scripts and in the state's JSON.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Profile => "profile",
            Self::Test => "test",
            Self::Scalars => "scalars",
            Self::Compare => "compare",
            Self::Convergence => "convergence",
            Self::SpaceTime => "spacetime",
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
        found.with_context(|| format!("unknown view {name:?}; the views are: {}", known.join(", ")))
    }
}

/// What a person or a script does to the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Shows a view.
    View(ViewKind),
    /// Gives the window a size.
    Resize(WindowSize),
    /// Opens runs and shows their profiles, with the slider at their first time.
    Profile(Overlay),
    /// Moves the time slider to a position, from 0.
    Time(u32),
    /// Reads a scalars file and shows a quantity of it.
    Scalars(ScalarsChoice),
    /// Shows the difference of a run from its exact solution or another run.
    Compare(Comparison),
    /// Shows the errors of runs of one problem against their cell counts.
    Convergence(Study),
    /// Shows a run's profiles at every output time.
    SpaceTime(Diagram),
    /// Writes the current scene as SVG to a file. It leaves the state as it is.
    Export(PathBuf),
}

/// The app's state: all that decides what it shows.
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    /// The view it shows.
    pub view: ViewKind,
    /// The window's size.
    pub window: WindowSize,
    /// The runs that the profile view shows, once some are opened.
    pub profile: Option<Profiles>,
    /// What the scalars view shows, once a file is open.
    pub scalars: Option<OpenScalars>,
    /// What the compare view compares, once something is.
    pub compare: Option<Comparison>,
    /// The runs whose errors the convergence view plots, once some are named.
    pub convergence: Option<Study>,
    /// What the space-time view shows, once a run is named.
    pub spacetime: Option<Diagram>,
}

impl State {
    /// The state the app starts in.
    #[must_use]
    pub const fn initial() -> Self {
        let window = WindowSize { width: 640, height: 480 };
        Self {
            view: ViewKind::Test,
            window,
            profile: None,
            scalars: None,
            compare: None,
            convergence: None,
            spacetime: None,
        }
    }

    /// The state after `action`. The effect of an export, its file, is
    /// [`export`](crate::export)'s to write.
    ///
    /// # Errors
    ///
    /// Runs or a scalars file that cannot be opened, or a time without open runs or past the
    /// slider's last. The runs of a comparison, a convergence or a space-time diagram are
    /// not opened here, but by [`State::scene`].
    pub fn after(&self, action: &Action) -> Result<Self> {
        let before = self.clone();
        let after = match action {
            Action::View(view) => Self { view: *view, ..before },
            Action::Resize(window) => Self { window: *window, ..before },
            Action::Profile(overlay) => {
                let profiles = Profiles::open(overlay.clone())?;
                Self { view: ViewKind::Profile, profile: Some(profiles), ..before }
            }
            Action::Time(position) => {
                Self { profile: Some(self.open_profiles()?.moved_to(*position)?), ..before }
            }
            Action::Scalars(choice) => {
                let scalars = Some(OpenScalars::open(choice.clone())?);
                Self { view: ViewKind::Scalars, scalars, ..before }
            }
            Action::Compare(comparison) => {
                Self { view: ViewKind::Compare, compare: Some(comparison.clone()), ..before }
            }
            Action::Convergence(study) => {
                Self { view: ViewKind::Convergence, convergence: Some(study.clone()), ..before }
            }
            Action::SpaceTime(diagram) => {
                Self { view: ViewKind::SpaceTime, spacetime: Some(diagram.clone()), ..before }
            }
            Action::Export(_) => before,
        };
        Ok(after)
    }

    /// The runs that the profile view shows.
    ///
    /// # Errors
    ///
    /// None is open; the message says how to open some.
    fn open_profiles(&self) -> Result<&Profiles> {
        let missing = "no run is open: open some with `profile <output> <variable> <run>...`";
        self.profile.as_ref().context(missing)
    }

    /// What the scalars view shows.
    ///
    /// # Errors
    ///
    /// No file is open; the message says how to open one.
    fn open_scalars(&self) -> Result<&OpenScalars> {
        let missing = "no scalars file is open: open one with \
                       `scalars <quantity> <step|time> <file>`";
        self.scalars.as_ref().context(missing)
    }

    /// What the compare view compares.
    ///
    /// # Errors
    ///
    /// Nothing is compared; the message says how to compare.
    fn open_comparison(&self) -> Result<&Comparison> {
        let missing = "no comparison is open: open one with \
                       `compare <output> <number> <variable> <run> [<other run>]`";
        self.compare.as_ref().context(missing)
    }

    /// The runs whose errors the convergence view plots.
    ///
    /// # Errors
    ///
    /// None are named; the message says how to name some.
    fn open_study(&self) -> Result<&Study> {
        let missing = "no convergence is open: open one with \
                       `convergence <output> <number> <variable> <run>...`";
        self.convergence.as_ref().context(missing)
    }

    /// What the space-time view shows.
    ///
    /// # Errors
    ///
    /// No run is named; the message says how to name one.
    fn open_diagram(&self) -> Result<&Diagram> {
        let missing = "no space-time diagram is open: open one with \
                       `spacetime <output> <variable> <run>`";
        self.spacetime.as_ref().context(missing)
    }

    /// The scene that the state shows below the switcher's bar, and below the slider of the
    /// profile view, its text measured by `measure`. The profile view, the compare view, the
    /// convergence view and the space-time view read their runs' files.
    ///
    /// # Errors
    ///
    /// The window is too small to hold the bar, the slider and the view's scene, or the profile
    /// view has no open run, or runs that [`Profiles::plot`] refuses, or the scalars view has no
    /// open file, or the compare view has nothing to compare or what [`Comparison::plot`] refuses,
    /// or the convergence view has no runs or some that [`Study::plot`] refuses, or the space-time
    /// view has no run or one that [`Diagram::scene`] refuses, or values that no axis covers.
    pub fn scene<M: MeasureText>(&self, measure: &M) -> Result<Scene> {
        let WindowSize { width, height } = self.window;
        let above = match self.view {
            ViewKind::Profile => BAR_HEIGHT + SLIDER_HEIGHT,
            ViewKind::Test
            | ViewKind::Scalars
            | ViewKind::Compare
            | ViewKind::Convergence
            | ViewKind::SpaceTime => BAR_HEIGHT,
        };
        ensure!(width > 0, "a window {width}x{height} has no room for a scene");
        ensure!(height > above, "a window {width}x{height} has no room below its controls");
        let size = Size { width: f64::from(width), height: f64::from(height - above) };
        let plot = match self.view {
            ViewKind::Profile => self.open_profiles()?.plot(size, u32::from(width))?,
            ViewKind::Test => test_plot(size),
            ViewKind::Scalars => self.open_scalars()?.plot(size, u32::from(width)),
            ViewKind::Compare => self.open_comparison()?.plot(size, u32::from(width))?,
            ViewKind::Convergence => self.open_study()?.plot(size)?,
            // A diagram is a raster, not a plot of series, and lays out its own scene.
            ViewKind::SpaceTime => {
                return self.open_diagram()?.scene(size, u32::from(width), measure);
            }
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
        horizontal: AxisSettings {
            label: "x".to_owned(),
            intervals: INTERVALS,
            scale: Scale::Linear,
        },
        vertical: AxisSettings {
            label: "u".to_owned(),
            intervals: INTERVALS,
            scale: Scale::Linear,
        },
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
            let small = State { window: WindowSize { width, height }, ..state.clone() };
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
        assert_eq!(
            error.to_string(),
            "unknown view \"nothing\"; the views are: \
             profile, test, scalars, compare, convergence, spacetime",
            "named"
        );
    }
}
