//! The convergence view: the error against N, with the fitted order (ADR-20261217-0004, point 10).
//!
//! A [`Study`] names runs of one problem at several resolutions. Each run's error against its exact
//! solution ([`viewer_core::convergence`]) is a point of a line on logarithmic axes, one line for
//! each of the norms L1, L2 and L∞, and the legend gives the order p of the power law C · N⁻ᵖ
//! fitted to it. On these axes such a law is a straight line, so a line that bends has no one
//! order. The runs have to be of one scheme too, which the view does not check.
//!
//! The runs are read each time the view is drawn.

use std::path::PathBuf;

use anyhow::Result;
use viewer_core::axes::Scale;
use viewer_core::convergence::{ConvergenceRequest, Norm, convergence};
use viewer_core::scene::{AxisSettings, Curve, Font, Plot, Sample, Series, Size};

use crate::app::{FONT_FAMILY, FONT_SIZE, INTERVALS};
use crate::views::profile::COLOURS;

/// What a convergence view shows: the errors of one variable at one time, of each of the runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Study {
    /// The output's name, the same in every run.
    pub output: Box<str>,
    /// The number of the first run's output time. The other runs are taken at the same time.
    pub number: u32,
    /// The variable's name.
    pub variable: Box<str>,
    /// The runs' directories, in any order.
    pub runs: Box<[Box<str>]>,
}

impl Study {
    /// The plot of the errors against N in a scene of `size`.
    ///
    /// # Errors
    ///
    /// Runs that [`convergence`] refuses.
    pub fn plot(&self, size: Size) -> Result<Plot> {
        let answer = convergence(&ConvergenceRequest {
            runs: self.runs.iter().map(|run| PathBuf::from(&**run)).collect(),
            output: self.output.clone(),
            number: self.number,
            variable: self.variable.clone(),
        })?;
        let fitted = Norm::ALL.into_iter().zip(answer.orders).zip(COLOURS);
        let series: Box<[Series]> = fitted
            .map(|((norm, order), colour)| {
                let points = answer.points(norm);
                assert!(points.len() >= 2, "an order is fitted to two errors at least");
                let samples = points.iter().map(|point| Sample {
                    abscissa: f64::from(point.cells.value()),
                    ordinate: point.error,
                });
                let name = format!("{}, order {order:.3}", norm.name());
                Series { name, colour, curve: Curve::Line(samples.collect()) }
            })
            .collect();
        assert_eq!(series.len(), Norm::ALL.len(), "a series for each norm");
        let label = format!("error of {} at t = {:?}", self.variable, answer.time);
        Ok(Plot {
            size,
            font: Font { family: FONT_FAMILY.to_owned(), size: FONT_SIZE },
            horizontal: AxisSettings {
                label: "N".to_owned(),
                intervals: INTERVALS,
                scale: Scale::Logarithmic,
            },
            vertical: AxisSettings { label, intervals: INTERVALS, scale: Scale::Logarithmic },
            series,
        })
    }
}

/// Runs with errors that are known, for the tests of several modules.
#[cfg(test)]
pub(crate) mod testing {
    use super::Study;
    use crate::views::profile::testing::{Change, Scratch};

    /// The parameters of the pulse [0.25, 0.5), whose exact averages at t = 0 are 0 and 1.
    const PULSE: Change = Change {
        old: "[problem.parameters]\n",
        new: "[problem.parameters]\nmesh.boundary = \"periodic\"\nadvection.speed = 1e0\n\
              advection.profile = \"pulse\"\nadvection.pulse_start = 2.5e-1\n\
              advection.pulse_end = 5e-1\n",
    };

    /// Writes a run of the pulse at t = 0 for each of `counts`, its cells and its name. The first
    /// cell is too high by 1/N, so that the errors in L1, L2 and L∞ are N⁻², N^-1.5 and N⁻¹.
    pub(crate) fn write_pulses(scratch: &Scratch, counts: &[u32]) {
        assert!(!counts.is_empty(), "a test writes runs");
        for &cells in counts {
            assert!(cells.is_multiple_of(4), "the pulse's ends are edges of cells");
            let quarter = cells.div_euclid(4);
            let mut averages: Vec<f64> = (0..cells)
                .map(|cell| if (quarter..2 * quarter).contains(&cell) { 1.0 } else { 0.0 })
                .collect();
            averages[0] = 1.0 / f64::from(cells);
            let run = cells.to_string();
            scratch.write(&run, (0, 0.0), &averages);
            scratch.reindex(&run, &[PULSE]);
        }
    }

    /// The study of `u` in the first output `field` of `runs`.
    pub(crate) fn study(scratch: &Scratch, runs: &[&str]) -> Study {
        let directories = runs.iter().map(|run| scratch.run(run)).collect();
        Study { output: "field".into(), number: 0, variable: "u".into(), runs: directories }
    }
}

