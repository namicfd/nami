//! The scalars view: the drift of the totals, dt or the activation counts over the steps or the
//! time (ADR-20261217-0004, point 10).
//!
//! A [`ScalarsChoice`] names a scalars file and what to plot of it, and [`OpenScalars`] is that
//! with the file read. Each total or mechanism is a line through its value at every record. A long
//! file is thinned ([`scalars::envelope`]): the plot is divided into a column for each logical
//! pixel of the window's width, or into `COLUMNS_MAX` wider ones if the window has more pixels, and
//! with more than about four records a column each line goes through each column's first, lowest,
//! highest and last value only. The file is read when it is opened: later records show once it is
//! opened again.

use std::path::Path;

use anyhow::{Result, ensure};
use viewer_core::axes::Scale;
use viewer_core::scalars::{self, Against, Column, Quantity, Scalars};
use viewer_core::scene::{AxisSettings, Curve, Font, Plot, Sample, Series, Size};

use crate::app::{FONT_FAMILY, FONT_SIZE, INTERVALS};
use crate::views::profile::COLOURS;

/// The most columns that a series is thinned to, also in a wider window. gpui does not draw a scene
/// whose paths take too much memory: on Linux it refused one series of 200 000 noisy points, 259 MB
/// where its limit was 134 MB. With this cap it drew seven noisy series of 60 000 steps, thinned,
/// in windows of 5000x1500 and 2048x3000 logical pixels.
const COLUMNS_MAX: u32 = 2048;

/// What a scalars view shows: a quantity of one file, against the step or the time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScalarsChoice {
    /// The path of the scalars file.
    pub file: Box<str>,
    /// What it plots.
    pub quantity: Quantity,
    /// What it plots that against.
    pub against: Against,
}

/// A choice whose file was read.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenScalars {
    /// What it shows.
    choice: ScalarsChoice,
    /// The step or the time of each record.
    abscissae: Box<[f64]>,
    /// The numbers of the quantity, a column for each series.
    columns: Box<[Column]>,
}

impl OpenScalars {
    /// Reads the file of `choice`.
    ///
    /// # Errors
    ///
    /// A file that [`scalars::read`] refuses, a quantity that it does not hold, or more series
    /// than there are colours.
    pub fn open(choice: ScalarsChoice) -> Result<Self> {
        let held: Scalars = scalars::read(Path::new(&*choice.file))?;
        let columns = held.columns(choice.quantity)?;
        ensure!(
            columns.len() <= COLOURS.len(),
            "{} series are too many to tell apart: the view shows at most {}",
            columns.len(),
            COLOURS.len()
        );
        let abscissae = held.abscissae(choice.against);
        assert_eq!(abscissae.len(), held.records.len(), "a place for each record");
        Ok(Self { choice, abscissae, columns })
    }

    /// What it shows.
    #[must_use]
    pub const fn choice(&self) -> &ScalarsChoice {
        &self.choice
    }

    /// The plot of the quantity in a scene of `size`, each series thinned by
    /// [`scalars::envelope`] to `columns` columns, or to `COLUMNS_MAX` if that is fewer.
    #[must_use]
    pub fn plot(&self, size: Size, columns: u32) -> Plot {
        assert!(columns > 0, "a plot has a column");
        let series: Box<[Series]> = self
            .columns
            .iter()
            .zip(COLOURS)
            .map(|(column, colour)| {
                let places = self.abscissae.iter().zip(&column.values);
                let samples: Vec<Sample> =
                    places.map(|(&abscissa, &ordinate)| Sample { abscissa, ordinate }).collect();
                let line = scalars::envelope(&samples, columns.min(COLUMNS_MAX));
                Series { name: column.name.clone(), colour, curve: Curve::Line(line) }
            })
            .collect();
        assert_eq!(series.len(), self.columns.len(), "a colour for each series");
        let vertical = match self.choice.quantity {
            Quantity::Drift => "drift of the totals",
            Quantity::TimeStep => "time step",
            Quantity::Activations => "activations",
        };
        let horizontal = match self.choice.against {
            Against::Step => "step",
            Against::Time => "t",
        };
        Plot {
            size,
            font: Font { family: FONT_FAMILY.to_owned(), size: FONT_SIZE },
            horizontal: AxisSettings {
                label: horizontal.to_owned(),
                intervals: INTERVALS,
                scale: Scale::Linear,
            },
            vertical: AxisSettings {
                label: vertical.to_owned(),
                intervals: INTERVALS,
                scale: Scale::Linear,
            },
            series,
        }
    }
}

