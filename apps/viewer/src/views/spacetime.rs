//! The space-time view: the diagram u(x, t) (ADR-20261217-0004, point 10).
//!
//! A [`Diagram`] names a run's output and a variable. The view draws the run's profile at each of
//! the output's times as a row of a raster, the first at the bottom, with a colourbar
//! ([`viewer_core::spacetime`]). Each row has at most one sample per logical pixel of the window's
//! width.
//!
//! The run is read each time the view is drawn.

use std::path::PathBuf;

use anyhow::Result;
use viewer_core::scene::{Font, MeasureText, Scene, Size};
use viewer_core::spacetime::{SpaceTimeRequest, Style, lay_out, space_time};

use crate::app::{FONT_FAMILY, FONT_SIZE, INTERVALS};

/// What a space-time view shows: one variable of a run at every time of an output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagram {
    /// The output's name.
    pub output: Box<str>,
    /// The variable's name.
    pub variable: Box<str>,
    /// The run's directory.
    pub run: Box<str>,
}

impl Diagram {
    /// The scene of the diagram, as large as `size`, with at most `samples` samples a row and its
    /// text measured by `measure`.
    ///
    /// # Errors
    ///
    /// A run that [`space_time`] refuses, such as one that is not 1D, or a diagram that
    /// [`lay_out`] does, such as one in too small a scene.
    pub fn scene<M: MeasureText>(&self, size: Size, samples: u32, measure: &M) -> Result<Scene> {
        assert!(samples > 0, "a row has a sample");
        let answer = space_time(&SpaceTimeRequest {
            run: PathBuf::from(&*self.run),
            output: self.output.clone(),
            variable: self.variable.clone(),
            samples,
        })?;
        assert!(!answer.rows.is_empty(), "a listed output holds a finished time");
        let font = Font { family: FONT_FAMILY.to_owned(), size: FONT_SIZE };
        lay_out(&answer, &Style { size, font, intervals: INTERVALS }, measure)
    }
}

#[cfg(test)]
mod tests {
    use viewer_core::scene::{Item, Raster, Scene};

    use super::Diagram;
    use crate::app::testing::Monospace;
    use crate::app::{Action, State, ViewKind};
    use crate::views::profile::testing::{Change, Scratch};

    /// The diagram of `u` in the output `field` of the run `one`.
    fn diagram(scratch: &Scratch) -> Diagram {
        Diagram { output: "field".into(), variable: "u".into(), run: scratch.run("one") }
    }

    /// How many texts of `scene` read `content`.
    fn texts(scene: &Scene, content: &str) -> usize {
        let is_it = |item: &&Item| matches!(item, Item::Text(text) if text.content == content);
        scene.items.iter().filter(is_it).count()
    }

    // Goal: the view draws a raster with a pixel for each cell at each output time, and right of
    // it a colourbar of the 256 colours, with the times, the values and the names of the axes and
    // the variable. Method: a run of 4 cells, opened by the action, with outputs at times that
    // are no label of the horizontal axis or the colourbar.
    #[test]
    fn the_space_time_view_draws_a_raster_and_a_colourbar() {
        let scratch = Scratch::new("spacetime");
        for (number, time) in [(0, 0.125), (1, 0.375), (2, 0.875)] {
            let rising = f64::from(number);
            scratch.write("one", (number, time), &[rising, 1.0, 2.0 - rising, 0.0]);
        }
        let open = Action::SpaceTime(diagram(&scratch));
        let state = State::initial().after(&open).expect("a diagram");
        assert_eq!(state.view, ViewKind::SpaceTime, "opening it shows it");
        let scene = state.scene(&Monospace).expect("the window holds the scene");
        let rasters: Vec<&Raster> = scene
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Raster(raster) => Some(raster),
                Item::Polyline(_) | Item::Markers(_) | Item::Rectangle(_) | Item::Text(_) => None,
            })
            .collect();
        let [raster, bar] = rasters[..] else { panic!("a raster and a colourbar") };
        assert_eq!(raster.pixels.dimensions(), (4, 3), "four cells at three times");
        assert_eq!(bar.pixels.dimensions(), (1, 256), "every colour");
        assert!(raster.area.right() < bar.area.left, "the bar is right of the raster");
        // The first time's row, whose lowest value is 0 and whose highest is 2, is at the bottom.
        for (column, colour) in [(0, 255), (2, 0)] {
            let expected = bar.pixels.get_pixel(0, colour);
            assert_eq!(raster.pixels.get_pixel(column, 2), expected, "column {column}");
        }
        for content in ["0.125", "0.375", "0.875"] {
            assert_eq!(texts(&scene, content), 1, "the time {content} has a tick");
        }
        for content in ["1.5", "2.0"] {
            assert_eq!(texts(&scene, content), 1, "the value {content} has a tick at the bar");
        }
        for name in ["x", "u", "t, a row per output"] {
            assert_eq!(texts(&scene, name), 1, "{name} is named");
        }
    }

    // Goal: what cannot be shown is an error with its reason: no diagram is open, and a run that
    // is not 1D.
    #[test]
    fn a_diagram_that_cannot_be_shown_is_refused() {
        let view = Action::View(ViewKind::SpaceTime);
        let closed = State::initial().after(&view).expect("a view").scene(&Monospace);
        let message = closed.expect_err("no run").to_string();
        assert!(message.contains("no space-time diagram is open"), "{message}");
        let scratch = Scratch::new("spacetime-refused");
        scratch.write("one", (0, 0.0), &[1.0, 2.0, 3.0, 4.0]);
        // Each change is of the mesh's cells and of the block's.
        let square = [
            Change { old: "cells.x = 4", new: "cells.x = 2" },
            Change { old: "cells.y = 1", new: "cells.y = 2" },
        ];
        scratch.reindex("one", &square);
        let open = Action::SpaceTime(diagram(&scratch));
        let state = State::initial().after(&open).expect("a diagram");
        let error = format!("{:#}", state.scene(&Monospace).expect_err("a 2D run"));
        assert!(error.contains("one active axis, and this one has 2: [x, y]"), "{error}");
    }
}
