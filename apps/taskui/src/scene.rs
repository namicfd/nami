//! What a window shows of a board: its visible elements, each at its place.
//!
//! The gpui view draws exactly these elements and the text snapshot names exactly these, so an
//! agent that reads the snapshot knows what is on the picture. Places are whole logical pixels,
//! so that an edge never falls between two.

use std::collections::BTreeSet;

use task_model::State;

use crate::app::{Pan, Point, Theme, View};
use crate::board;
use crate::chart::{Chart, ChartLane, Corner, Edge, Frame, Hidden};
use crate::details::Line;
use crate::headless::WindowSize;

/// The width of the details, in logical pixels; in a window less than twice as wide, half of it.
/// The zoom does not change it.
const DETAILS_WIDTH: u16 = 380;

/// The height of the status line at the window's bottom, in logical pixels. The zoom does not
/// change it.
const STATUS_HEIGHT: u16 = 28;

/// The ID of the status line.
const STATUS: &str = "status";

/// How far outside the window an edge's corners are kept, in logical pixels: farther than its line
/// is thick and its turns are round at any zoom, so that nothing of either shows.
const MARGIN: i32 = 64;

/// The longest side of a window that a scene is made for, in logical pixels: an `i16` holds each
/// place in it, and those up to `MARGIN` past it.
pub const WINDOW_SIDE_MAX: u16 = 32_000;

/// The elements that a window shows, in drawing order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scene {
    /// The elements that lie in the window, or partly so: the edges, then each lane's heading and
    /// cards, then the status line and the details over them.
    pub elements: Vec<Element>,
    /// The line below each lane's heading, as wide as the lane, where the window shows it. It
    /// tells nothing that the heading does not, so it is no element.
    pub rulings: Vec<Area>,
    /// The zoom in percent, by which the text of the board grows too.
    pub zoom: u16,
    /// The colours.
    pub theme: Theme,
}

/// What stands out in a scene, or lies over the board.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Highlights {
    /// The IDs of the tasks that stay bright while the other cards are dimmed; `None` if nothing
    /// is dimmed.
    pub bright: Option<BTreeSet<String>>,
    /// The IDs along the critical path while that is what stays bright: of the edges, only its
    /// steps then do. `None` if each edge between two bright tasks does.
    pub path: Option<Vec<String>>,
    /// The selection, if any.
    pub focus: Option<Focus>,
    /// The text of the status line, if there is one.
    pub status: Option<String>,
}

/// What a selection adds to a scene.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Focus {
    /// The ID of the selected task.
    pub task: String,
    /// Its state.
    pub state: State,
    /// Every line of its details.
    pub details: Vec<Line>,
}

/// One visible element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    /// Its stable ID: the plan's name for a lane's heading, the task's ID for a card and for the
    /// details, `<dependency>-><dependent>` for an edge, and `status` for the status line.
    pub identifier: String,
    /// What it is.
    pub kind: Kind,
    /// The text it shows: a lane's heading, the state on a card, below the task's ID, the status
    /// line's text or the lines of the details. An edge has none.
    pub text: String,
    /// Where it sits; for an edge, the box around the part of it in the window.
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
        /// True for a task that a refresh changed and that was not selected since.
        changed: bool,
        /// How it stands out.
        emphasis: Emphasis,
    },
    /// The line from a task's card to that of a task that waits for it.
    Edge {
        /// Its corners in the window. One far outside is moved closer, which does not show.
        route: Vec<Spot>,
        /// How it stands out.
        emphasis: Emphasis,
    },
    /// The line at the window's bottom that tells of a search, the critical path and refreshes.
    Status,
    /// The side panel with the selected task's details.
    Details(Details),
}

/// What the side panel shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Details {
    /// The selected task's state, whose colour its line has.
    pub state: State,
    /// The lines, from the first one that is not scrolled out.
    pub lines: Vec<Line>,
}

