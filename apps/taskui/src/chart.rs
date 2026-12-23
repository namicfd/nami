//! Where a board's headings, cards and edges sit at full size, before the view moves and scales
//! them.
//!
//! A lane is a column of one or more slots, each as wide as a card, and the layers of the
//! dependency graph ([`layout`]) run down it, so an edge always leads down. A dependent in the next
//! layer is reached through the space between the two rows. Any other edge goes down the gutter
//! left of its dependent, so that no edge runs behind a card.

use std::collections::BTreeMap;
use std::ops::Range;

use anyhow::{Result, ensure};

use crate::app::{PAN_MAX, ZOOM_MAX};
use crate::board::{Board, CARD_GAP, CARD_HEIGHT, Card, GAP, HEADING_HEIGHT, LANE_WIDTH};
use crate::layout::{self, Layout};
use crate::model;

/// The most slots side by side, and the most layers below each other, that a chart holds.
///
/// At the largest zoom such a chart is still smaller than the farthest pan, `PAN_MAX`.
pub const CELLS_MAX: u32 = 256;

/// How far right of a card's left side its edges leave and enter it, in logical pixels.
const PORT: u32 = 28;

/// How far below a row of cards an edge that leaves it turns, in logical pixels.
const LEAVE: u32 = 3;

/// How far above a row of cards an edge out of a gutter turns to enter it, in logical pixels.
const ENTER: u32 = 3;

/// How many tracks a gutter has, among which its edges are spread by the slot they come from.
const TRACKS: u32 = 4;

/// The space between two tracks, in logical pixels.
const TRACK_GAP: u32 = 3;

/// A board's lanes and edges, each at its place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chart {
    /// The lanes, left to right.
    pub lanes: Vec<ChartLane>,
    /// The dependencies between the cards.
    pub edges: Vec<Edge>,
}

/// One plan's lane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartLane {
    /// The plan's name.
    pub plan: String,
    /// Where the heading sits: above the lane's first slot.
    pub heading: Frame,
    /// The width of the whole lane, which starts at its heading's left side.
    pub width: u32,
    /// The cards with their places, by layer and then by slot.
    pub cards: Vec<(Card, Frame)>,
}

/// One dependency.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    /// The ID of the task that must pass first.
    pub dependency: String,
    /// The ID of the task that waits for it.
    pub dependent: String,
    /// The corners of its line, from the dependency's lower side to the dependent's upper one.
    /// Each stretch between two is horizontal or vertical.
    pub route: Vec<Corner>,
}

/// A rectangle of the board in logical pixels at full size, from the board's top left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    /// The distance from the board's left side.
    pub left: u32,
    /// The distance from the board's top.
    pub top: u32,
    /// The width.
    pub width: u32,
    /// The height.
    pub height: u32,
}

/// A point of the board in logical pixels at full size, from the board's top left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Corner {
    /// The distance from the board's left side.
    pub left: u32,
    /// The distance from the board's top.
    pub top: u32,
}

/// A card's place on the grid of slots and layers.
#[derive(Debug, Clone, Copy)]
struct Cell {
    /// The slot, counted across all lanes.
    slot: u32,
    /// The layer.
    layer: u32,
}

