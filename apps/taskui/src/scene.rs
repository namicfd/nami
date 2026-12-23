//! What a window shows of a board: its visible elements, each at its place.
//!
//! The gpui view draws exactly these elements and the text snapshot names exactly these, so an
//! agent that reads the snapshot knows what is on the picture. Places are whole logical pixels,
//! so that an edge never falls between two.

use task_model::State;

use crate::app::View;
use crate::board::{self, Board, Rect};
use crate::headless::WindowSize;

/// The elements that a window shows, in drawing order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scene {
    /// The elements that lie in the window, or partly so.
    pub elements: Vec<Element>,
    /// The zoom in percent, by which the text grows too.
    pub zoom: u16,
}

/// One visible element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    /// Its stable ID: the plan's name for a lane's heading, the task's ID for a card.
    pub identifier: String,
    /// What it is.
    pub kind: Kind,
    /// The text it shows: a lane's heading, or the state on a card, below the task's ID.
    pub text: String,
    /// Where it sits.
    pub area: Area,
}

/// What an element is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// The heading of a plan's lane.
    Lane,
    /// A task's card.
    Card {
        /// The task's state, whose colour the card's edge has.
        state: State,
        /// True for the selected task.
        selected: bool,
    },
}

/// A visible rectangle in logical pixels, from the window's top left corner. One that begins
/// left of the window or above it has a negative distance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    /// The distance from the window's left edge.
    pub left: i16,
    /// The distance from the window's top edge.
    pub top: i16,
    /// The width.
    pub width: u16,
    /// The height.
    pub height: u16,
}

impl Scene {
    /// What a window of `window`'s size shows of `board` in the view `view`.
    #[must_use]
    pub fn new(board: Board, view: &View, window: WindowSize) -> Self {
        assert!(view.zoom > 0, "a zoom is positive");
        let mut elements = Vec::new();
        for (lane, index) in board.lanes.into_iter().zip(0_u16..) {
            let folded = view.folded.contains(&lane.plan);
            let title = if folded {
                format!("{}: {} folded", lane.plan, lane.cards.len())
            } else {
                lane.plan.clone()
            };
            let heading = visible(Board::heading(index), view, window);
            elements.extend(heading.map(|area| Element {
                identifier: lane.plan,
                kind: Kind::Lane,
                text: title,
                area,
            }));
            let cards = lane.cards.into_iter().zip(0_u16..).filter(|_| !folded);
            elements.extend(cards.filter_map(|(card, row)| {
                let area = visible(Board::card(index, row), view, window)?;
                let text = board::state_text(&card.state);
                let selected = view.selected.as_ref() == Some(&card.task);
                let kind = Kind::Card { state: card.state, selected };
                Some(Element { identifier: card.task, kind, text, area })
            }));
        }
        Self { elements, zoom: view.zoom }
    }

    /// True if a whole card lies in the window of `window`'s size, so that its render has more
    /// than one colour.
    #[must_use]
    pub fn shows_a_whole_card(&self, window: WindowSize) -> bool {
        self.elements.iter().any(|element| {
            let Area { left, top, width, height } = element.area;
            matches!(element.kind, Kind::Card { .. })
                && left >= 0
                && top >= 0
                && i32::from(left) + i32::from(width) <= i32::from(window.width)
                && i32::from(top) + i32::from(height) <= i32::from(window.height)
        })
    }
}

/// Where `place`, a rectangle of the board, sits in a window of `window`'s size; `None` if the
/// window shows no part of it.
fn visible(place: Rect, view: &View, window: WindowSize) -> Option<Area> {
    // The edges are scaled, not the lengths, so that rounding moves each edge by less
    // than a pixel and never adds up.
    let scaled = |length: u32| {
        let grown = length * u32::from(view.zoom);
        i32::try_from(grown.div_euclid(u32::from(board::FULL_SIZE))).expect("a board fits an i32")
    };
    let span = |start: u16, length: u16, moved: i32, side: u16| {
        let first = scaled(u32::from(start)) + moved;
        let end = scaled(u32::from(start) + u32::from(length)) + moved;
        assert!(first < end, "an element is not empty: {place:?}");
        let shown = first < i32::from(side) && end > 0;
        shown.then(|| {
            let begin = i16::try_from(first).expect("a visible element begins near the window");
            let extent = u16::try_from(end - first).expect("an element is smaller than a u16");
            (begin, extent)
        })
    };
    let (left, width) = span(place.left, place.width, view.pan.left, window.width)?;
    let (top, height) = span(place.top, place.height, view.pan.top, window.height)?;
    Some(Area { left, top, width, height })
}