/// How a card or an edge stands out while some tasks are highlighted: those that a search finds,
/// the critical path, or the selected task's chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Emphasis {
    /// Nothing is highlighted.
    Plain,
    /// It belongs to what is highlighted.
    Chained,
    /// It does not.
    Dimmed,
}

/// A point in logical pixels, from the window's top left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spot {
    /// The distance from the window's left edge.
    pub left: i16,
    /// The distance from the window's top edge.
    pub top: i16,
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

/// The part of the window that shows the board, and how the board is moved and scaled there.
#[derive(Debug, Clone, Copy)]
struct Viewport {
    /// Its size, from the window's top left corner.
    size: WindowSize,
    /// How far the board is moved.
    pan: Pan,
    /// The zoom in percent.
    zoom: u16,
}

impl Scene {
    /// What a window of `window`'s size shows of `chart` in the view `view`, with the `highlights`
    /// of the view.
    #[must_use]
    pub fn new(chart: &Chart, view: &View, highlights: Highlights, window: WindowSize) -> Self {
        let Highlights { bright, path, focus, status } = highlights;
        assert!(view.zoom > 0, "a zoom is positive");
        let longest = window.width.max(window.height);
        assert!(longest <= WINDOW_SIDE_MAX, "a window is not {longest} pixels long");
        let selected = focus.as_ref().map(|focused| &focused.task);
        assert_eq!(selected, view.selected.as_ref(), "the focus is on the selected task");
        let panel = focus.as_ref().map_or(0, |_| DETAILS_WIDTH.min(window.width.div_euclid(2)));
        // The details cover the board, so what lies only behind them is not visible.
        let size = WindowSize { width: window.width - panel, ..window };
        let viewport = Viewport { size, pan: view.pan, zoom: view.zoom };
        let chained = |edge: &Edge| {
            emphasis(bright.as_ref(), |names| {
                let both = names.contains(&edge.dependency) && names.contains(&edge.dependent);
                both && path.as_ref().is_none_or(|tasks| is_step(tasks, edge))
            })
        };
        let mut elements = edges(chart, view, viewport, chained);
        for lane in &chart.lanes {
            elements.extend(lane_elements(lane, view, bright.as_ref(), viewport));
        }
        let rulings = chart.lanes.iter().filter_map(|lane| viewport.ruling(lane)).collect();
        elements.extend(status.and_then(|text| status_line(text, size)));
        elements.extend(focus.and_then(|focused| {
            let left = i16::try_from(size.width).expect("the panel begins in the window");
            let area = Area { left, top: 0, width: panel, height: window.height };
            details(view, focused, area)
        }));
        Self { elements, rulings, zoom: view.zoom, theme: view.theme }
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

    /// True if `place` lies on the details.
    #[must_use]
    pub fn on_details(&self, place: Point) -> bool {
        let mut elements = self.elements.iter();
        elements.any(|one| matches!(one.kind, Kind::Details(_)) && one.area.contains(place))
    }

    /// True if `place` lies on what covers the board: the details or the status line.
    #[must_use]
    pub fn is_covered(&self, place: Point) -> bool {
        let mut elements = self.elements.iter();
        let status =
            elements.any(|one| matches!(one.kind, Kind::Status) && one.area.contains(place));
        status || self.on_details(place)
    }
}

impl Area {
    /// True if `place` lies in it.
    #[must_use]
    pub fn contains(self, place: Point) -> bool {
        let within = |start: i16, length: u16, spot: i32| {
            spot.checked_sub(start.into()).is_some_and(|far| (0..i32::from(length)).contains(&far))
        };
        within(self.left, self.width, place.left) && within(self.top, self.height, place.top)
    }
}

/// How something that belongs to the tasks `bright`, or not, stands out.
fn emphasis(
    bright: Option<&BTreeSet<String>>,
    chained: impl Fn(&BTreeSet<String>) -> bool,
) -> Emphasis {
    match bright {
        None => Emphasis::Plain,
        Some(names) if chained(names) => Emphasis::Chained,
        Some(_) => Emphasis::Dimmed,
    }
}

/// True if `edge` joins two tasks that follow each other in `path`.
fn is_step(path: &[String], edge: &Edge) -> bool {
    path.iter()
        .zip(path.iter().skip(1))
        .any(|(one, next)| *one == edge.dependency && *next == edge.dependent)
}

/// The visible edges of `chart`, which stand out as `chained` says, the highlighted ones after the
/// others, so that they lie on top. An edge of a card in a folded lane is hidden with it.
fn edges(
    chart: &Chart,
    view: &View,
    viewport: Viewport,
    chained: impl Fn(&Edge) -> Emphasis,
) -> Vec<Element> {
    let folded = chart.lanes.iter().filter(|lane| view.folded.contains(&lane.plan));
    let hidden: BTreeSet<&str> =
        folded.flat_map(|lane| &lane.cards).map(|(card, _)| card.task.as_str()).collect();
    let shown = chart.edges.iter().filter(|edge| {
        !hidden.contains(edge.dependency.as_str()) && !hidden.contains(edge.dependent.as_str())
    });
    let drawn = shown.filter_map(|edge| {
        let Edge { dependency, dependent, route } = edge;
        let area = viewport.edge_area(route)?;
        let corners = route.iter().map(|&corner| viewport.spot(corner)).collect();
        let kind = Kind::Edge { route: corners, emphasis: chained(edge) };
        let identifier = format!("{dependency}->{dependent}");
        Some(Element { identifier, kind, text: String::new(), area })
    });
    let (on_top, mut others): (Vec<Element>, Vec<Element>) = drawn.partition(|element| {
        matches!(element.kind, Kind::Edge { emphasis: Emphasis::Chained, .. })
    });
    others.extend(on_top);
    others
}

/// The heading of `lane` and, unless `view` folds it, its cards, as far as they are visible.
fn lane_elements(
    lane: &ChartLane,
    view: &View,
    bright: Option<&BTreeSet<String>>,
    viewport: Viewport,
) -> Vec<Element> {
    let folded = view.folded.contains(&lane.plan);
    let cards = u32::try_from(lane.cards.len()).expect("a chart holds at most CELLS_MAX² cards");
    let heading = viewport.area(lane.heading).map(|area| Element {
        identifier: lane.plan.clone(),
        kind: Kind::Lane,
        text: heading_text(lane, if folded { cards } else { 0 }),
        area,
    });
    let elements = lane.cards.iter().filter(|_| !folded).filter_map(|(card, place)| {
        let area = viewport.area(*place)?;
        let selected = view.selected.as_ref() == Some(&card.task);
        let changed = view.changed.contains(&card.task);
        let stands = emphasis(bright, |names| names.contains(&card.task));
        let kind = Kind::Card { state: card.state.clone(), selected, changed, emphasis: stands };
        let state = board::state_text(&card.state);
        Some(Element { identifier: card.task.clone(), kind, text: state, area })
    });
    heading.into_iter().chain(elements).collect()
}

/// The heading of `lane`, of which `folded` cards are folded: its plan, and how many of its tasks
/// have no card, as in `guardrails: 3 done`.
fn heading_text(lane: &ChartLane, folded: u32) -> String {
    let Hidden { done, later } = lane.hidden;
    let counts = [(folded, "folded"), (done, "done"), (later, "later")];
    let parts: Vec<String> = counts
        .into_iter()
        .filter(|&(count, _)| count > 0)
        .map(|(count, word)| format!("{count} {word}"))
        .collect();
    if parts.is_empty() {
        return lane.plan.clone();
    }
    format!("{}: {}", lane.plan, parts.join(", "))
}

/// The status line with `text` at the bottom of the board's part of the window, which has the size
/// `size`; `None` in a window too small for it.
fn status_line(text: String, size: WindowSize) -> Option<Element> {
    assert!(!text.is_empty(), "a status line says something");
    let above = size.height.checked_sub(STATUS_HEIGHT)?;
    // #[gamma::skip(try.propagate_to_unwrap, reason = "WINDOW_SIDE_MAX fits an i16")]
    let top = i16::try_from(above).ok()?;
    let area = Area { left: 0, top, width: size.width, height: STATUS_HEIGHT };
    let shown = Element { identifier: STATUS.to_owned(), kind: Kind::Status, text, area };
    (size.width > 0).then_some(shown)
}

/// The details of `focus` in the panel `area`; `None` in a window too small for a panel.
fn details(view: &View, focus: Focus, area: Area) -> Option<Element> {
    if area.width == 0 || area.height == 0 {
        return None;
    }
    let lines: Vec<Line> = focus.details.into_iter().skip(view.scroll.into()).collect();
    let texts: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
    let text = texts.join("\n");
    let kind = Kind::Details(Details { state: focus.state, lines });
    Some(Element { identifier: focus.task, kind, text, area })
}

impl Viewport {
    /// Where the distance `length` from the board's corner, at full size, ends up on the axis that
    /// is moved by `moved`.
    fn along(&self, length: u32, moved: i32) -> i32 {
        let grown = length * u32::from(self.zoom);
        let scaled = i32::try_from(grown.div_euclid(board::FULL_SIZE.into()));
        scaled.expect("a board fits an i32") + moved
    }