impl Chart {
    /// The chart of `board`, laid out by its dependencies.
    ///
    /// # Errors
    ///
    /// As [`Board::from_model`], or when the layout has more than [`CELLS_MAX`] slots or layers.
    pub fn new(board: &model::Board) -> Result<Self> {
        let drawn = Board::from_model(board)?;
        let Layout { lanes, places } = layout::lay_out(board);
        let slots = lanes.last().map_or(0, |lane| lane.start + lane.slots);
        ensure!(slots <= CELLS_MAX, "{slots} cards side by side are more than {CELLS_MAX}");
        let layers = places.values().map(|place| place.layer + 1).max().unwrap_or(0);
        ensure!(layers <= CELLS_MAX, "{layers} layers of tasks are more than {CELLS_MAX}");
        let mut lane_cards: BTreeMap<u32, Vec<(Cell, Card)>> = BTreeMap::new();
        for card in drawn.lanes.into_iter().flat_map(|lane| lane.cards) {
            let place = places.get(&card.task).expect("each task of the board has a place");
            let cell = Cell { slot: place.slot, layer: place.layer };
            lane_cards.entry(place.lane).or_default().push((cell, card));
        }
        let charted = lanes.into_iter().zip(0_u32..).map(|(lane, index)| {
            let mut cards = lane_cards.remove(&index).unwrap_or_default();
            cards.sort_by_key(|(cell, _)| (cell.layer, cell.slot));
            ChartLane::new(lane.plan, lane.start..lane.start + lane.slots, cards)
        });
        let charted_lanes: Vec<ChartLane> = charted.collect();
        assert!(lane_cards.is_empty(), "each card lies in a lane");
        let cell = |task: &str| {
            let place = places.get(task).expect("an edge joins placed tasks");
            Cell { slot: place.slot, layer: place.layer }
        };
        let tasks = board.plans().iter().flat_map(|plan| &plan.tasks);
        let edges = tasks.flat_map(|task| {
            task.depends_on.iter().map(|dependency| Edge {
                dependency: dependency.clone(),
                dependent: task.identifier.clone(),
                route: route(cell(dependency), cell(&task.identifier)),
            })
        });
        Ok(Self { lanes: charted_lanes, edges: edges.collect() })
    }

    /// The chart of `board` with each lane's cards below each other in their order, and no edges,
    /// as such a board does not say what its tasks depend on.
    #[must_use]
    pub fn of_columns(board: Board) -> Self {
        let lanes = board.lanes.into_iter().zip(0_u32..).map(|(lane, slot)| {
            let rows = lane.cards.into_iter().zip(0_u32..);
            let cards = rows.map(|(card, layer)| (Cell { slot, layer }, card));
            ChartLane::new(lane.plan, slot..slot + 1, cards.collect())
        });
        Self { lanes: lanes.collect(), edges: Vec::new() }
    }
}

impl ChartLane {
    /// The lane of the plan named `plan` over `slots`, with `cards`.
    fn new(plan: String, slots: Range<u32>, cards: Vec<(Cell, Card)>) -> Self {
        assert!(!slots.is_empty(), "the lane of `{plan}` has a slot");
        let left = slot_left(slots.start);
        let width = u32::from(LANE_WIDTH);
        let heading = Frame { left, top: u32::from(GAP), width, height: u32::from(HEADING_HEIGHT) };
        let placed = cards.into_iter().map(|(cell, card)| {
            assert!(slots.contains(&cell.slot), "`{}` lies in its lane", card.task);
            (card, frame(cell))
        });
        let cards_placed = placed.collect();
        let whole = slot_left(slots.end - 1) + width - left;
        Self { plan, heading, width: whole, cards: cards_placed }
    }
}

/// The left side of the slot `slot`.
fn slot_left(slot: u32) -> u32 {
    assert!(slot < CELLS_MAX, "slot {slot} is below {CELLS_MAX}");
    u32::from(GAP) + slot * u32::from(LANE_WIDTH + GAP)
}

/// Where the card in `cell` sits.
fn frame(cell: Cell) -> Frame {
    assert!(cell.layer < CELLS_MAX, "layer {} is below {CELLS_MAX}", cell.layer);
    let first = u32::from(GAP + HEADING_HEIGHT + CARD_GAP);
    Frame {
        left: slot_left(cell.slot),
        top: first + cell.layer * u32::from(CARD_HEIGHT + CARD_GAP),
        width: u32::from(LANE_WIDTH),
        height: u32::from(CARD_HEIGHT),
    }
}