#[cfg(test)]
mod tests {
    use super::{Area, Kind, Scene};
    use crate::app::testing::state;
    use crate::app::{Action, Pan, WINDOW};
    use crate::headless::WindowSize;

    /// The ID, text and area of each element of `scene`.
    fn placed(scene: &Scene) -> Vec<(&str, &str, Area)> {
        let elements = scene.elements.iter();
        elements.map(|one| (one.identifier.as_str(), one.text.as_str(), one.area)).collect()
    }

    // Goal: a folded lane shows its heading, with the number of its tasks, and none of its
    // cards, and the other lanes stay in their places.
    #[test]
    fn a_folded_lane_shows_only_its_heading() {
        let folded = state().after(&Action::ToggleLane("alpha".to_owned())).expect("a plan");
        let expected = [
            ("alpha", "alpha: 3 folded", Area { left: 16, top: 16, width: 260, height: 28 }),
            ("beta", "beta", Area { left: 292, top: 16, width: 260, height: 28 }),
            ("b-ready", "ready", Area { left: 292, top: 52, width: 260, height: 48 }),
        ];
        assert_eq!(placed(&folded.scene(WINDOW)), expected, "one heading for alpha");
    }

    // Goal: zoom scales the board from its top left corner and pan then moves it, by whole
    // pixels, and an element is shown exactly while a pixel of it is in the window. Method: the
    // places at half size worked out by hand; then a window whose right and bottom edges, and
    // pans whose left and top edges, just touch a card and just miss it.
    #[test]
    fn zoom_and_pan_place_the_elements() {
        let half = state().after(&Action::Zoom(50)).expect("a zoom");
        let moved = half.after(&Action::Pan(Pan { left: -10, top: 5 })).expect("a pan");
        let scene = moved.scene(WINDOW);
        let expected = Area { left: 136, top: 31, width: 130, height: 24 };
        assert_eq!(placed(&scene).last(), Some(&("b-ready", "ready", expected)), "half size");
        let shows = |pan: Pan, window: WindowSize| {
            let panned = state().after(&Action::Pan(pan)).expect("a pan").scene(window);
            panned.elements.iter().any(|element| element.identifier == "b-ready")
        };
        let still = Pan { left: 0, top: 0 };
        assert!(shows(still, WindowSize { width: 293, height: 53 }), "its first pixel");
        assert!(!shows(still, WindowSize { width: 292, height: 53 }), "left of it");
        assert!(!shows(still, WindowSize { width: 293, height: 52 }), "above it");
        assert!(shows(Pan { left: -551, top: -99 }, WINDOW), "its last pixel");
        assert!(!shows(Pan { left: -552, top: -99 }, WINDOW), "right of it");
        assert!(!shows(Pan { left: -551, top: -100 }, WINDOW), "below it");
    }

    // Goal: only the selected task's card is selected.
    #[test]
    fn one_card_is_selected() {
        let shown = state().after(&Action::Select("a-held".to_owned())).expect("a task");
        let scene = shown.scene(WINDOW);
        let chosen = |kind: &Kind| matches!(kind, Kind::Card { selected: true, .. });
        let elements = scene.elements.iter().filter(|element| chosen(&element.kind));
        let names: Vec<&str> = elements.map(|element| element.identifier.as_str()).collect();
        assert_eq!(names, ["a-held"], "the selected card");
    }

    // Goal: a scene has a whole card only while one lies in the window on all four sides, and a
    // lane's heading does not count.
    #[test]
    fn a_whole_card_lies_in_the_window() {
        let whole = |pan: Pan, window: WindowSize| {
            state()
                .after(&Action::Pan(pan))
                .expect("a pan")
                .scene(window)
                .shows_a_whole_card(window)
        };
        let still = Pan { left: 0, top: 0 };
        let tight = WindowSize { width: 276, height: 100 };
        assert!(whole(still, tight), "the first card fits exactly");
        assert!(!whole(still, WindowSize { width: 275, ..tight }), "its right side is cut");
        assert!(!whole(still, WindowSize { height: 99, ..tight }), "its bottom is cut");
        assert!(whole(Pan { left: -16, top: -52 }, tight), "at the window's corner");
        assert!(!whole(Pan { left: -17, top: -52 }, tight), "its left side is cut");
        assert!(!whole(Pan { left: -16, top: -53 }, tight), "its top is cut");
    }
}
