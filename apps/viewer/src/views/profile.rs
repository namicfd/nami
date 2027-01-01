//! The profile view: a variable along the runs' axis with a time slider, overlaid runs drawn as
//! steps (ADR-20261217-0004, point 10).
//!
//! An [`Overlay`] names what to show, and [`Profiles`] is that, opened: the runs' output times and
//! the slider's position among them. The slider steps through every time that one of the runs
//! holds. Nothing is interpolated in time: each run shows its latest output at or before the
//! slider's time, or its first if it has none yet, and the legend gives the time of what it shows.
//! Each run is asked for one sample per logical pixel of the window's width, and its steps lie on
//! the edges that the answer gives, since samples may differ by a cell in width.
//!
//! Times are compared exactly. Two runs may write the same time with different rounding, such as
//! 0.3 and 0.30000000000000004: the slider has a position for each, and at the earlier one the
//! run that wrote the later still shows its output before that.
//!
//! The runs are listed when they are opened: a later output shows once they are opened again.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail, ensure};
use viewer_core::axes::Scale;
use viewer_core::request::{self, ProfileRequest};
use viewer_core::run::{Run, RunTime};
use viewer_core::scene::{AxisSettings, Cells, Colour, Curve, Font, Plot, Series, Size};

use crate::app::{FONT_FAMILY, FONT_SIZE, INTERVALS};

/// The colours of a view's series, such as the runs here, in their order: Okabe and Ito's, which
/// colour-blind readers can tell apart, without their yellow, which is faint on white.
pub(crate) const COLOURS: [Colour; 7] = [
    Colour { red: 0, green: 114, blue: 178 },
    Colour { red: 213, green: 94, blue: 0 },
    Colour { red: 0, green: 158, blue: 115 },
    Colour { red: 204, green: 121, blue: 167 },
    Colour { red: 230, green: 159, blue: 0 },
    Colour { red: 86, green: 180, blue: 233 },
    Colour { red: 0, green: 0, blue: 0 },
];

/// The height of the slider's row, below the switcher's bar, in logical pixels.
pub const SLIDER_HEIGHT: u16 = 28;

/// The width of each of the two buttons at the slider's ends, in logical pixels.
pub const BUTTON_WIDTH: u16 = 28;

/// The width of the slider's knob, in logical pixels.
pub const KNOB_WIDTH: u16 = 8;

/// What a profile view shows: one variable of one output, of each of the runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overlay {
    /// The output's name, the same in every run.
    pub output: Box<str>,
    /// The variable's name.
    pub variable: Box<str>,
    /// The runs' directories, in the order they are drawn.
    pub runs: Box<[Box<str>]>,
}

/// An overlay whose runs were opened, and the slider's position among their output times.
#[derive(Debug, Clone, PartialEq)]
pub struct Profiles {
    /// What it shows.
    overlay: Overlay,
    /// The runs, in the overlay's order.
    runs: Box<[OpenRun]>,
    /// The slider's times: each time of a run's output, once, in increasing order.
    times: Box<[f64]>,
    /// The slider's position, from 0.
    position: u32,
}

/// A run of an overlay, opened.
#[derive(Debug, Clone, PartialEq)]
struct OpenRun {
    /// The run's directory.
    directory: PathBuf,
    /// Its name in the legend.
    name: Box<str>,
    /// The output's finished times, at least one.
    times: Box<[RunTime]>,
}

/// What [`OpenRun::open`] opens.
#[derive(Debug, Clone, Copy)]
struct RunChoice<'text> {
    /// The run's directory.
    directory: &'text str,
    /// The run's name in the legend.
    name: &'text str,
    /// The output's name.
    output: &'text str,
}

/// The slider's track in the window: where its knob lies for each position.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Track {
    /// The distance of its left end from the window's left edge, in logical pixels.
    left: f64,
    /// The way that the knob travels from the first position to the last, in logical pixels.
    travel: f64,
    /// The last position.
    last: u32,
}