/// The corners of the edge between the cards in the cells `dependency` and `dependent`.
fn route(dependency: Cell, dependent: Cell) -> Vec<Corner> {
    assert!(dependency.layer < dependent.layer, "a dependency lies in an earlier layer");
    let (from, into) = (frame(dependency), frame(dependent));
    let (out, back) = (from.left + PORT, into.left + PORT);
    let (bottom, top) = (from.top + from.height, into.top);
    let corner = |left: u32, down: u32| Corner { left, top: down };
    let leave = bottom + LEAVE;
    if dependency.layer + 1 == dependent.layer {
        if out == back {
            return vec![corner(out, bottom), corner(back, top)];
        }
        return vec![
            corner(out, bottom),
            corner(out, leave),
            corner(back, leave),
            corner(back, top),
        ];
    }
    let track = dependency.slot.rem_euclid(TRACKS) + 1;
    let gutter = into.left - track * TRACK_GAP;
    let enter = top - ENTER;
    vec![
        corner(out, bottom),
        corner(out, leave),
        corner(gutter, leave),
        corner(gutter, enter),
        corner(back, enter),
        corner(back, top),
    ]
}

const _: () = assert!(LEAVE + ENTER < 8, "an edge turns between two rows of cards");
const _: () = assert!(CARD_GAP == 8, "the space between two rows, which the edges' turns fit");
const _: () = assert!(TRACKS * TRACK_GAP < 16, "a gutter's tracks lie between two slots");
const _: () = assert!(GAP == 16, "the space between two slots, which the tracks fit");
const _: () = assert!(LANE_WIDTH == 260, "the width of a slot, which the largest chart fits");
const _: () = assert!(ZOOM_MAX == 400, "the largest zoom, which the largest chart fits");
const _: () = assert!(PAN_MAX == 300_000, "the farthest pan, past the largest chart");
const _: () =
    assert!((CELLS_MAX * (260 + 16) + 16) * 4 < 300_000, "a pan reaches past the largest chart");

#[cfg(test)]
mod tests {
    use super::{CELLS_MAX, Cell, Chart, Corner, Frame, route};
    use crate::board::{self, Board};
    use crate::model::{self, Plan, PlanTask, TaskState};

    /// An active plan named `name` whose tasks are given by their IDs and dependencies.
    fn plan(name: &str, entries: &[(String, Vec<String>)]) -> Plan {
        let task = |(task_id, depends_on): &(String, Vec<String>)| PlanTask {
            identifier: task_id.clone(),
            title: String::new(),
            depends_on: depends_on.clone(),
            state: TaskState::Ready,
            owner_paths: Vec::new(),
            acceptance: Vec::new(),
            section: String::new(),
        };
        Plan { name: name.to_owned(), active: true, tasks: entries.iter().map(task).collect() }
    }

    // Goal: a lane is as wide as its fullest layer, the next one starts beside it, and a card lies
    // in its layer's row, so that parallel tasks stand side by side. Method: a plan with two tasks
    // that wait for one, and a plan after it, with the places worked out by hand.
    #[test]
    fn parallel_tasks_stand_side_by_side() {
        let task = |name: &str, needs: &[&str]| {
            (name.to_owned(), needs.iter().map(|&other| other.to_owned()).collect())
        };
        let one = plan("one", &[task("a", &[]), task("b", &["a"]), task("c", &["a"])]);
        let two = plan("two", &[task("d", &["b"])]);
        let chart = Chart::new(&model::Board::new(vec![one, two]).expect("a board"));
        let lanes = chart.expect("it is small").lanes;
        let place = |left: u32, top: u32| Frame { left, top, width: 260, height: 48 };
        let widths: Vec<(&str, u32)> =
            lanes.iter().map(|lane| (lane.plan.as_str(), lane.width)).collect();
        assert_eq!(widths, [("one", 536), ("two", 260)], "two slots and one");
        let cards = lanes.iter().flat_map(|lane| &lane.cards);
        let places: Vec<(&str, Frame)> =
            cards.map(|(card, frame)| (card.task.as_str(), *frame)).collect();
        let expected = [
            ("a", place(16, 52)),
            ("b", place(16, 108)),
            ("c", place(292, 108)),
            ("d", place(568, 164)),
        ];
        assert_eq!(places, expected, "every card's place");
        assert_eq!(lanes[1].heading, Frame { height: 28, ..place(568, 16) }, "the second heading");
    }

