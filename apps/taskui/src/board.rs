//! The board that taskui draws: lanes of task cards, and where each label sits in the window.
//!
//! Plain data, so that tests check it without rendering. [`Board::from_model`] gives the lanes of
//! the plans and claims, and [`fixed`] a board that needs neither. A card's state is the state that
//! `cargo xtask task status` reports, so the two cannot drift apart.

use anyhow::{Result, ensure};
use task_model::State;
use task_model::claims::Claim;

use crate::model::{self, TaskState};

/// The most lanes a board holds, so that every coordinate fits in a `u16`.
pub const LANES_MAX: u16 = 64;

/// The most cards a lane holds, so that every coordinate fits in a `u16`.
pub const CARDS_MAX: u16 = 256;

/// The zoom, in percent, at which the lengths below are the drawn ones.
pub const FULL_SIZE: u16 = 100;

/// The space around the lanes and between them, in logical pixels.
pub const GAP: u16 = 16;

/// The width of a lane and of its cards, in logical pixels.
pub const LANE_WIDTH: u16 = 260;

/// The height of a lane's heading, in logical pixels.
pub const HEADING_HEIGHT: u16 = 28;

/// The height of a card, in logical pixels.
pub const CARD_HEIGHT: u16 = 48;

/// The space between two cards, in logical pixels.
pub const CARD_GAP: u16 = 8;

/// A board: one lane per plan, left to right.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Board {
    /// The lanes, left to right.
    pub lanes: Vec<Lane>,
}

/// One plan's lane of task cards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lane {
    /// The lane's heading: the plan's name.
    pub plan: String,
    /// The plan's tasks, top to bottom.
    pub cards: Vec<Card>,
}

/// One task's card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    /// The card's label: the task's ID.
    pub task: String,
    /// The task's state, as `cargo xtask task status` reports it.
    pub state: State,
}

/// A rectangle in logical pixels, from the window's top left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    /// The distance from the window's left edge.
    pub left: u16,
    /// The distance from the window's top edge.
    pub top: u16,
    /// The width.
    pub width: u16,
    /// The height.
    pub height: u16,
}

impl Board {
    /// The lanes of `board`: one per plan, with a card per task, both in the board's order.
    ///
    /// # Errors
    ///
    /// When it has more than [`LANES_MAX`] plans, or a plan more than [`CARDS_MAX`] tasks.
    pub fn from_model(board: &model::Board) -> Result<Self> {
        let plans = board.plans();
        let count = plans.len();
        ensure!(count <= usize::from(LANES_MAX), "{count} plans are more than {LANES_MAX} lanes");
        for plan in plans {
            let tasks = plan.tasks.len();
            let fits = tasks <= usize::from(CARDS_MAX);
            ensure!(fits, "the {tasks} tasks of `{}` are more than {CARDS_MAX}", plan.name);
        }
        let lanes = plans.iter().map(|plan| Lane {
            plan: plan.name.clone(),
            cards: plan
                .tasks
                .iter()
                .map(|task| Card {
                    task: task.identifier.clone(),
                    state: drawn_state(&task.identifier, &task.state),
                })
                .collect(),
        });
        Ok(Self { lanes: lanes.collect() })
    }

    /// Where the heading of lane `lane`, counted from zero, sits.
    ///
    /// # Panics
    ///
    /// Panics if `lane` is not below [`LANES_MAX`].
    #[must_use]
    pub fn heading(lane: u16) -> Rect {
        assert!(lane < LANES_MAX, "lane {lane} is below {LANES_MAX}");
        Rect { left: lane_left(lane), top: GAP, width: LANE_WIDTH, height: HEADING_HEIGHT }
    }

    /// Where card `row` of lane `lane`, both counted from zero, sits.
    ///
    /// # Panics
    ///
    /// Panics if `lane` is not below [`LANES_MAX`] or `row` not below [`CARDS_MAX`].
    #[must_use]
    pub fn card(lane: u16, row: u16) -> Rect {
        assert!(lane < LANES_MAX, "lane {lane} is below {LANES_MAX}");
        assert!(row < CARDS_MAX, "row {row} is below {CARDS_MAX}");
        let first = GAP + HEADING_HEIGHT + CARD_GAP;
        let offset = u32::from(first) + u32::from(row) * u32::from(CARD_HEIGHT + CARD_GAP);
        let top = u16::try_from(offset).expect("CARDS_MAX keeps every card within u16");
        Rect { left: lane_left(lane), top, width: LANE_WIDTH, height: CARD_HEIGHT }
    }