impl Profiles {
    /// Opens the runs of `overlay`, with the slider at their first time.
    ///
    /// # Errors
    ///
    /// No run, a run named twice, also by two different paths, more runs than there are colours, or
    /// a run that cannot be read or holds no finished time of the output.
    pub fn open(overlay: Overlay) -> Result<Self> {
        let named = &overlay.runs;
        ensure!(!named.is_empty(), "a profile needs a run: name at least one");
        ensure!(
            named.len() <= COLOURS.len(),
            "{} runs are too many to tell apart: name at most {}",
            named.len(),
            COLOURS.len()
        );
        let runs = legend_names(named)
            .iter()
            .zip(named)
            .map(|(name, directory)| {
                OpenRun::open(RunChoice { directory, name, output: &overlay.output })
            })
            .collect::<Result<Box<[OpenRun]>>>()?;
        refuse_twice(named)?;
        let every = runs.iter().flat_map(|run| &run.times);
        let mut times: Vec<f64> = every.map(|time| time.moment.time).collect();
        times.sort_by(f64::total_cmp);
        times.dedup_by(|later, earlier| later.total_cmp(earlier).is_eq());
        assert!(!times.is_empty(), "every open run holds an output time");
        Ok(Self { overlay, runs, times: times.into(), position: 0 })
    }

    /// The same overlay with the slider at `position`.
    ///
    /// # Errors
    ///
    /// The slider has no such position; the message names the last.
    pub fn moved_to(&self, position: u32) -> Result<Self> {
        let last = self.last();
        ensure!(position <= last, "the slider has no position {position}: the last is {last}");
        Ok(Self { position, ..self.clone() })
    }

    /// What it shows.
    #[must_use]
    pub const fn overlay(&self) -> &Overlay {
        &self.overlay
    }

    /// The slider's position, from 0.
    #[must_use]
    pub const fn position(&self) -> u32 {
        self.position
    }

    /// The slider's last position.
    #[must_use]
    pub fn last(&self) -> u32 {
        assert!(!self.times.is_empty(), "an open overlay has a time");
        u32::try_from(self.times.len() - 1).expect("the runs' output times are counted in u32")
    }

    /// The slider's time.
    #[must_use]
    pub fn time(&self) -> f64 {
        let place = usize::try_from(self.position).expect("a u32 fits in usize");
        let time = *self.times.get(place).expect("the slider is at one of its times");
        assert!(time.is_finite(), "an output time is finite: {time}");
        time
    }

    /// The slider's time and position, counted from 1, as text.
    #[must_use]
    pub fn caption(&self) -> String {
        format!("t = {:?} ({} of {})", self.time(), self.position + 1, self.times.len())
    }

    /// The plot of the runs at the slider's time in a scene of `size`, each at most `samples`
    /// steps.
    ///
    /// # Errors
    ///
    /// A profile that the run cannot answer, cells too narrow for their edges to differ, or runs
    /// along different axes.
    pub fn plot(&self, size: Size, samples: u32) -> Result<Plot> {
        let mut series = Vec::new();
        let mut axes = Vec::new();
        for (run, colour) in self.runs.iter().zip(COLOURS) {
            let answer = request::profile(&ProfileRequest {
                run: run.directory.clone(),
                output: self.overlay.output.clone(),
                number: run.shown(self.time()).number,
                variable: self.overlay.variable.clone(),
                samples,
            })?;
            let apart = answer.edges.is_sorted_by(|start, end| start < end);
            ensure!(apart, "the cells of {} are too narrow to draw", run.name);
            let name = format!("{}, t = {:?}", run.name, answer.moment.time);
            let cells = Cells { edges: answer.edges, averages: answer.values };
            series.push(Series { name, colour, curve: Curve::Steps(cells) });
            axes.push(answer.axis);
        }
        assert_eq!(series.len(), self.overlay.runs.len(), "a series for each run");
        // #[gamma::skip(iter.first_to_last, reason = "the check below refuses axes that differ")]
        // #[gamma::skip(try.propagate_to_unwrap, literal, reason = "an open overlay has a run")]
        let axis = axes.first().context("a profile needs a run")?;
        ensure!(
            axes.iter().all(|other| other == axis),
            "the runs lie along different axes: {}",
            axes.iter().map(|each| each.name()).collect::<Vec<_>>().join(", ")
        );
        let label = String::from(self.overlay.variable.clone());
        Ok(Plot {
            size,
            font: Font { family: FONT_FAMILY.to_owned(), size: FONT_SIZE },
            horizontal: AxisSettings {
                label: axis.name().to_owned(),
                intervals: INTERVALS,
                scale: Scale::Linear,
            },
            vertical: AxisSettings { label, intervals: INTERVALS, scale: Scale::Linear },
            series: series.into(),
        })
    }