#[cfg(test)]
mod tests {
    use viewer_core::axes::Scale;
    use viewer_core::scene::{Curve, Item, Point, Scene, Size};

    use super::testing::{study, write_pulses};
    use crate::app::testing::Monospace;
    use crate::app::{Action, State, ViewKind};
    use crate::views::profile::COLOURS;
    use crate::views::profile::testing::Scratch;

    /// The scene's size that the tests plot in.
    const SIZE: Size = Size { width: 640.0, height: 400.0 };

    /// The points of the series that `scene` draws in the colour of the norm at `position`; its
    /// sample in the legend, of the same colour, is drawn after it.
    fn drawn(scene: &Scene, position: usize) -> &[Point] {
        let colour = COLOURS[position];
        let line = scene.items.iter().find_map(|item| match item {
            Item::Polyline(line) if line.stroke.colour == colour => Some(&line.points),
            Item::Polyline(_)
            | Item::Markers(_)
            | Item::Rectangle(_)
            | Item::Raster(_)
            | Item::Text(_) => None,
        });
        line.expect("the norm's line")
    }

    // Goal: the view draws each norm's error against N on logarithmic axes, from the fewest cells
    // to the most, and gives the fitted order in the legend. Method: runs of 8, 16 and 32 cells,
    // named out of order, whose errors by hand are N⁻², N^-1.5 and N⁻¹; in the scene the ticks are
    // powers of ten, and the points of each norm, whose N doubles from one to the next, are evenly
    // spaced on a straight line, as they would not be on linear axes.
    #[test]
    fn the_convergence_view_plots_error_against_n_on_log_axes() {
        let scratch = Scratch::new("convergence");
        write_pulses(&scratch, &[8, 16, 32]);
        let open = Action::Convergence(study(&scratch, &["32", "8", "16"]));
        let state = State::initial().after(&open).expect("a convergence");
        assert_eq!(state.view, ViewKind::Convergence, "opening it shows it");
        let plot = state.convergence.as_ref().expect("it is open").plot(SIZE);
        let shown = plot.expect("the runs have an order");
        assert_eq!(shown.horizontal.scale, Scale::Logarithmic, "N's axis");
        assert_eq!(shown.vertical.scale, Scale::Logarithmic, "the error's axis");
        assert_eq!(shown.horizontal.label, "N", "the cells");
        assert_eq!(shown.vertical.label, "error of u at t = 0.0", "the variable and the time");
        let names: Vec<&str> = shown.series.iter().map(|series| &*series.name).collect();
        assert_eq!(names, ["L1, order 2.000", "L2, order 1.500", "L∞, order 1.000"], "orders");
        let Curve::Line(samples) = &shown.series[2].curve else {
            panic!("the errors are drawn as a line");
        };
        let errors: Vec<(f64, f64)> =
            samples.iter().map(|sample| (sample.abscissa, sample.ordinate)).collect();
        assert_eq!(errors, [(8.0, 0.125), (16.0, 0.0625), (32.0, 0.031_25)], "L∞ against N");

        let scene = state.scene(&Monospace).expect("the window holds the scene");
        let texts = |content: &str| {
            let is_it = |item: &&Item| matches!(item, Item::Text(text) if text.content == content);
            scene.items.iter().filter(is_it).count()
        };
        for tick in ["10", "100", "0.0001", "0.001", "0.01", "0.1"] {
            assert_eq!(texts(tick), 1, "a tick at {tick}");
        }
        assert_eq!(texts("L1, order 2.000"), 1, "one legend entry");
        for position in 0..3 {
            let &[first, middle, last] = drawn(&scene, position) else {
                panic!("a point for each run");
            };
            let across = f64::midpoint(first.left, last.left);
            let down = f64::midpoint(first.top, last.top);
            assert!((middle.left - across).abs() <= 1.0e-9, "N doubles: {middle:?}");
            assert!((middle.top - down).abs() <= 1.0e-9, "a power law is straight: {middle:?}");
            assert!(first.left < last.left, "more cells lie to the right");
            assert!(first.top < last.top, "a smaller error lies lower");
        }
    }

    // Goal: what cannot be shown is an error with its reason: no convergence is open, or runs of
    // one resolution alone.
    #[test]
    fn a_convergence_that_cannot_be_shown_is_refused() {
        let view = Action::View(ViewKind::Convergence);
        let closed = State::initial().after(&view).expect("a view").scene(&Monospace);
        let message = closed.expect_err("no runs").to_string();
        assert!(message.contains("no convergence is open"), "{message}");
        let scratch = Scratch::new("convergence-refused");
        write_pulses(&scratch, &[8]);
        let error = study(&scratch, &["8"]).plot(SIZE).expect_err("one resolution");
        assert!(error.to_string().contains("at least 2 resolutions"), "{error}");
    }
}