    // Goal: the columns of a board without dependencies stand where `Board` says its labels are.
    #[test]
    fn the_columns_stand_at_the_boards_places() {
        let chart = Chart::of_columns(board::fixed());
        assert!(chart.edges.is_empty(), "no edges");
        for (lane, index) in chart.lanes.iter().zip(0_u16..) {
            assert_eq!(lane.heading.left, u32::from(Board::heading(index).left), "{lane:?}");
            for ((_, place), row) in lane.cards.iter().zip(0_u16..) {
                let expected = Board::card(index, row);
                assert_eq!(place.left, u32::from(expected.left), "card {row} of lane {index}");
                assert_eq!(place.top, u32::from(expected.top), "card {row} of lane {index}");
            }
        }
    }

    /// True if the stretch from `one` to `next` is level or upright and passes no card: it lies in
    /// the space between two rows, or, upright, in a gutter.
    fn passes_no_card(one: Corner, next: Corner) -> bool {
        // Counted from the first row's lower side, one row and its space further up.
        let gap = |top: u32| (top - 44).div_euclid(56);
        let clear = |top: u32| (top - 44).rem_euclid(56) <= 8;
        let between = gap(one.top) == gap(next.top) && clear(one.top) && clear(next.top);
        if one.left == next.left {
            between || one.left.rem_euclid(276) < 16
        } else {
            between && one.top == next.top
        }
    }

    // Goal: an edge starts at its dependency's lower side, ends at its dependent's upper side, and
    // passes no card on the way. Method: every pair of cells of a small grid whose layers differ.
    #[test]
    fn an_edge_runs_behind_no_card() {
        let grid = || (0..6).flat_map(|slot| (0..4).map(move |layer| Cell { slot, layer }));
        let pairs = grid().flat_map(|one| grid().map(move |other| (one, other)));
        let mut count = 0;
        for (from, into) in pairs.filter(|(one, other)| one.layer < other.layer) {
            let line = route(from, into);
            let start = Corner { left: 44 + from.slot * 276, top: 100 + from.layer * 56 };
            let end = Corner { left: 44 + into.slot * 276, top: 52 + into.layer * 56 };
            assert_eq!(line.first(), Some(&start), "it leaves its dependency");
            assert_eq!(line.last(), Some(&end), "it enters its dependent");
            for (one, next) in line.iter().zip(line.iter().skip(1)) {
                assert!(passes_no_card(*one, *next), "{one:?} to {next:?} of {line:?}");
            }
            count += 1;
        }
        assert_eq!(count, 36 * 6, "each pair of slots, six pairs of layers");
    }

    // Goal: a board of too many slots or layers is an error that says how many, not a panic, since
    // a board can come from a file. Two plans within a lane's limits exceed the chart's together.
    #[test]
    fn a_chart_too_large_to_draw_is_refused() {
        let name = |lane: u32, row: u32| format!("t-{lane}-{row}");
        let free = |lane: u32, count: u32| {
            let entries: Vec<_> = (0..count).map(|row| (name(lane, row), Vec::new())).collect();
            plan(&format!("p-{lane}"), &entries)
        };
        let chart =
            |plans: Vec<Plan>| Chart::new(&model::Board::new(plans).expect("a valid board"));
        assert!(chart(vec![free(0, CELLS_MAX - 1), free(1, 1)]).is_ok(), "as many as fit");
        let wide = chart(vec![free(0, CELLS_MAX), free(1, 1)]).expect_err("a slot too many");
        assert_eq!(wide.to_string(), "257 cards side by side are more than 256");
        let chain = |lane: u32, count: u32, first: Vec<String>| {
            let needs = |row: u32| match row.checked_sub(1) {
                Some(before) => vec![name(lane, before)],
                None => first.clone(),
            };
            let entries: Vec<_> = (0..count).map(|row| (name(lane, row), needs(row))).collect();
            plan(&format!("p-{lane}"), &entries)
        };
        let long = vec![chain(0, CELLS_MAX, Vec::new()), chain(1, 1, vec![name(0, CELLS_MAX - 1)])];
        let deep = chart(long).expect_err("a layer too many");
        assert_eq!(deep.to_string(), "257 layers of tasks are more than 256");
    }
}