    /// The slider's track in a window `width` logical pixels wide, between its two buttons;
    /// `None` if the window has no room for it.
    #[must_use]
    pub fn track(&self, width: u16) -> Option<Track> {
        let travel = width.checked_sub(2 * BUTTON_WIDTH + KNOB_WIDTH).filter(|&room| room > 0)?;
        let track =
            Track { left: f64::from(BUTTON_WIDTH), travel: f64::from(travel), last: self.last() };
        assert!(track.travel > 0.0, "the knob has room to move: {track:?}");
        Some(track)
    }
}

impl OpenRun {
    /// Opens the run of `choice`, and lists the times of its output.
    fn open(choice: RunChoice<'_>) -> Result<Self> {
        let RunChoice { directory, name, output } = choice;
        let run = Run::open(Path::new(directory))
            .with_context(|| format!("cannot open the run {directory}"))?;
        let names: Vec<&str> = run.outputs().iter().map(|listed| &*listed.name).collect();
        let listed = run.output(output).with_context(|| {
            format!("the run {directory} has no finished output {output:?}, only {names:?}")
        })?;
        assert!(!listed.times.is_empty(), "a listed output holds a finished time");
        Ok(Self {
            directory: run.directory().to_path_buf(),
            name: name.into(),
            times: listed.times.clone(),
        })
    }

    /// The output time that the run shows at `time`: its latest at or before it, or its first.
    fn shown(&self, time: f64) -> &RunTime {
        let reached = self.times.iter().filter(|listed| listed.moment.time <= time);
        let latest = reached.max_by(|one, other| one.moment.time.total_cmp(&other.moment.time));
        let shown = latest.or_else(|| self.times.first());
        shown.expect("an open run holds an output time")
    }
}

impl Track {
    /// The distance of the knob's left edge from the track's left end at `position`.
    #[must_use]
    pub fn knob(self, position: u32) -> f64 {
        assert!(position <= self.last, "the slider ends at {}, before {position}", self.last);
        if self.last == 0 {
            return 0.0;
        }
        self.travel * (f64::from(position) / f64::from(self.last))
    }

    /// The position whose knob lies nearest to `left`, a distance from the window's left edge:
    /// the first position left of the track, the last right of it, and the later of two that are
    /// equally near.
    #[must_use]
    pub fn position_at(self, left: f64) -> u32 {
        assert!(left.is_finite(), "a place in the window is finite, not {left}");
        let along = left - self.left - f64::from(KNOB_WIDTH) / 2.0;
        let nearer = |&position: &u32| {
            let middle = f64::midpoint(self.knob(position), self.knob(position + 1));
            along < middle
        };
        let position = (0..self.last).find(nearer).unwrap_or(self.last);
        assert!(position <= self.last, "it is one of the slider's positions");
        position
    }
}

/// Checks that no two of `directories`, which exist, are the same one, however their paths are
/// written.
fn refuse_twice(directories: &[Box<str>]) -> Result<()> {
    let mut seen: Vec<(PathBuf, &str)> = Vec::new();
    for directory in directories {
        let place = fs::canonicalize(&**directory)
            .with_context(|| format!("cannot find the run {directory}"))?;
        if let Some((_, first)) = seen.iter().find(|(other, _)| *other == place) {
            bail!("the run {first} is named twice, again as {directory}: name it once");
        }
        seen.push((place, directory));
    }
    assert_eq!(seen.len(), directories.len(), "every directory was compared");
    Ok(())
}

/// The name of each of the runs in `directories` in the legend: the directory's own name, or
/// every path as it is written if two of those are the same.
pub(crate) fn legend_names(directories: &[Box<str>]) -> Box<[Box<str>]> {
    let short: Box<[Box<str>]> = directories
        .iter()
        .map(|directory| {
            let own = Path::new(&**directory).file_name().and_then(|name| name.to_str());
            own.unwrap_or(directory).into()
        })
        .collect();
    assert_eq!(short.len(), directories.len(), "a name for each run");
    let mut sorted: Vec<&str> = short.iter().map(|name| &**name).collect();
    sorted.sort_unstable();
    let alike = sorted.iter().zip(sorted.iter().skip(1)).any(|(name, next)| name == next);
    if alike { directories.into() } else { short }
}