/// Scalars files for the tests of several modules.
#[cfg(test)]
pub(crate) mod testing {
    use std::path::PathBuf;
    use std::{env, fs, process};

    use viewer_core::scalars::{Against, Quantity};

    use super::ScalarsChoice;

    /// A scalars file, removed when the test ends.
    #[derive(Debug)]
    pub(crate) struct ScalarsFile(PathBuf);

    impl Drop for ScalarsFile {
        fn drop(&mut self) {
            if let Err(error) = fs::remove_file(&self.0) {
                eprintln!("cannot remove {}: {error}", self.0.display());
            }
        }
    }

    /// The steps of a long scalars file.
    #[derive(Debug, Clone, Copy)]
    pub(crate) struct LongRun {
        /// How many there are.
        pub(crate) count: u32,
        /// The one whose total differs.
        pub(crate) spike: u32,
    }

    impl ScalarsFile {
        /// A file for the test `test`, of two steps, in which each total of `names` goes from 2
        /// to 3 and the one mechanism, `floor`, activates 0 and 4 times.
        pub(crate) fn new(test: &str, names: &[&str]) -> Self {
            assert!(!names.is_empty(), "a record holds a total");
            let line = |step: u32, total: u32, count: u32| {
                let totals: Vec<String> =
                    names.iter().map(|name| format!(r#""{name}":{total}e0"#)).collect();
                let time = f64::from(step) / 4.0;
                let totals_text = totals.join(",");
                let moment = format!(r#""step":{step},"time":{time:e},"time_step":2.5e-1"#);
                let counts = format!(r#""activations":{{"floor":{count}}}"#);
                format!(r#"{{{moment},"totals":{{{totals_text}}},{counts}}}"#)
            };
            let text = format!("{}\n{}\n", line(1, 2, 0), line(2, 3, 4));
            let path = env::temp_dir().join(format!("viewer-{test}-{}.jsonl", process::id()));
            fs::write(&path, text).expect("the file is written");
            Self(path)
        }

        /// A file for the test `test` of one total, `mass`, that is 2 in each step of `run` but
        /// its spike, where it is 3.
        pub(crate) fn long(test: &str, run: LongRun) -> Self {
            let LongRun { count, spike } = run;
            assert!(spike > 1, "the first step gives the total to compare with");
            assert!(spike <= count, "the spike is one of the steps");
            let line = |step: u32| {
                let total = 2 + u32::from(step == spike);
                let totals = format!(r#""totals":{{"mass":{total}}},"activations":{{}}"#);
                format!("{{\"step\":{step},\"time\":{step},\"time_step\":1,{totals}}}\n")
            };
            let text: String = (1..=count).map(line).collect();
            let path = env::temp_dir().join(format!("viewer-{test}-{}.jsonl", process::id()));
            fs::write(&path, text).expect("the file is written");
            Self(path)
        }

        /// The drift in this file against the time.
        pub(crate) fn drift(&self) -> ScalarsChoice {
            let file = self.0.to_str().expect("a scratch path is UTF-8").into();
            ScalarsChoice { file, quantity: Quantity::Drift, against: Against::Time }
        }
    }
}

#[cfg(test)]
mod tests {
    use viewer_core::scalars::{Against, Quantity};
    use viewer_core::scene::{Curve, Item, Series, Size};

    use super::testing::{LongRun, ScalarsFile};
    use super::{COLUMNS_MAX, OpenScalars, ScalarsChoice};
    use crate::app::testing::Monospace;
    use crate::app::{Action, State, ViewKind};
    use crate::views::profile::COLOURS;

    /// The samples of `series`, drawn as a line.
    fn samples(series: &Series) -> Vec<(f64, f64)> {
        let Curve::Line(line) = &series.curve else {
            panic!("{} is drawn as a line", series.name);
        };
        line.iter().map(|sample| (sample.abscissa, sample.ordinate)).collect()
    }

    // Goal: the view plots one line per total, its drift at every record, in a colour of its own
    // and with one legend entry, and the time step and the activations likewise, against the
    // time or the step. Method: open a file of two totals by the action, and read the plot and
    // the scene; then plot the other quantities; a file of eight totals has too many series.
    #[test]
    fn the_scalars_view_plots_one_series_per_total() {
        let size = Size { width: 640.0, height: 400.0 };
        let file = ScalarsFile::new("scalars-view", &["mass", "energy"]);
        let open = Action::Scalars(file.drift());
        let state = State::initial().after(&open).expect("the file opens");
        assert_eq!(state.view, ViewKind::Scalars, "opening a file shows it");
        let plot = state.scalars.as_ref().expect("the file is open").plot(size, 640);
        let names: Vec<&str> = plot.series.iter().map(|series| series.name.as_str()).collect();
        assert_eq!(names, ["mass", "energy"], "a series for each total");
        for series in &plot.series {
            assert_eq!(samples(series), [(0.25, 0.0), (0.5, 0.5)], "{}'s drift", series.name);
        }
        assert_eq!(plot.horizontal.label, "t", "against the time");
        let scene = state.scene(&Monospace).expect("the window holds the scene");
        for (name, colour) in names.into_iter().zip(COLOURS) {
            let entry = |item: &&Item| matches!(item, Item::Text(text) if text.content == name);
            assert_eq!(scene.items.iter().filter(entry).count(), 1, "one legend entry: {name}");
            let drawn =
                |item: &&Item| matches!(item, Item::Polyline(line) if line.stroke.colour == colour);
            let lines = scene.items.iter().filter(drawn).count();
            assert_eq!(lines, 2, "{name}: its line and its sample in the legend");
        }

        for (quantity, name, last) in
            [(Quantity::TimeStep, "time step", 0.25), (Quantity::Activations, "floor", 4.0)]
        {
            let choice = ScalarsChoice { quantity, against: Against::Step, ..file.drift() };
            let other = OpenScalars::open(choice).expect("the file opens").plot(size, 640);
            assert_eq!(other.series.len(), 1, "one series: {name}");
            assert_eq!(other.series[0].name, name, "its name");
            assert_eq!(samples(&other.series[0]).last(), Some(&(2.0, last)), "at step 2");
            assert_eq!(other.horizontal.label, "step", "against the step");
        }
        let many = ScalarsFile::new("scalars-many", &["a", "b", "c", "d", "e", "f", "g", "h"]);
        let error = OpenScalars::open(many.drift()).expect_err("eight totals").to_string();
        assert!(error.contains("at most 7"), "{error}");
    }

    // Goal: a file past the bound is drawn with a bounded number of points, and its one spike still
    // shows. Method: 20 000 steps in the window's 640 columns, then in more columns than the most.
    #[test]
    fn a_long_file_is_drawn_in_bounded_points_with_its_spike() {
        let file = ScalarsFile::long("scalars-long", LongRun { count: 20_000, spike: 12_345 });
        let state = State::initial().after(&Action::Scalars(file.drift())).expect("it opens");
        let open = state.scalars.as_ref().expect("the file is open");
        let size = Size { width: 640.0, height: 400.0 };
        for (columns, most) in [(640, 2564), (u32::MAX, 4 * (COLUMNS_MAX + 1))] {
            let drawn = samples(&open.plot(size, columns).series[0]);
            let count = u32::try_from(drawn.len()).expect("a bounded number");
            assert!(count <= most, "{columns} columns give {count} points, more than {most}");
            assert!(drawn.contains(&(12_345.0, 0.5)), "the spike shows in {columns} columns");
        }
        let scene = state.scene(&Monospace).expect("the window holds the scene");
        let longest = scene.items.iter().map(|item| match item {
            Item::Polyline(line) => line.points.len(),
            Item::Markers(_) | Item::Raster(_) | Item::Rectangle(_) | Item::Text(_) => 0,
        });
        assert!(
            longest.max().expect("the scene has items") <= 2564,
            "the window's columns bound it"
        );
    }
}