    /// Every label's place: each lane's heading, then each of its cards.
    ///
    /// # Panics
    ///
    /// Panics if the board has more than [`LANES_MAX`] lanes or a lane more than
    /// [`CARDS_MAX`] cards.
    #[must_use]
    pub fn label_areas(&self) -> Vec<Rect> {
        let mut areas = Vec::new();
        for (lane, index) in self.lanes.iter().zip(0_u16..) {
            assert!(index < LANES_MAX, "the board has at most {LANES_MAX} lanes");
            areas.push(Self::heading(index));
            for (_, row) in lane.cards.iter().zip(0_u16..) {
                areas.push(Self::card(index, row));
            }
        }
        let cards: usize = self.lanes.iter().map(|lane| lane.cards.len()).sum();
        assert_eq!(areas.len(), self.lanes.len() + cards, "one area per heading and card");
        areas
    }

    /// The same board with every label empty: no heading and no task ID.
    #[must_use]
    pub fn without_labels(&self) -> Self {
        let lanes: Vec<Lane> = self
            .lanes
            .iter()
            .map(|lane| Lane {
                plan: String::new(),
                cards: lane
                    .cards
                    .iter()
                    .map(|card| Card { task: String::new(), state: card.state.clone() })
                    .collect(),
            })
            .collect();
        assert_eq!(lanes.len(), self.lanes.len(), "the same lanes");
        Self { lanes }
    }
}

/// The state of the task `task` as a card has it: `state` without what [`State`] has no place
/// for, the claim's session and the branches to stack on.
fn drawn_state(task: &str, state: &TaskState) -> State {
    match state {
        TaskState::Done => State::Done,
        TaskState::Claimed(holding) => State::Claimed(Claim {
            task: task.to_owned(),
            holder: holding.holder.clone(),
            claimed_at: holding.claimed_at.clone(),
            age: holding.age.clone(),
            tip: holding.tip.clone(),
        }),
        TaskState::Ready => State::Ready,
        TaskState::Blocked { waiting, .. } => State::Blocked(waiting.clone()),
    }
}

/// The left edge of lane `lane`.
fn lane_left(lane: u16) -> u16 {
    assert!(lane < LANES_MAX, "lane {lane} is below {LANES_MAX}");
    let left = u32::from(GAP) + u32::from(lane) * u32::from(LANE_WIDTH + GAP);
    u16::try_from(left).expect("LANES_MAX keeps every lane within u16")
}

/// The board that `taskui <png>` draws: three lanes with a card in each of the four states.
#[must_use]
pub fn fixed() -> Board {
    let card = |task: &str, state: State| Card { task: task.to_owned(), state };
    let lane = |plan: &str, cards: Vec<Card>| Lane { plan: plan.to_owned(), cards };
    let claim = Claim {
        task: "taskui-scaffold".to_owned(),
        holder: "an agent".to_owned(),
        claimed_at: "2026-12-03T08:20:00Z".to_owned(),
        age: "now".to_owned(),
        tip: "0".repeat(40),
    };
    let blocked = |dependency: &str| State::Blocked(vec![dependency.to_owned()]);
    Board {
        lanes: vec![
            lane(
                "strict-rust",
                vec![
                    card("lints-signatures-division", State::Done),
                    card("naming-rules", blocked("taskui-scaffold")),
                ],
            ),
            lane(
                "tracking-view",
                vec![
                    card("taskui-scaffold", State::Claimed(claim)),
                    card("taskui-model", blocked("taskui-scaffold")),
                ],
            ),
            lane("m0-advection", vec![card("m0-scaffold", State::Ready)]),
        ],
    }
}

/// What a card shows for its state: its word, and since when a claimed task is held.
#[must_use]
pub fn state_text(state: &State) -> String {
    let word = state_name(state);
    match state {
        State::Claimed(claim) => format!("{word} {}", claim.age),
        State::Done | State::Ready | State::Blocked(_) => word.to_owned(),
    }
}

/// The word for a state.
#[must_use]
pub fn state_name(state: &State) -> &'static str {
    match state {
        State::Done => "done",
        State::Claimed(_) => "claimed",
        State::Ready => "ready",
        State::Blocked(_) => "blocked",
    }
}

#[cfg(test)]
mod tests {
    use task_model::State;
    use task_model::claims::Claim;

    use super::{Board, CARDS_MAX, Card, LANES_MAX, Rect, fixed, state_text};
    use crate::app::testing;
    use crate::model;