/// Runs for the tests of several modules. This package does not depend on `ndf`, so they write a
/// `.ndf` output's files themselves, as ADR-20261217-0003 lays them out.
#[cfg(test)]
pub(crate) mod testing {
    use std::path::{Path, PathBuf};
    use std::{env, fs, process};

    use super::Overlay;

    /// The index of an output time of the variable `u` in one block along x, from 0 to 1, with
    /// `TIME` and `CELLS` in the place of its time and its count of cells.
    const INDEX: &str = r#"[format]
name = "ndf"
major = 1
minor = 0

[output]
name = "field"
kind = "checkpoint"
time = TIME
steps = 0

[problem]
name = "advection"
system = "advection"

[problem.parameters]

[mesh]
coordinates = "cartesian"
lower.x = 0e0
lower.y = 0e0
lower.z = 0e0
upper.x = 1e0
upper.y = 1e0
upper.z = 1e0
cells.x = CELLS
cells.y = 1
cells.z = 1
block_cells.x = CELLS
block_cells.y = 1
block_cells.z = 1
levels = 1

[variable.u]
position = 0
centring = "cell"
type = "f64"

[blocks]
count = 1
record_bytes = 32

[files]
count = 1

[build]
results_version = 1
commit = "0000000000000000000000000000000000000000"
tree = "clean"
rustc = "rustc 0.0.0"
cargo_lock = "0000000000000000"
target = "x86_64-unknown-linux-gnu"
cpu_flags = "+sse2"
combination = "Advection"
different_build = ""
"#;

    /// A change of an output's index: every `old` becomes `new`.
    #[derive(Debug, Clone, Copy)]
    pub(crate) struct Change {
        /// The text that is there.
        pub(crate) old: &'static str,
        /// The text in its place.
        pub(crate) new: &'static str,
    }

    /// A directory of runs, removed when the test ends.
    #[derive(Debug)]
    pub(crate) struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            if let Err(error) = fs::remove_dir_all(&self.0) {
                eprintln!("cannot remove {}: {error}", self.0.display());
            }
        }
    }

    impl Scratch {
        /// A new directory for the test `test`.
        pub(crate) fn new(test: &str) -> Self {
            let made = env::temp_dir().join(format!("viewer-profile-{test}-{}", process::id()));
            fs::create_dir_all(&made).expect("a directory for the test");
            assert!(made.is_dir(), "{} is a directory", made.display());
            Self(made)
        }

        /// The path of the run `run`.
        pub(crate) fn run(&self, run: &str) -> Box<str> {
            self.0.join(run).to_str().expect("a scratch path is UTF-8").into()
        }

        /// The profiles of `u` in the output `field` of `runs`.
        pub(crate) fn overlay(&self, runs: &[&str]) -> Overlay {
            let directories = runs.iter().map(|run| self.run(run)).collect();
            Overlay { output: "field".into(), variable: "u".into(), runs: directories }
        }

        /// Writes the output time `number` of the output `field` of `run`, at `time`, with the
        /// cells' `averages`.
        pub(crate) fn write(&self, run: &str, (number, time): (u32, f64), averages: &[f64]) {
            assert!(!averages.is_empty(), "an output holds cells");
            let output = Path::new(&*self.run(run)).join("field").join(format!("{number:06}.ndf"));
            fs::create_dir_all(&output).expect("the output's directory");
            let index = INDEX
                .replace("TIME", &format!("{time:e}"))
                .replace("CELLS", &averages.len().to_string());
            let record_bytes: Vec<u8> =
                averages.iter().flat_map(|average| average.to_le_bytes()).collect();
            let length = u64::try_from(record_bytes.len()).expect("a few bytes");
            // One record: the key, the file, the offset and the length.
            let record = [0, 0, 0, length].map(u64::to_le_bytes).concat();
            let table = [&b"NDFBLOCK"[..], &record].concat();
            let configuration = b"[advection]\n".to_vec();
            for (name, bytes) in [
                ("index.toml", index.into_bytes()),
                ("configuration.toml", configuration),
                ("blocks", table),
                ("data-000", record_bytes),
            ] {
                fs::write(output.join(name), bytes).expect("the output's file is written");
            }
        }

        /// Makes each of `changes` in the index of the output time 0 of `run`.
        pub(crate) fn reindex(&self, run: &str, changes: &[Change]) {
            let index = Path::new(&*self.run(run)).join("field/000000.ndf/index.toml");
            let mut content = fs::read_to_string(&index).expect("the index is there");
            for Change { old, new } in changes {
                assert!(content.contains(old), "the index holds {old:?}");
                content = content.replace(old, new);
            }
            fs::write(&index, content).expect("the index is written");
        }
    }
}

