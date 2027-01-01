//! Where a board's headings, cards and edges sit at full size, before the view moves and scales
//! them.
//!
//! A lane is a column of one or more slots, each as wide as a card, and the layers of the
//! dependency graph ([`layout`]) run down it, so an edge always leads down. A dependent in the next
//! layer is reached through the space between the two rows. Any other edge goes down the gutter
//! left of its dependent, so that no edge runs behind a card.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use anyhow::{Result, ensure};

use crate::app::{PAN_MAX, ZOOM_MAX};
use crate::board::{
    Board, CARD_GAP, CARD_HEIGHT, Card, GAP, HEADING_HEIGHT, LANE_WIDTH, LANES_MAX,
};
use crate::layout::{self, Layout};
use crate::model::{self, Plan, TaskState};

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
    /// How many slots it has.
    slots: u32,
    /// The width of the whole lane, which starts at its heading's left side.
    pub width: u32,
    /// The cards with their places, by layer and then by slot.
    pub cards: Vec<(Card, Frame)>,
    /// The plan's tasks that have no card.
    pub hidden: Hidden,
}

/// How many tasks of a plan have no card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hidden {
    /// The finished ones.
    pub done: u32,
    /// The others, which come after those that have a card.
    pub later: u32,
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
        // #[gamma::skip(literal.int_increment, reason = "0 and 1 are both below CELLS_MAX")]
        let slots = lanes.last().map_or(0, |lane| lane.start + lane.slots);
        ensure!(slots <= CELLS_MAX, "{slots} cards side by side are more than {CELLS_MAX}");
        let layers = places
            .values()
            .map(|place| place.layer + 1)
            .max()
            // #[gamma::skip(literal.int_increment, reason = "0 and 1 are both below CELLS_MAX")]
            .unwrap_or(0);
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
                route: route(Joined {
                    dependency: cell(dependency),
                    dependent: cell(&task.identifier),
                }),
            })
        });
        Ok(Self { lanes: charted_lanes, edges: edges.collect() })
    }

    /// The chart of the tasks of `board` whose IDs are in `shown`, laid out by the dependencies
    /// between them. Each plan's heading counts its other tasks. The headings of the plans without
    /// a card stand below each other, in one column after the lanes, so that the cards come first.
    ///
    /// # Errors
    ///
    /// As [`Chart::new`], for the tasks shown and that column, or when `board` has more than
    /// [`LANES_MAX`] plans, with a card or without.
    pub fn of_shown(board: &model::Board, shown: &BTreeSet<String>) -> Result<Self> {
        let count = board.plans().len();
        ensure!(count <= usize::from(LANES_MAX), "{count} plans are more than {LANES_MAX} lanes");
        let is_bare = |plan: &Plan| !plan.tasks.iter().any(|task| shown.contains(&task.identifier));
        let mut plans: Vec<&Plan> = board.plans().iter().collect();
        plans.sort_by_key(|plan| (is_bare(plan), !plan.active, plan.name.as_str()));
        let mut carded = board.only(shown).plans().to_vec();
        carded.retain(|plan| !plan.tasks.is_empty());
        // #[gamma::skip(try.propagate_to_unwrap, reason = "a part of a board is a board")]
        let part = model::Board::new(carded)?;
        let mut chart = Self::new(&part)?;
        let bare: Vec<&Plan> = plans.iter().copied().skip(chart.lanes.len()).collect();
        let column = u32::from(!bare.is_empty());
        let slots = chart.lanes.iter().map(|lane| lane.slots).sum::<u32>() + column;
        ensure!(slots <= CELLS_MAX, "{slots} cards side by side are more than {CELLS_MAX}");
        for (plan, row) in bare.iter().zip(0_u32..) {
            let mut lane = ChartLane::new(plan.name.clone(), slots - 1..slots, Vec::new());
            lane.heading.top += row * u32::from(HEADING_HEIGHT + CARD_GAP);
            chart.lanes.push(lane);
        }
        // By place and not by name, which an active and a completed plan may share.
        for (lane, plan) in chart.lanes.iter_mut().zip(plans) {
            assert_eq!(lane.plan, plan.name, "the lanes are in the plans' order");
            let hidden = plan.tasks.iter().filter(|task| !shown.contains(&task.identifier));
            let (done, later): (Vec<_>, Vec<_>) =
                hidden.partition(|task| task.state == TaskState::Done);
            // #[gamma::skip(try.propagate_to_unwrap, reason = "a plan's tasks fit in a u32")]
            lane.hidden =
                Hidden { done: u32::try_from(done.len())?, later: u32::try_from(later.len())? };
        }
        Ok(chart)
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
        let hidden = Hidden { done: 0, later: 0 };
        let count = slots.end - slots.start;
        Self { plan, heading, slots: count, width: whole, cards: cards_placed, hidden }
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

/// The cells of two cards that an edge joins.
#[derive(Debug, Clone, Copy)]
struct Joined {
    /// The cell of the task that must pass first.
    dependency: Cell,
    /// The cell of the task that waits for it.
    dependent: Cell,
}

/// The corners of the edge between the cards in the cells `joined`.
fn route(joined: Joined) -> Vec<Corner> {
    let Joined { dependency, dependent } = joined;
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
    use std::collections::BTreeSet;

    use super::{CELLS_MAX, Cell, Chart, Corner, Frame, Hidden, Joined, route};
    use crate::board::{self, Board, CardPlace, LANES_MAX};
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
                let expected = Board::card(CardPlace { lane: index, row });
                assert_eq!(place.left, u32::from(expected.left), "card {row} of lane {index}");
                assert_eq!(place.top, u32::from(expected.top), "card {row} of lane {index}");
            }
        }
    }

    /// True if the stretch from `one` to `next` is level or upright and passes no card: it lies in
    /// the space between two rows, or, upright, in a gutter.
    ///
    /// # Symmetric
    ///
    /// A stretch passes the same cards from either end: the two corners are only compared for
    /// equality and held to the same condition, and `one.left` alone is read only where both
    /// are equal.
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
            let line = route(Joined { dependency: from, dependent: into });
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

    // Goal: the lanes with a card shown come first, and the headings of the other plans stand below
    // each other after them, active plans first, each counting its tasks without a card. One slot
    // too many for that column is an error, and so is one plan too many, with a card or without.
    // Method: four plans, of which only one has a task shown, with the places worked out by hand;
    // then a plan that fills every slot, and 65 plans, half of them with a card.
    #[test]
    fn plans_without_a_card_share_a_column() {
        let one = |name: &str| plan(name, &[(format!("{name}-task"), Vec::new())]);
        let old = Plan { active: false, ..one("a-old") };
        let mut finished = one("b-done");
        finished.tasks[0].state = TaskState::Done;
        let plans = vec![old, finished, one("c-later"), one("d-shown")];
        let board = model::Board::new(plans).expect("a board");
        let shown: BTreeSet<String> = ["d-shown-task".to_owned()].into();
        let lanes = Chart::of_shown(&board, &shown).expect("it is small").lanes;
        let found: Vec<(&str, u32, u32, Hidden)> = lanes
            .iter()
            .map(|lane| (lane.plan.as_str(), lane.heading.left, lane.heading.top, lane.hidden))
            .collect();
        let hidden = |done: u32, later: u32| Hidden { done, later };
        let expected = [
            ("d-shown", 16, 16, hidden(0, 0)),
            ("b-done", 292, 16, hidden(1, 0)),
            ("c-later", 292, 52, hidden(0, 1)),
            ("a-old", 292, 88, hidden(0, 1)),
        ];
        assert_eq!(found, expected, "each heading's place and counts");
        let entries: Vec<_> = (0..CELLS_MAX).map(|row| (format!("t-{row}"), Vec::new())).collect();
        let every: BTreeSet<String> = entries.iter().map(|(name, _)| name.clone()).collect();
        let alone = model::Board::new(vec![plan("full", &entries)]).expect("a board");
        assert!(Chart::of_shown(&alone, &every).is_ok(), "as many as fit, without the column");
        let full = model::Board::new(vec![plan("full", &entries), one("bare")]).expect("a board");
        let wide = Chart::of_shown(&full, &every).expect_err("no slot is left for the column");
        assert_eq!(wide.to_string(), "257 cards side by side are more than 256");
        let many = (0..=LANES_MAX).map(|index| one(&format!("p-{index}"))).collect();
        let crowd = model::Board::new(many).expect("a board");
        let half: BTreeSet<String> = (0..32).map(|index| format!("p-{index}-task")).collect();
        let error = Chart::of_shown(&crowd, &half).expect_err("a plan too many");
        assert_eq!(error.to_string(), "65 plans are more than 64 lanes");
    }

    // Goal: the headings of an active and a completed plan of one name each count their own tasks.
    // Method: such a pair, with the active one's task shown and then without.
    #[test]
    fn plans_of_one_name_count_their_own_tasks() {
        let tasks = [("a".to_owned(), Vec::new()), ("b".to_owned(), Vec::new())];
        let mut old = Plan { active: false, ..plan("p", &[("c".to_owned(), Vec::new())]) };
        old.tasks[0].state = TaskState::Done;
        let board = model::Board::new(vec![old, plan("p", &tasks)]).expect("a board");
        for (shown, later) in [(BTreeSet::from(["a".to_owned()]), 1), (BTreeSet::new(), 2)] {
            let lanes = Chart::of_shown(&board, &shown).expect("it is small").lanes;
            let hidden: Vec<Hidden> = lanes.iter().map(|lane| lane.hidden).collect();
            let expected = [Hidden { done: 0, later }, Hidden { done: 1, later: 0 }];
            assert_eq!(hidden, expected, "the active plan's and the completed one's");
        }
    }

    // Goal: a lane of one slot is as wide as a card, and a chart of a whole board hides no task.
    // Method: a plan with a card beside one without, and a board drawn as columns.
    #[test]
    fn a_lane_of_one_slot_is_as_wide_as_a_card() {
        let one = |name: &str| plan(name, &[(format!("{name}-task"), Vec::new())]);
        let board = model::Board::new(vec![one("bare"), one("carded")]).expect("a board");
        let shown: BTreeSet<String> = ["carded-task".to_owned()].into();
        let part = Chart::of_shown(&board, &shown).expect("it is small");
        let whole = Chart::new(&board).expect("it is small");
        for chart in [&part, &whole, &Chart::of_columns(board::fixed())] {
            assert!(chart.lanes.len() >= 2, "there are lanes to check");
            for lane in &chart.lanes {
                assert_eq!((lane.slots, lane.width), (1, 260), "the lane of `{}`", lane.plan);
            }
        }
        for lane in &whole.lanes {
            assert_eq!(lane.hidden, Hidden { done: 0, later: 0 }, "the lane of `{}`", lane.plan);
        }
    }

    // Goal: a board that breaks a limit of `Board` or `Chart` is an error that says which, not a
    // panic, also where one chart is made by way of another. Method: one plan too many for the
    // whole board's chart, and one slot too many among the tasks shown.
    #[test]
    fn a_limit_broken_further_down_is_an_error() {
        let one = |name: &str| plan(name, &[(format!("{name}-task"), Vec::new())]);
        let many = (0..=LANES_MAX).map(|index| one(&format!("p-{index}"))).collect();
        let crowd = model::Board::new(many).expect("a board");
        let error = Chart::new(&crowd).expect_err("a plan too many");
        assert_eq!(error.to_string(), "65 plans are more than 64 lanes");
        let entries: Vec<_> = (0..CELLS_MAX).map(|row| (format!("t-{row}"), Vec::new())).collect();
        let full = model::Board::new(vec![plan("full", &entries), one("more")]).expect("a board");
        let mut every: BTreeSet<String> = entries.into_iter().map(|(name, _)| name).collect();
        assert!(every.insert("more-task".to_owned()), "the other plan's task is shown too");
        let wide = Chart::of_shown(&full, &every).expect_err("a slot too many");
        assert_eq!(wide.to_string(), "257 cards side by side are more than 256");
    }

    // Goal: an edge to the card right below is one straight line, and edges down a gutter keep to
    // the track of the slot that they come from, of which there are four, 3 pixels apart.
    // Method: the corners worked out by hand. The dependent in slot 1 has its left side at 292.
    #[test]
    fn an_edge_is_straight_or_keeps_to_its_track() {
        let cell = |slot, layer| Cell { slot, layer };
        let below = route(Joined { dependency: cell(1, 1), dependent: cell(1, 2) });
        let corner = |left, top| Corner { left, top };
        assert_eq!(below, [corner(320, 156), corner(320, 164)], "two corners and no turn");
        for (slot, gutter) in [(0, 289), (1, 286), (2, 283), (3, 280), (4, 289), (5, 286)] {
            let line = route(Joined { dependency: cell(slot, 0), dependent: cell(1, 2) });
            let out = 44 + slot * 276;
            let expected = [
                corner(out, 100),
                corner(out, 103),
                corner(gutter, 103),
                corner(gutter, 161),
                corner(320, 161),
                corner(320, 164),
            ];
            assert_eq!(line, expected, "from slot {slot}");
        }
    }
}