    /// Where `place`, a rectangle of the board, sits in the window; `None` if no part of it is
    /// visible.
    fn area(&self, place: Frame) -> Option<Area> {
        // The edges are scaled, not the lengths, so that rounding moves each edge by less
        // than a pixel and never adds up.
        let span = |start: u32, length: u32, moved: i32, side: u16| {
            let first = self.along(start, moved);
            let end = self.along(start + length, moved);
            assert!(first < end, "an element is not empty: {place:?}");
            let shown = first < i32::from(side) && end > 0;
            shown.then(|| {
                let begin = i16::try_from(first).expect("a visible element begins near the window");
                let extent = u16::try_from(end - first).expect("an element is smaller than a u16");
                (begin, extent)
            })
        };
        let (left, width) = span(place.left, place.width, self.pan.left, self.size.width)?;
        let (top, height) = span(place.top, place.height, self.pan.top, self.size.height)?;
        Some(Area { left, top, width, height })
    }

    /// The line below the heading of `lane`, one pixel high at any zoom and cut to the window;
    /// `None` if it is not visible.
    fn ruling(&self, lane: &ChartLane) -> Option<Area> {
        let Frame { left, top, height, .. } = lane.heading;
        let first = self.along(left, self.pan.left);
        let end = self.along(left + lane.width, self.pan.left);
        let level = self.along(top + height, self.pan.top);
        self.cut((first, end), (level, level + 1))
    }