#[cfg(test)]
mod tests {
    use viewer_core::scene::{Curve, Item, Scene, Series, Size};

    use super::testing::{Change, Scratch};
    use super::{COLOURS, KNOB_WIDTH, Overlay, Profiles, legend_names, refuse_twice};
    use crate::app::testing::Monospace;
    use crate::app::{Action, State, ViewKind};

    /// The scene's size that the tests plot in.
    const SIZE: Size = Size { width: 640.0, height: 400.0 };

    /// The names of the series that `profiles` plots.
    fn legend(profiles: &Profiles) -> Vec<String> {
        let plot = profiles.plot(SIZE, 640).expect("the runs answer");
        plot.series.iter().map(|series| series.name.clone()).collect()
    }

    /// The edges and the averages of the steps of `series`.
    fn steps(series: &Series) -> (&[f64], &[f64]) {
        let Curve::Steps(cells) = &series.curve else {
            panic!("{} is drawn as steps", series.name);
        };
        (&cells.edges, &cells.averages)
    }

    /// The message that refuses to open `overlay`.
    fn refusal(overlay: Overlay) -> String {
        format!("{:#}", Profiles::open(overlay).expect_err("it is refused"))
    }

    // Goal: the slider steps through every output time of the runs, each once and in order; at
    // each, a run shows its own latest output at or before it, or its first if it has none yet,
    // never a value between two outputs, and the legend says of when it is. Method: one run
    // with outputs at 0, 0.5 and 1 and one at 0.25 and 1, stepped by the action to every
    // position; the position after the last is refused.
    #[test]
    fn the_slider_steps_through_the_output_times() {
        let scratch = Scratch::new("slider");
        for (number, time) in [(0, 0.0), (1, 0.5), (2, 1.0)] {
            scratch.write("often", (number, time), &[time, 10.0]);
        }
        for (number, time) in [(0, 0.25), (1, 1.0)] {
            scratch.write("seldom", (number, time), &[time, 20.0]);
        }
        let open = Action::Profile(scratch.overlay(&["often", "seldom"]));
        let mut state = State::initial().after(&open).expect("both runs open");
        assert_eq!(state.view, ViewKind::Profile, "opening runs shows them");
        let expected =
            [(0.0, [0.0, 0.25]), (0.25, [0.0, 0.25]), (0.5, [0.5, 0.25]), (1.0, [1.0, 1.0])];
        for ((time, shown), position) in expected.into_iter().zip(0_u32..) {
            state = state.after(&Action::Time(position)).expect("one of the slider's positions");
            let profiles = state.profile.as_ref().expect("the runs stay open");
            assert!(profiles.time().total_cmp(&time).is_eq(), "position {position}");
            assert_eq!(profiles.caption(), format!("t = {time:?} ({} of 4)", position + 1));
            let names = ["often", "seldom"].iter().zip(shown);
            let expected_names: Vec<String> =
                names.map(|(name, own)| format!("{name}, t = {own:?}")).collect();
            assert_eq!(legend(profiles), expected_names, "at t = {time}");
            let plot = profiles.plot(SIZE, 640).expect("the runs answer");
            for ((series, own), other) in plot.series.iter().zip(shown).zip([10.0, 20.0]) {
                assert_eq!(steps(series).1, [own, other], "the output's own values");
            }
        }
        let error = state.after(&Action::Time(4)).expect_err("there are four positions");
        assert_eq!(error.to_string(), "the slider has no position 4: the last is 3", "refused");
    }

