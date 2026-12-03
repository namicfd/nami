//! The board that taskui draws: lanes of task cards, and where each label sits in the window.
//!
//! Plain data, so that tests check it without rendering. The binary draws a fixed board for
//! now; the board of the real plans and claims comes later. A card's state is the state that
//! `cargo xtask task status` reports, so the two cannot drift apart.

use xtask::task::State;
use xtask::task::claims::Claim;

/// The most lanes a board holds, so that every coordinate fits in a `u16`.
pub const LANES_MAX: u16 = 64;

/// The most cards a lane holds, so that every coordinate fits in a `u16`.
pub const CARDS_MAX: u16 = 256;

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
    /// Where the heading of lane `lane`, counted from zero, sits.
    ///
    /// # Panics
    ///
    /// Panics if `lane` is not below [`LANES_MAX`].
    #[must_use]
    pub fn heading(lane: u16) -> Rect {
        assert!(lane < LANES_MAX, "lane {lane} is below {LANES_MAX}");
        let rect =
            Rect { left: lane_left(lane), top: GAP, width: LANE_WIDTH, height: HEADING_HEIGHT };
        assert!(rect.left >= GAP, "a lane keeps the margin: {rect:?}");
        rect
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

/// The left edge of lane `lane`.
fn lane_left(lane: u16) -> u16 {
    assert!(lane < LANES_MAX, "lane {lane} is below {LANES_MAX}");
    let left = u32::from(GAP) + u32::from(lane) * u32::from(LANE_WIDTH + GAP);
    u16::try_from(left).expect("LANES_MAX keeps every lane within u16")
}

/// The board the binary draws: three lanes with a card in each of the four states.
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
    let board = Board {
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
    };
    assert_eq!(board.lanes.len(), 3, "the fixed board has three lanes");
    board
}

/// The word a card shows for its state.
#[must_use]
pub fn state_name(state: &State) -> &'static str {
    let name = match state {
        State::Done => "done",
        State::Claimed(_) => "claimed",
        State::Ready => "ready",
        State::Blocked(_) => "blocked",
    };
    assert!(!name.is_empty(), "every state has a name");
    name
}