    /// The box around the visible part of the line through `route`; `None` if no part of it is.
    fn edge_area(&self, route: &[Corner]) -> Option<Area> {
        let corners: Vec<(i32, i32)> = route
            .iter()
            .map(|&Corner { left, top }| {
                (self.along(left, self.pan.left), self.along(top, self.pan.top))
            })
            .collect();
        let stretches = corners.iter().zip(corners.iter().skip(1));
        let visible = stretches.filter_map(|(one, next)| {
            let across = (one.0.min(next.0), one.0.max(next.0) + 1);
            let down = (one.1.min(next.1), one.1.max(next.1) + 1);
            self.cut(across, down)
        });
        visible.reduce(|whole, part| {
            let end = |start: i16, length: u16| i32::from(start) + i32::from(length);
            let right = end(whole.left, whole.width).max(end(part.left, part.width));
            let bottom = end(whole.top, whole.height).max(end(part.top, part.height));
            let (left, top) = (whole.left.min(part.left), whole.top.min(part.top));
            let length = |start: i16, last: i32| {
                u16::try_from(last - i32::from(start)).expect("both parts lie in the window")
            };
            Area { left, top, width: length(left, right), height: length(top, bottom) }
        })
    }

    /// The part in the window of the rectangle from the first to the end of `across` and of
    /// `down`, each end being the first pixel after it; `None` if it is empty.
    fn cut(&self, across: (i32, i32), down: (i32, i32)) -> Option<Area> {
        let part = |(first, end): (i32, i32), side: u16| {
            let begin = first.max(0);
            let extent = end.min(side.into()) - begin;
            let length = u16::try_from(extent).ok().filter(|&pixels| pixels > 0)?;
            // #[gamma::skip(try.propagate_to_unwrap, reason = "WINDOW_SIDE_MAX fits an i16")]
            Some((i16::try_from(begin).ok()?, length))
        };
        let (left, width) = part(across, self.size.width)?;
        let (top, height) = part(down, self.size.height)?;
        Some(Area { left, top, width, height })
    }