    // Goal: runs are overlaid as steps on the edges that their answers give, with one legend
    // entry each, in different colours. Method: a run of 2 cells and one of 8 at 3 samples,
    // which start at cells 0, 2 and 5 and so differ in width; then the scene, where each run's
    // name appears once and its colour in two lines, the steps and the legend's sample.
    #[test]
    fn two_runs_overlay_with_one_legend_entry_each() {
        let scratch = Scratch::new("overlay");
        scratch.write("coarse", (0, 0.0), &[1.0, 3.0]);
        scratch.write("fine", (0, 0.0), &[1.0, 2.0, 6.0, 4.0, 5.0, 9.0, 1.0, 2.0]);
        let overlay = scratch.overlay(&["coarse", "fine"]);
        let open = Action::Profile(overlay);
        let state = State::initial().after(&open).expect("both runs open");
        let profiles = state.profile.as_ref().expect("the runs are open");
        let plot = profiles.plot(SIZE, 3).expect("the runs answer");
        assert_eq!(plot.series.len(), 2, "a series for each run");
        assert_eq!(steps(&plot.series[0]), (&[0.0, 0.5, 1.0][..], &[1.0, 3.0][..]), "two cells");
        let averages = [1.5, 5.0, 4.0];
        assert_eq!(steps(&plot.series[1]), (&[0.0, 0.25, 0.625, 1.0][..], &averages[..]));
        assert_eq!(plot.horizontal.label, "x", "the runs' axis");
        assert_eq!(plot.vertical.label, "u", "the variable");

        let scene = state.scene(&Monospace).expect("the window holds the scene");
        for (name, colour) in ["coarse, t = 0.0", "fine, t = 0.0"].into_iter().zip(COLOURS) {
            assert_eq!(texts(&scene, name), 1, "one legend entry for {name}");
            let lines = scene.items.iter().filter(
                |item| matches!(item, Item::Polyline(line) if line.stroke.colour == colour),
            );
            assert_eq!(lines.count(), 2, "{name}: its steps and its sample in the legend");
        }
    }

    /// How many texts of `scene` read `content`.
    fn texts(scene: &Scene, content: &str) -> usize {
        let is_it = |item: &&Item| matches!(item, Item::Text(text) if text.content == content);
        scene.items.iter().filter(is_it).count()
    }

    // Goal: runs whose directories have the same name are told apart in the legend by their
    // paths, and what cannot be shown is an error that names it: no run, a run twice, by the same
    // path or by others to the same directory, more runs than colours, no such run, no such output,
    // and a variable that is not stored.
    #[test]
    fn runs_are_told_apart_or_refused() {
        let scratch = Scratch::new("refused");
        for run in ["one/run", "two/run"] {
            scratch.write(run, (0, 0.0), &[1.0, 2.0]);
        }
        let alike = scratch.overlay(&["one/run", "two/run"]);
        let expected = alike.runs.iter().map(|run| format!("{run}, t = 0.0"));
        let expected_names: Vec<String> = expected.collect();
        assert_eq!(legend(&Profiles::open(alike).expect("both open")), expected_names, "paths");

        let named = |runs: &[&str]| scratch.overlay(runs);
        assert!(refusal(named(&[])).contains("name at least one"), "no run");
        for again in ["one/run", "one/run/", "./one/run", "two/../one/run"] {
            let error = refusal(named(&["one/run", "two/run", again]));
            assert!(error.contains("one/run is named twice"), "again as {again}: {error}");
        }
        let eight = ["1", "2", "3", "4", "5", "6", "7", "8"];
        assert!(refusal(named(&eight)).contains("name at most 7"), "eight runs");
        assert!(refusal(named(&["three"])).contains("cannot open the run"), "no such run");
        let other = Overlay { output: "cast".into(), ..named(&["one/run"]) };
        assert!(refusal(other).contains("no finished output \"cast\", only [\"field\"]"), "output");
        let missing = Overlay { variable: "rho".into(), ..named(&["one/run"]) };
        let error = Profiles::open(missing).expect("the run opens").plot(SIZE, 640);
        assert!(format!("{:#}", error.expect_err("no `rho`")).contains("`rho`"), "the variable");
    }

    // Goal: runs along different axes, and cells whose edges are the same number, are errors that
    // say so. Method: a run along x beside one along y, and one of 4 cells in a domain that is
    // one step of an f64 wide.
    #[test]
    fn runs_that_cannot_be_drawn_are_refused() {
        let scratch = Scratch::new("undrawable");
        for run in ["along_x", "along_y"] {
            scratch.write(run, (0, 0.0), &[1.0, 2.0]);
        }
        // Each change is of the mesh's cells and of the block's.
        let turned = [
            Change { old: "cells.x = 2", new: "cells.x = 1" },
            Change { old: "cells.y = 1", new: "cells.y = 2" },
        ];
        scratch.reindex("along_y", &turned);
        scratch.write("narrow", (0, 0.0), &[1.0, 2.0, 3.0, 4.0]);
        let bounds = [
            Change { old: "lower.x = 0e0", new: "lower.x = 1e0" },
            Change { old: "upper.x = 1e0", new: "upper.x = 1.0000000000000002e0" },
        ];
        scratch.reindex("narrow", &bounds);
        let message = |runs: &[&str]| {
            let profiles = Profiles::open(scratch.overlay(runs)).expect("the runs open");
            format!("{:#}", profiles.plot(SIZE, 640).expect_err("it cannot be drawn"))
        };
        assert_eq!(message(&["along_x", "along_y"]), "the runs lie along different axes: x, y");
        assert_eq!(message(&["narrow"]), "the cells of narrow are too narrow to draw");
    }

