//! The comparison view: the difference against an exact solution or another run, with L1, L2 and L∞
//! norms (ADR-20261217-0004, point 10).
//!
//! A [`Comparison`] names a run's output time, a variable, and what to subtract: the run's exact
//! solution, or another run at the same time ([`mod@viewer_core::compare`]). The difference is
//! drawn as steps, with at most one sample per logical pixel of the window's width, each the
//! average of its cells' differences. The label above the plot gives the norms, which are over
//! every cell, so an L∞ norm above the magnitude of every step says that a sample hides a larger
//! difference.
//!
//! The runs are read each time the view is drawn.

use std::path::PathBuf;

use anyhow::{Result, ensure};
use viewer_core::axes::Scale;
use viewer_core::compare::{self, Against, DifferenceRequest, Norms, Origin};
use viewer_core::producer::Accuracy;
use viewer_core::request::ProfileRequest;
use viewer_core::scene::{AxisSettings, Cells, Curve, Font, Plot, Series, Size};

use crate::app::{FONT_FAMILY, FONT_SIZE, INTERVALS};
use crate::views::profile::{COLOURS, legend_names};

/// What a comparison view shows: one variable of a run at one output time, less that of the other
/// side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comparison {
    /// The output's name, the same in both runs.
    pub output: Box<str>,
    /// The number of the run's output time.
    pub number: u32,
    /// The variable's name.
    pub variable: Box<str>,
    /// The run's directory.
    pub run: Box<str>,
    /// The other run's directory; without one, the run's exact solution is subtracted.
    pub other: Option<Box<str>>,
}

impl Comparison {
    /// The plot of the difference in a scene of `size`, at most `samples` steps.
    ///
    /// # Errors
    ///
    /// A difference that [`compare::difference`] refuses, or cells too narrow for their edges to
    /// differ.
    pub fn plot(&self, size: Size, samples: u32) -> Result<Plot> {
        let against = self.other.as_ref();
        let answer = compare::difference(&DifferenceRequest {
            profile: ProfileRequest {
                run: PathBuf::from(&*self.run),
                output: self.output.clone(),
                number: self.number,
                variable: self.variable.clone(),
                samples,
            },
            against: against
                .map_or(Against::Producer, |other| Against::Run(PathBuf::from(&**other))),
        })?;
        let profile = answer.profile;
        let apart = profile.edges.is_sorted_by(|start, end| start < end);
        ensure!(apart, "the cells of {} are too narrow to draw", self.run);
        let name = format!("{}, t = {:?}", self.sides(&answer.origin), profile.moment.time);
        let cells = Cells { edges: profile.edges, averages: profile.values };
        let [colour, ..] = COLOURS;
        let Norms { mean, root_mean_square, largest } = answer.norms;
        let label = format!(
            "{}: L1 = {mean:.3e}, L2 = {root_mean_square:.3e}, L∞ = {largest:.3e}",
            self.variable
        );
        Ok(Plot {
            size,
            font: Font { family: FONT_FAMILY.to_owned(), size: FONT_SIZE },
            horizontal: AxisSettings {
                label: profile.axis.name().to_owned(),
                intervals: INTERVALS,
                scale: Scale::Linear,
            },
            vertical: AxisSettings { label, intervals: INTERVALS, scale: Scale::Linear },
            series: Box::new([Series { name, colour, curve: Curve::Steps(cells) }]),
        })
    }

    /// The two sides in the legend, as a subtraction: the run, and what `origin` says was taken
    /// from it.
    fn sides(&self, origin: &Origin) -> String {
        let runs: Vec<Box<str>> =
            [Some(&self.run), self.other.as_ref()].into_iter().flatten().cloned().collect();
        let mut names = legend_names(&runs).to_vec();
        match origin {
            Origin::Producer(Accuracy::Exact) => names.push("exact solution".into()),
            Origin::Producer(Accuracy::Quadrature { bound }) => {
                names.push(format!("solution within {bound:e}").into());
            }
            Origin::Run { .. } => {}
        }
        assert_eq!(names.len(), 2, "a difference has two sides");
        names.join(" − ")
    }
}

#[cfg(test)]
mod tests {
    use viewer_core::scene::{Curve, Item, Size};

    use super::Comparison;
    use crate::app::testing::Monospace;
    use crate::app::{Action, State, ViewKind};
    use crate::views::profile::COLOURS;
    use crate::views::profile::testing::{Change, Scratch};

    /// The size of the scenes that the tests plot in.
    const SIZE: Size = Size { width: 640.0, height: 400.0 };

    /// The comparison of `u` in the first output `field` of the run `one` with `other`, or with
    /// the exact solution.
    fn comparison(scratch: &Scratch, other: Option<&str>) -> Comparison {
        Comparison {
            output: "field".into(),
            number: 0,
            variable: "u".into(),
            run: scratch.run("one"),
            other: other.map(|run| scratch.run(run)),
        }
    }

