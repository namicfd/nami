//! The lanes of task cards that taskui draws, and where each label of the fixed board sits.
//!
//! [`Chart::new`](crate::chart::Chart::new) places the lanes and cards of the plans by their
//! dependencies instead.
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

/// The width of a card, of a heading and of a lane with one card in each row, in logical pixels.
pub const LANE_WIDTH: u16 = 260;

/// The height of a lane's heading, in logical pixels.
pub const HEADING_HEIGHT: u16 = 28;

/// The height of a card, in logical pixels.
pub const CARD_HEIGHT: u16 = 48;

/// The space between two cards, in logical pixels.
pub const CARD_GAP: u16 = 8;

/// A board: one lane per plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Board {
    /// The lanes: those of the fixed board from left to right, others in the plans' order.
    pub lanes: Vec<Lane>,
}

/// One plan's lane of task cards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lane {
    /// The lane's heading: the plan's name.
    pub plan: String,
    /// The plan's tasks: those of the fixed board from top to bottom, others in the plan's order.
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

/// Which card of a board: its lane and its row there, both counted from zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardPlace {
    /// The lane.
    pub lane: u16,
    /// The row in the lane.
    pub row: u16,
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

    /// Where the card at `place` sits.
    ///
    /// # Panics
    ///
    /// Panics if the lane is not below [`LANES_MAX`] or the row not below [`CARDS_MAX`].
    #[must_use]
    pub fn card(place: CardPlace) -> Rect {
        let CardPlace { lane, row } = place;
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
                areas.push(Self::card(CardPlace { lane: index, row }));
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
pub(crate) fn drawn_state(task: &str, state: &TaskState) -> State {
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

    use super::{Board, CARDS_MAX, Card, CardPlace, LANES_MAX, Rect, fixed, state_text};
    use crate::app::{
        Action, Pan, Point, Scope, State as Shown, View, WINDOW, ZOOM_MAX, ZOOM_MIN, testing,
    };
    #[cfg(not(target_os = "macos"))]
    use crate::headless::{SceneWindow, Shot};
    use crate::{model, snapshot};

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
                assert_eq!(Board::card(CardPlace { lane, row }), card, "lane {lane}'s card {row}");
            }
        }
    }

    /// The state after `action` on `before`, as `window` then shows it: its text snapshot, and its
    /// picture.
    #[cfg(not(target_os = "macos"))]
    fn act(window: &mut SceneWindow, before: &Shown, action: &Action) -> (Shown, String, Shot) {
        let after = before.after(action).expect("the action fits the board");
        let scene = after.scene(WINDOW);
        let text = snapshot::text(&scene);
        window.show(scene).expect("the window is open");
        (after, text, window.shot().expect("it renders (see headless.rs's tests)"))
    }

    /// The pixels of `shot` in the place `rect`.
    #[cfg(not(target_os = "macos"))]
    fn part(shot: &Shot, rect: Rect) -> Vec<image::Rgba<u8>> {
        assert!(shot.scale.total_cmp(&2.0).is_eq(), "a headless window has two pixels per point");
        let across = u32::from(rect.left) * 2..u32::from(rect.left + rect.width) * 2;
        let down = u32::from(rect.top) * 2..u32::from(rect.top + rect.height) * 2;
        down.flat_map(|row| across.clone().map(move |column| (column, row)))
            .map(|(column, row)| *shot.image.get_pixel(column, row))
            .collect()
    }

    // Goal: selecting a card keeps its dependencies and dependants, direct and through others and
    // in other plans, as they are, and dims every other card and edge; deselecting restores the
    // board. Method: run the actions on a headless window. The test board gains a task that shares
    // only a dependency with the selected one, and one in the other plan that waits for it. The
    // state, the snapshot written out by hand, and the pixels of a card of each kind are checked.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn selecting_a_card_focuses_its_chain() {
        let mut plans = testing::state().board().plans().to_vec();
        for (plan, name, dependency) in [(0, "a-side", "a-done"), (1, "b-last", "a-wait")] {
            let mut task = plans[1].tasks[0].clone();
            name.clone_into(&mut task.identifier);
            task.depends_on = vec![dependency.to_owned()];
            plans[plan].tasks.push(task);
        }
        let board = model::Board::new(plans).expect("a valid board");
        let start = Shown::new(board, testing::whole()).expect("a valid state");
        let mut window = SceneWindow::open(start.scene(WINDOW), WINDOW).expect("a window");
        let plain = window.shot().expect("it renders");
        let select = Action::Select("a-held".to_owned());
        let (selected, text, focused) = act(&mut window, &start, &select);
        assert_eq!(selected.view().selected.as_deref(), Some("a-held"), "the state");
        let (board_lines, details) = text.split_at(text.find("details ").expect("the details"));
        let expected = "edge a-done->a-side \"\" at 44,100 277x9 dimmed\n\
                        edge a-done->a-held \"\" at 44,100 1x9\n\
                        edge a-held->a-wait \"\" at 44,156 1x9\n\
                        edge a-wait->b-last \"\" at 44,212 553x9\n\
                        lane alpha \"alpha\" at 16,16 260x28\n\
                        card a-done \"done\" at 16,52 260x48\n\
                        card a-held \"claimed 5 hours ago\" at 16,108 260x48 selected\n\
                        card a-side \"ready\" at 292,108 260x48 dimmed\n\
                        card a-wait \"blocked\" at 16,164 260x48\n\
                        lane beta \"beta\" at 568,16 260x28\n\
                        card b-ready \"ready\" at 568,52 260x48 dimmed\n\
                        card b-last \"ready\" at 568,220 260x48\n";
        assert_eq!(board_lines, expected, "the chain is not dimmed, the rest is");
        assert!(details.starts_with("details a-held "), "{details}");
        for (chained, lane, row) in [(true, 0, 0), (true, 0, 2), (false, 1, 1), (true, 2, 3)] {
            let place = Board::card(CardPlace { lane, row });
            let same = part(&plain, place) == part(&focused, place);
            assert_eq!(same, chained, "the card in row {row} of column {lane}");
        }
        let (restored, _, again) = act(&mut window, &selected, &Action::Deselect);
        assert_eq!(restored, start, "nothing is selected");
        let pixels = again.image.pixels().zip(plain.image.pixels());
        assert_eq!(pixels.filter(|(one, other)| one != other).count(), 0, "the board as it was");
    }

    // Goal: the panel shows the selected task's title, state, claim, owner paths, acceptance tests
    // and section of `plan.md`, scrolls, and is gone without a selection. Method: run the actions
    // on a headless window and compare the panel's line of the snapshot with one written out by
    // hand; the panel's place holds the background before, and more colours after.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_details_show_the_plan_section_and_the_claim() {
        let mut plans = testing::state().board().plans().to_vec();
        let task = &mut plans[0].tasks[1];
        task.owner_paths = vec!["apps/one".to_owned(), "apps/two".to_owned()];
        task.acceptance = vec!["one::tests::it_holds".to_owned()];
        "Draw it\nwell.\n\n- And test it.".clone_into(&mut task.section);
        let board = model::Board::new(plans).expect("a valid board");
        let start = Shown::new(board, View::initial()).expect("a valid state");
        let mut window = SceneWindow::open(start.scene(WINDOW), WINDOW).expect("a window");
        let panel = Rect { left: 900, top: 0, width: 380, height: 800 };
        let colours = |shot: &Shot| {
            let mut pixels = part(shot, panel);
            pixels.sort_unstable_by_key(|pixel| pixel.0);
            pixels.dedup();
            pixels.len()
        };
        assert_eq!(colours(&window.shot().expect("it renders")), 1, "no panel yet");
        let select = Action::Select("a-held".to_owned());
        let (selected, text, shot) = act(&mut window, &start, &select);
        let tip = "f".repeat(40);
        let last = "Plan\\nDraw it well.\\n- And test it.\" at 900,0 380x800\n";
        let expected = format!(
            "details a-held \"a-held\\nThe task a-held\\nclaimed 5 hours ago\\nheld by ada\\n\
             session s-1\\nsince 2026-12-22T10:00:00Z\\nbranch tip {tip}\\nin plan alpha\\n\
             Depends on\\na-done\\nOwner paths\\napps/one\\napps/two\\n\
             Acceptance tests\\none::tests::it_holds\\n{last}"
        );
        assert!(text.ends_with(&expected), "{text}");
        assert!(colours(&shot) > 2, "the panel and its text are drawn");
        let (scrolled, rest, moved) = act(&mut window, &selected, &Action::ScrollDetails(15));
        assert_eq!(scrolled.view().scroll, 15, "the state");
        assert!(rest.ends_with(&format!("details a-held \"{last}")), "{rest}");
        let same = part(&moved, panel) == part(&shot, panel);
        assert!(!same, "the text moved");
        let (_, without, closed) = act(&mut window, &scrolled, &Action::Deselect);
        assert!(!without.contains("details "), "{without}");
        assert_eq!(colours(&closed), 1, "the panel is gone");
    }

    // Goal: a zoom around the cursor leaves what is under it there, to the pixel that rounding to
    // whole pixels costs, in and out and with the board moved. Method: put the cursor on the lower
    // right corner of a card, zoom, and read where that corner is then; with the plain zoom, which
    // grows from the board's corner, it moves.
    #[test]
    fn zoom_keeps_the_point_under_the_cursor() {
        let corner = |shown: &Shown| {
            let scene = shown.scene(WINDOW);
            let card = scene.elements.iter().find(|element| element.identifier == "a-wait");
            let area = card.expect("the card is visible").area;
            let end = |start: i16, length: u16| i32::from(start) + i32::from(length);
            Point { left: end(area.left, area.width), top: end(area.top, area.height) }
        };
        let moved = Action::Pan(Pan { left: 213, top: 87 });
        let start = testing::state().after(&moved).expect("a pan");
        for (first, percent) in
            [(100, 104), (100, 57), (100, ZOOM_MAX), (ZOOM_MIN, ZOOM_MAX), (333, ZOOM_MIN)]
        {
            let before = start.after(&Action::Zoom(first)).expect("a zoom");
            let place = corner(&before);
            let after = before.after(&Action::ZoomAt { percent, place }).expect("a zoom");
            assert_eq!(after.view().zoom, percent, "the zoom is set");
            let now = corner(&after);
            let off = now.left.abs_diff(place.left).max(now.top.abs_diff(place.top));
            assert!(off <= 1, "from {first} to {percent}: {place:?} went to {now:?}");
            let plain = corner(&before.after(&Action::Zoom(percent)).expect("a zoom"));
            assert!(plain.left.abs_diff(place.left) > 1, "the plain zoom moves it");
        }
    }

    /// The board of the tests with more tasks in `beta`: two done ones, one that waits for the
    /// ready one, and one that waits for that; and with a completed plan `gamma`.
    fn grown() -> model::Board {
        let mut plans = testing::state().board().plans().to_vec();
        let task = |name: &str, needs: &[&str], state: model::TaskState| model::PlanTask {
            identifier: name.to_owned(),
            title: format!("The task {name}"),
            depends_on: needs.iter().map(|&other| other.to_owned()).collect(),
            state,
            owner_paths: Vec::new(),
            acceptance: Vec::new(),
            section: String::new(),
        };
        let blocked = |other: &str| model::TaskState::Blocked {
            waiting: vec![other.to_owned()],
            can_stack_on: Vec::new(),
        };
        plans[1].tasks.extend([
            task("b-old", &[], model::TaskState::Done),
            task("b-older", &["b-old"], model::TaskState::Done),
            task("b-next", &["b-ready", "b-older"], blocked("b-ready")),
            task("b-then", &["b-next"], blocked("b-next")),
        ]);
        plans.push(model::Plan {
            name: "gamma".to_owned(),
            active: false,
            tasks: vec![task("g-old", &[], model::TaskState::Done)],
        });
        model::Board::new(plans).expect("a valid board")
    }

    // Goal: the app starts with the now view, which has a card for each claimed and ready task and
    // for the next layer after them, and counts the finished tasks in their plan's heading, and the
    // later ones too; one action shows every task. Method: the snapshot of the grown board, written
    // out by hand, and the cards after the action.
    #[test]
    fn finished_tasks_fold_into_a_count_per_plan() {
        let start = Shown::new(grown(), View::initial()).expect("a valid state");
        assert_eq!(start.view().scope, Scope::Now, "the default");
        let expected = "edge a-held->a-wait \"\" at 44,100 1x9\n\
                        edge b-ready->b-next \"\" at 320,100 1x9\n\
                        lane alpha \"alpha: 1 done\" at 16,16 260x28\n\
                        card a-held \"claimed 5 hours ago\" at 16,52 260x48\n\
                        card a-wait \"blocked\" at 16,108 260x48\n\
                        lane beta \"beta: 2 done, 1 later\" at 292,16 260x28\n\
                        card b-ready \"ready\" at 292,52 260x48\n\
                        card b-next \"blocked\" at 292,108 260x48\n\
                        lane gamma \"gamma: 1 done\" at 568,16 260x28\n";
        assert_eq!(snapshot::text(&start.scene(WINDOW)), expected, "the now view");
        let every = start.after(&Action::Show(Scope::Everything)).expect("it is small");
        let text = snapshot::text(&every.scene(WINDOW));
        let cards = text.lines().filter(|line| line.starts_with("card ")).count();
        assert_eq!(cards, 9, "every task has a card: {text}");
        assert!(!text.contains(": "), "no heading counts: {text}");
        let back = every.after(&Action::Show(Scope::Now)).expect("it is small");
        assert_eq!(back, start, "the now view again");
    }

    // Goal: a search keeps the cards bright whose ID or title holds its text, in any case, and dims
    // the others and every edge that does not join two of them; it goes before a selection, says
    // how many tasks it found and how many of them have no card, and its end restores the board.
    // Method: the cards' lines of the snapshot, by hand.
    #[test]
    fn search_dims_the_cards_that_do_not_match() {
        let start = Shown::new(grown(), View::initial()).expect("a valid state");
        let search = |shown: &Shown, text: &str| {
            shown.after(&Action::Search(Some(text.to_owned()))).expect("a short text")
        };
        let read = |shown: &Shown| {
            let text = snapshot::text(&shown.scene(WINDOW));
            let bright = |line: &&str| line.starts_with("card ") && !line.ends_with(" dimmed");
            let names = text.lines().filter(bright).filter_map(|line| line.split(' ').nth(1));
            let cards: Vec<String> = names.map(str::to_owned).collect();
            let edges = text.lines().filter(|line| line.starts_with("edge "));
            let dimmed = edges.filter(|line| line.ends_with(" dimmed")).count();
            let status = text.lines().last().filter(|line| line.starts_with("status "));
            (cards, dimmed, status.map(str::to_owned))
        };
        let names = |cards: &[&str]| cards.iter().map(|&card| card.to_owned()).collect();
        let status = |text: &str| Some(format!("status status {text:?} at 0,772 1280x28"));
        let every = (names(&["a-held", "a-wait", "b-ready", "b-next"]), 0, None);
        assert_eq!(read(&start), every, "no search");
        let found = search(&start, "B-");
        let expected =
            (names(&["b-ready", "b-next"]), 1, status("search \"B-\": 5 of 9 tasks, 3 not shown"));
        assert_eq!(read(&found), expected, "by ID, in any case");
        let title = search(&found, "task a-H");
        let one = (names(&["a-held"]), 2, status("search \"task a-H\": 1 of 9 tasks"));
        assert_eq!(read(&title), one, "by title");
        let selected = title.after(&Action::Select("b-next".to_owned())).expect("a task");
        let text = snapshot::text(&selected.scene(WINDOW));
        assert!(text.contains(" 260x48 selected dimmed\n"), "the search goes first: {text}");
        let none = (names(&[]), 2, status("search \"zebra\": 0 of 9 tasks"));
        assert_eq!(read(&search(&start, "zebra")), none, "nothing matches");
        let begun = read(&search(&start, ""));
        assert_eq!((begun.0, begun.1), (every.0, 0), "an empty search dims nothing");
        let ended = found.after(&Action::Search(None)).expect("valid");
        assert_eq!(ended, start, "the board as it was");
    }
}