    /// Where `corner` sits in the window, or, if it lies farther than [`MARGIN`] outside, the
    /// nearest point that does not. As every stretch of a line is level or upright, that moves no
    /// visible part of it.
    fn spot(&self, corner: Corner) -> Spot {
        let near = |length: u32, moved: i32, side: u16| {
            let place = self.along(length, moved).clamp(-MARGIN, i32::from(side) + MARGIN);
            i16::try_from(place).expect("a place near the window")
        };
        Spot {
            left: near(corner.left, self.pan.left, self.size.width),
            top: near(corner.top, self.pan.top, self.size.height),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Area, Emphasis, Kind, Scene, Spot, Viewport, WINDOW_SIDE_MAX};
    use crate::app::testing::{state, whole};
    use crate::app::{Action, PAN_MAX, Pan, Point, State, WINDOW};
    use crate::chart::Corner;
    use crate::headless::WindowSize;
    use crate::model::Board;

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

    // Goal: an edge is visible exactly where its line passes the window, however far away its ends
    // are, and one of a card in a folded lane is hidden. Method: the edge between the first two
    // cards, from 44,100 to 44,108, with windows and pans that just show and just miss it.
    #[test]
    fn an_edge_is_shown_where_it_passes() {
        let edge = |shown: &State, window: WindowSize| {
            let scene = shown.scene(window);
            let mut edges = scene.elements.into_iter();
            edges.find(|element| element.identifier == "a-done->a-held").map(|element| element.area)
        };
        let whole = Area { left: 44, top: 100, width: 1, height: 9 };
        assert_eq!(edge(&state(), WINDOW), Some(whole), "the whole edge");
        let narrow = WindowSize { width: 45, height: 101 };
        assert_eq!(edge(&state(), narrow), Some(Area { height: 1, ..whole }), "its first pixel");
        assert_eq!(edge(&state(), WindowSize { width: 44, ..narrow }), None, "left of it");
        assert_eq!(edge(&state(), WindowSize { height: 100, ..narrow }), None, "above it");
        let far = Action::ZoomAt { percent: 400, place: Point { left: 44, top: 104 } };
        let near = state().after(&far).expect("a zoom");
        let slit = WindowSize { width: 60, height: 106 };
        let through = Area { left: 44, top: 88, width: 1, height: 18 };
        assert_eq!(edge(&near, slit), Some(through), "cut at the window's end");
        let folded = state().after(&Action::ToggleLane("alpha".to_owned())).expect("a plan");
        assert_eq!(edge(&folded, WINDOW), None, "its cards are folded");
    }

    // Goal: the largest zoom and the farthest pans place every corner and ruling without leaving
    // the numbers' ranges, and a window of any size up to the largest has a scene, even with cards
    // at its far end.
    #[test]
    fn every_view_has_a_scene() {
        let selected = state().after(&Action::Select("a-held".to_owned())).expect("a task");
        for (zoom, distance) in [(400, -PAN_MAX), (25, PAN_MAX), (400, 0), (100, 31_500)] {
            let zoomed = selected.after(&Action::Zoom(zoom)).expect("a zoom");
            let shown = zoomed.after(&Action::Pan(Pan { left: distance, top: distance }));
            for side in [0, 1, 700, WINDOW_SIDE_MAX] {
                let scene =
                    shown.as_ref().expect("a pan").scene(WindowSize { width: side, height: side });
                let details = scene.elements.iter().any(|one| matches!(one.kind, Kind::Details(_)));
                assert_eq!(details, side >= 700, "the details at {side} pixels");
                let card = scene.elements.iter().any(|one| matches!(one.kind, Kind::Card { .. }));
                let far = distance == 31_500 && side == WINDOW_SIDE_MAX;
                assert!(card || !far, "a card at the far end of the largest window");
            }
        }
    }

    // Goal: an area holds its first pixel and its last one on each axis, and none beside them.
    #[test]
    fn an_area_contains_its_own_pixels() {
        let area = Area { left: 10, top: 20, width: 30, height: 40 };
        for (left, top, expected) in [
            (10, 20, true),
            (39, 59, true),
            (9, 20, false),
            (10, 19, false),
            (40, 59, false),
            (39, 60, false),
        ] {
            assert_eq!(area.contains(Point { left, top }), expected, "{left}, {top}");
        }
    }

    // Goal: a window whose height alone is past the largest side is refused.
    #[test]
    #[should_panic(expected = "a window is not 32001 pixels long")]
    fn a_window_too_long_is_refused() {
        drop(state().scene(WindowSize { width: 700, height: WINDOW_SIDE_MAX + 1 }));
    }

    // Goal: in a window less than twice as wide as the details they take half of it, and they show
    // in a window one pixel high but not in one of no height.
    #[test]
    fn the_details_take_half_of_a_narrow_window() {
        let selected = state().after(&Action::Select("a-held".to_owned())).expect("a task");
        let panel = |window: WindowSize| {
            let mut elements = selected.scene(window).elements.into_iter();
            elements.find(|one| matches!(one.kind, Kind::Details(_))).map(|one| one.area)
        };
        let low = WindowSize { width: 600, height: 1 };
        let half = Area { left: 300, top: 0, width: 300, height: 1 };
        assert_eq!(panel(low), Some(half), "half of 600 pixels");
        assert_eq!(panel(WindowSize { height: 0, ..low }), None, "no height");
    }

    // Goal: the status line fills the lowest 28 pixels of the window, and a window that is lower
    // than that, or has no width, has none.
    #[test]
    fn the_status_line_needs_its_height() {
        let searching = state().after(&Action::Search(Some(String::new()))).expect("a search");
        let line = |width: u16, height: u16| {
            let mut elements = searching.scene(WindowSize { width, height }).elements.into_iter();
            elements.find(|one| one.kind == Kind::Status).map(|one| one.area)
        };
        let lowest = Area { left: 0, top: 72, width: 200, height: 28 };
        assert_eq!(line(200, 100), Some(lowest), "at the bottom");
        assert_eq!(line(1, 28), Some(Area { top: 0, width: 1, ..lowest }), "it just fits");
        assert_eq!(line(1, 27), None, "too low");
        assert_eq!(line(0, 28), None, "no width");
    }

    // Goal: an edge stands out only if both of its tasks do. Method: a search that finds the task
    // between the two edges, and one that finds all three.
    #[test]
    fn an_edge_is_bright_between_two_bright_tasks() {
        let edges = |text: &str| {
            let found = state().after(&Action::Search(Some(text.to_owned()))).expect("a search");
            let kinds = found.scene(WINDOW).elements.into_iter().map(|element| element.kind);
            kinds
                .filter_map(|kind| match kind {
                    Kind::Edge { emphasis, .. } => Some(emphasis),
                    Kind::Lane | Kind::Card { .. } | Kind::Status | Kind::Details(_) => None,
                })
                .collect::<Vec<Emphasis>>()
        };
        assert_eq!(edges("a-held"), [Emphasis::Dimmed; 2], "one end of each");
        assert_eq!(edges("a-"), [Emphasis::Chained; 2], "both ends of each");
    }

    // Goal: an edge between two lanes is hidden when either of them is folded, and the edges within
    // the other one stay. Method: the board with an edge from `alpha` to `beta` added.
    #[test]
    fn an_edge_to_a_folded_lane_is_hidden() {
        let mut plans = state().board().plans().to_vec();
        plans[1].tasks[0].depends_on.push("a-done".to_owned());
        let joined = State::new(Board::new(plans).expect("a board"), whole()).expect("a state");
        let edges = |shown: &State| {
            let elements = shown.scene(WINDOW).elements.into_iter();
            let edges = elements.filter(|one| matches!(one.kind, Kind::Edge { .. }));
            edges.map(|one| one.identifier).collect::<Vec<String>>()
        };
        let folded = |plan: &str| {
            edges(&joined.after(&Action::ToggleLane(plan.to_owned())).expect("a plan"))
        };
        let within = ["a-done->a-held", "a-held->a-wait"];
        assert_eq!(edges(&joined), [within[0], within[1], "a-done->b-ready"], "nothing is folded");
        assert_eq!(folded("beta"), within, "its dependent is folded");
        assert!(folded("alpha").is_empty(), "its dependency is folded");
    }

    /// A viewport of `size` at full size whose board is moved left by `left`.
    fn moved_left(left: i32, size: WindowSize) -> Viewport {
        Viewport { size, pan: Pan { left: -left, top: 0 }, zoom: 100 }
    }

    // Goal: the box around a line holds every pixel of it in the window, whichever way it runs.
    // Method: a line that goes up, left and up again, from 80,60 over the level 30 to 40,10, with
    // the box worked out by hand; then a window between its two upright stretches, where only the
    // level one shows, run through from either end.
    #[test]
    fn an_edges_box_holds_its_visible_part() {
        let corner = |left: u32, top: u32| Corner { left, top };
        let mut route = [corner(80, 60), corner(80, 30), corner(40, 30), corner(40, 10)];
        let size = WindowSize { width: 200, height: 100 };
        let whole_box = Area { left: 40, top: 10, width: 41, height: 51 };
        assert_eq!(moved_left(0, size).edge_area(&route), Some(whole_box), "all of it");
        let between = moved_left(50, WindowSize { width: 20, height: 100 });
        let level = Area { left: 0, top: 30, width: 20, height: 1 };
        assert_eq!(between.edge_area(&route), Some(level), "the level stretch, to the left");
        route.reverse();
        assert_eq!(between.edge_area(&route), Some(level), "and to the right");
    }

    // Goal: a corner keeps its place up to 64 pixels outside the window, and one farther away is
    // moved to that distance, on all four sides.
    #[test]
    fn a_far_corner_is_moved_closer() {
        let size = WindowSize { width: 200, height: 100 };
        let spot = |pan: Pan, left: u32, top: u32| {
            Viewport { size, pan, zoom: 100 }.spot(Corner { left, top })
        };
        let still = Pan { left: 0, top: 0 };
        assert_eq!(spot(still, 263, 163), Spot { left: 263, top: 163 }, "near the far corner");
        assert_eq!(spot(still, 900, 900), Spot { left: 264, top: 164 }, "far beyond it");
        let back = Pan { left: -500, top: -500 };
        assert_eq!(spot(back, 437, 437), Spot { left: -63, top: -63 }, "near the first corner");
        assert_eq!(spot(back, 0, 0), Spot { left: -64, top: -64 }, "far before it");
    }
}