    // Goal: the knob goes from the track's one end to the other, and a place in the window
    // gives the position whose knob is nearest, also outside the track; one time alone has one
    // position, and a window without room for the knob to move has no track.
    #[test]
    fn a_place_on_the_track_is_the_nearest_position() {
        let scratch = Scratch::new("track");
        for (number, time) in [(0, 0.0), (1, 1.0), (2, 2.0), (3, 3.0), (4, 4.0)] {
            scratch.write("run", (number, time), &[1.0, 2.0]);
        }
        scratch.write("still", (0, 0.0), &[1.0, 2.0]);
        let profiles = Profiles::open(scratch.overlay(&["run"])).expect("the run opens");
        // Buttons of 28 and a knob of 8 leave it 400 to travel, 100 between two positions.
        let track = profiles.track(464).expect("there is room");
        assert_eq!(track.knob(0).to_bits(), 0.0_f64.to_bits(), "it starts at the left end");
        assert_eq!(track.knob(4).to_bits(), 400.0_f64.to_bits(), "and stops at the right one");
        let centre = 28.0 + f64::from(KNOB_WIDTH) / 2.0;
        for (along, position) in
            [(-500.0, 0), (0.0, 0), (49.0, 0), (51.0, 1), (200.0, 2), (349.0, 3), (900.0, 4)]
        {
            assert_eq!(track.position_at(centre + along), position, "{along} along the track");
        }
        assert_eq!(profiles.track(64), None, "the buttons and the knob fill the window");
        let still = Profiles::open(scratch.overlay(&["still"])).expect("the run opens");
        let only = still.track(464).expect("there is room");
        assert_eq!(only.position_at(300.0), 0, "its one position");
        assert_eq!(only.knob(0).to_bits(), 0.0_f64.to_bits(), "at the left end");
    }

    // Goal: a place nearer to one knob than to the next by a fraction of a pixel gives the nearer
    // one's position, and a place halfway between two gives the later; a window one pixel wider
    // than the buttons and the knob has a track, of that pixel. Method: two positions 100 apart,
    // whose knobs are equally near at 50.
    #[test]
    fn a_track_is_exact_to_a_fraction_of_a_pixel() {
        let scratch = Scratch::new("fraction");
        for (number, time) in [(0, 0.0), (1, 1.0)] {
            scratch.write("run", (number, time), &[1.0, 2.0]);
        }
        let profiles = Profiles::open(scratch.overlay(&["run"])).expect("the run opens");
        let track = profiles.track(164).expect("there is room");
        let centre = 28.0 + f64::from(KNOB_WIDTH) / 2.0;
        for (along, position) in [(49.75, 0), (50.0, 1), (50.25, 1)] {
            assert_eq!(track.position_at(centre + along), position, "{along} along the track");
        }
        let least = profiles.track(65).expect("one pixel is room");
        assert_eq!(least.knob(1).to_bits(), 1.0_f64.to_bits(), "the knob travels that pixel");
    }

    // Goal: two runs whose directories have the same name are found with another run between them,
    // and then every run is named by its path.
    #[test]
    fn runs_of_one_name_need_not_be_neighbours() {
        let paths = ["one/run", "two/other", "three/run"].map(Box::from);
        assert_eq!(*legend_names(&paths), paths, "every path as it is written");
    }

    // Goal: a run whose directory is gone by the time the runs' places are compared, such as one
    // deleted just after it was opened, is an error that names it, not a panic.
    #[test]
    fn a_run_that_is_gone_is_an_error() {
        let scratch = Scratch::new("gone");
        let gone = scratch.overlay(&["gone"]).runs;
        let error = refuse_twice(&gone).expect_err("no such directory");
        assert_eq!(error.to_string(), format!("cannot find the run {}", gone[0]), "named");
    }
}