    // Goal: the fixed board, a fixture that the binary and the tests share, changes only on
    // purpose: its lanes in their order, and its claimed card with its claim, of which the
    // board draws only the age. Method: pin them, so that a change to them must change this test
    // too.
    #[test]
    fn the_fixed_board_stays_fixed() {
        let board = fixed();
        let plans: Vec<&str> = board.lanes.iter().map(|lane| lane.plan.as_str()).collect();
        assert_eq!(plans, ["strict-rust", "tracking-view", "m0-advection"], "the lanes in order");
        let claimed: Vec<&Card> = board
            .lanes
            .iter()
            .flat_map(|lane| &lane.cards)
            .filter(|card| matches!(card.state, State::Claimed(_)))
            .collect();
        let claim = Claim {
            task: "taskui-scaffold".to_owned(),
            holder: "an agent".to_owned(),
            claimed_at: "2026-12-03T08:20:00Z".to_owned(),
            age: "now".to_owned(),
            tip: "0".repeat(40),
        };
        let card = Card { task: "taskui-scaffold".to_owned(), state: State::Claimed(claim) };
        assert_eq!(claimed, [&card], "one claimed card, with its claim");
    }

    // Goal: the lanes of a board hold each task once, in order, with its own state, and a card's
    // text is that state's word, with a claim's age. Method: the test board's cards by hand.
    #[test]
    fn the_lanes_hold_the_boards_tasks() {
        let drawn = Board::from_model(testing::state().board()).expect("a small board");
        let lanes: Vec<(&str, Vec<(&str, String)>)> = drawn
            .lanes
            .iter()
            .map(|lane| {
                let cards = lane.cards.iter();
                let texts = cards.map(|card| (card.task.as_str(), state_text(&card.state)));
                (lane.plan.as_str(), texts.collect())
            })
            .collect();
        let alpha = vec![
            ("a-done", "done".to_owned()),
            ("a-held", "claimed 5 hours ago".to_owned()),
            ("a-wait", "blocked".to_owned()),
        ];
        let beta = vec![("b-ready", "ready".to_owned())];
        assert_eq!(lanes, [("alpha", alpha), ("beta", beta)], "a lane per plan");
        let held = Claim {
            task: "a-held".to_owned(),
            holder: "ada".to_owned(),
            claimed_at: "2026-12-22T10:00:00Z".to_owned(),
            age: "5 hours ago".to_owned(),
            tip: "f".repeat(40),
        };
        assert_eq!(drawn.lanes[0].cards[1].state, State::Claimed(held), "the claim");
        let waiting = State::Blocked(vec!["a-held".to_owned()]);
        assert_eq!(drawn.lanes[0].cards[2].state, waiting, "what it waits for");
    }

    // Goal: the largest board is drawn, and one with a lane or a card more is an error, not a
    // panic, since a board can come from a file.
    #[test]
    fn a_board_too_large_to_draw_is_refused() {
        let board = |lanes: u16, cards: u16| {
            let task = |lane: u16, row: u16| model::PlanTask {
                identifier: format!("t-{lane}-{row}"),
                title: String::new(),
                depends_on: Vec::new(),
                state: model::TaskState::Ready,
                owner_paths: Vec::new(),
                acceptance: Vec::new(),
                section: String::new(),
            };
            let plan = |lane: u16| model::Plan {
                name: format!("p-{lane}"),
                active: true,
                tasks: (0..cards).map(|row| task(lane, row)).collect(),
            };
            let plans = (0..lanes).map(plan).collect();
            Board::from_model(&model::Board::new(plans).expect("a valid board"))
        };
        assert!(board(LANES_MAX, 1).is_ok(), "as many lanes as fit");
        assert!(board(1, CARDS_MAX).is_ok(), "as many cards as fit");
        let lanes = board(LANES_MAX + 1, 1).expect_err("a lane too many");
        assert_eq!(lanes.to_string(), "65 plans are more than 64 lanes");
        let cards = board(1, CARDS_MAX + 1).expect_err("a card too many");
        assert_eq!(cards.to_string(), "the 257 tasks of `p-0` are more than 256");
    }

    // Goal: each label sits at its place. The lanes stand 16 pixels in from the window's left
    // and top edges and 16 apart, each 260 wide under a heading 28 high; a lane's cards follow
    // 8 below its heading, 48 high and 8 apart. Method: pin the numbers of the first three
    // lanes and rows, which the other tests read from these same functions.
    #[test]
    fn labels_sit_at_their_places() {
        let heading = Rect { left: 16, top: 16, width: 260, height: 28 };
        for (lane, left) in [(0, 16), (1, 292), (2, 568)] {
            assert_eq!(Board::heading(lane), Rect { left, ..heading }, "lane {lane}'s heading");
            for (row, top) in [(0, 52), (1, 108), (2, 164)] {
                let card = Rect { left, top, width: 260, height: 48 };
                assert_eq!(Board::card(lane, row), card, "lane {lane}'s card {row}");
            }
        }
    }
}