    // Goal: the view draws the run's difference from another run, or from its exact solution, as
    // steps on the cells, one legend entry that names both sides and the time, and the three
    // norms. Method: the differences 3, -4, 0 and 0, whose norms are 7/4, 5/2 and 4 by hand, by
    // the action and in the scene; then the pulse [0.25, 0.5) at t = 0 on 4 cells, whose exact
    // averages are 0, 1, 0 and 0, against a run that holds 0, 1, 0 and 1: 1/4, 1/2 and 1.
    #[test]
    fn the_compare_view_shows_the_difference_and_its_norms() {
        let scratch = Scratch::new("compare");
        scratch.write("one", (0, 0.5), &[4.0, 1.0, 2.0, -3.0]);
        scratch.write("two", (0, 0.5), &[1.0, 5.0, 2.0, -3.0]);
        let open = Action::Compare(comparison(&scratch, Some("two")));
        let state = State::initial().after(&open).expect("a comparison");
        assert_eq!(state.view, ViewKind::Compare, "opening it shows it");
        let plot = state.compare.as_ref().expect("it is open").plot(SIZE, 640);
        let shown = plot.expect("the runs can be compared");
        assert_eq!(shown.series.len(), 1, "one series");
        let Curve::Steps(cells) = &shown.series[0].curve else {
            panic!("the difference is drawn as steps");
        };
        assert_eq!(*cells.averages, [3.0, -4.0, 0.0, 0.0], "one minus two");
        assert_eq!(*cells.edges, [0.0, 0.25, 0.5, 0.75, 1.0], "on the cells");
        assert_eq!(shown.horizontal.label, "x", "along the runs' axis");

        let scene = state.scene(&Monospace).expect("the window holds the scene");
        let texts = |content: &str| {
            let is_it = |item: &&Item| matches!(item, Item::Text(text) if text.content == content);
            scene.items.iter().filter(is_it).count()
        };
        assert_eq!(texts("one − two, t = 0.5"), 1, "one legend entry");
        assert_eq!(texts("u: L1 = 1.750e0, L2 = 2.500e0, L∞ = 4.000e0"), 1, "the norms");
        let drawn =
            |item: &&Item| matches!(item, Item::Polyline(line) if line.stroke.colour == COLOURS[0]);
        assert_eq!(scene.items.iter().filter(drawn).count(), 2, "the steps and the legend's line");

        scratch.write("one", (0, 0.0), &[0.0, 1.0, 0.0, 1.0]);
        let parameters = "[problem.parameters]\nmesh.boundary = \"periodic\"\n\
                          advection.speed = 1e0\nadvection.profile = \"pulse\"\n\
                          advection.pulse_start = 2.5e-1\nadvection.pulse_end = 5e-1\n";
        scratch.reindex("one", &[Change { old: "[problem.parameters]\n", new: parameters }]);
        let exact = comparison(&scratch, None).plot(SIZE, 640).expect("the producer covers it");
        assert_eq!(exact.series[0].name, "one − exact solution, t = 0.0", "both sides");
        let norms = "u: L1 = 2.500e-1, L2 = 5.000e-1, L∞ = 1.000e0";
        assert_eq!(exact.vertical.label, norms, "the norms against the exact solution");
    }

    // Goal: what cannot be shown is an error with its reason: no comparison is open, a time that
    // the other run does not have, and cells whose edges are the same number.
    #[test]
    fn a_comparison_that_cannot_be_shown_is_refused() {
        let scratch = Scratch::new("compare-refused");
        let view = Action::View(ViewKind::Compare);
        let closed = State::initial().after(&view).expect("a view").scene(&Monospace);
        let message = closed.expect_err("nothing to compare").to_string();
        assert!(message.contains("no comparison is open"), "{message}");
        scratch.write("one", (0, 0.5), &[1.0, 2.0, 3.0, 4.0]);
        scratch.write("two", (0, 0.25), &[1.0, 2.0, 3.0, 4.0]);
        let refusal = |other: &str| {
            let refused = comparison(&scratch, Some(other)).plot(SIZE, 640);
            format!("{:#}", refused.expect_err("it is refused"))
        };
        assert!(refusal("two").contains("at t = 0.5"), "{}", refusal("two"));
        let bounds = [
            Change { old: "lower.x = 0e0", new: "lower.x = 1e0" },
            Change { old: "upper.x = 1e0", new: "upper.x = 1.0000000000000002e0" },
        ];
        scratch.reindex("one", &bounds);
        assert!(refusal("one").contains("too narrow to draw"), "{}", refusal("one"));
    }
}
