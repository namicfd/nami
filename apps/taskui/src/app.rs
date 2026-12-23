//! The app's state, the board and how the window shows it, and the actions that change it.
//!
//! Plain Rust, so that a script runs an [`Action`] exactly as a click in the window does.
//! [`State::scene`] gives what the window draws and what the text snapshot names.

use std::collections::BTreeSet;

use anyhow::{Result, ensure};

use crate::chart::Chart;
use crate::details::{self, Line};
use crate::headless::WindowSize;
use crate::scene::{Focus, Scene};
use crate::{board, model};

/// The smallest zoom, in percent.
pub const ZOOM_MIN: u16 = 25;

/// The largest zoom, in percent.
pub const ZOOM_MAX: u16 = 400;

/// The farthest that the board moves from its place in either direction, in logical pixels: more
/// than the largest board's size at the largest zoom.
pub const PAN_MAX: i32 = 300_000;

/// The parts of a logical pixel in which a [`Rest`] counts.
const PARTS: i64 = 65_536;

/// The size of the window that shows a state, in logical pixels.
pub const WINDOW: WindowSize = WindowSize { width: 1280, height: 800 };

/// The board and how the window shows it. [`State::new`] refuses a view that does not fit the
/// board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    /// The plans and their tasks.
    board: model::Board,
    /// Where their lanes, cards and edges sit, worked out once from the board.
    chart: Chart,
    /// How the window shows them.
    view: View,
}

/// How the window shows a board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    /// The ID of the selected task, if any.
    pub selected: Option<String>,
    /// How far the board is moved from its place.
    pub pan: Pan,
    /// What rounding the pan to whole pixels cut off. The window does not show it, but the next
    /// zoom around a point starts from it, so that small steps do not add up their roundings.
    pub rest: Rest,
    /// The zoom in percent, from [`ZOOM_MIN`] to [`ZOOM_MAX`]. The board grows from its top left
    /// corner, which stays where it is.
    pub zoom: u16,
    /// How many of the first lines of the selected task's details are scrolled out of the panel;
    /// zero without a selection.
    pub scroll: u16,
    /// The colours.
    pub theme: Theme,
    /// The names of the plans whose lanes show only their heading. An active and a completed
    /// plan of one name fold together.
    pub folded: BTreeSet<String>,
}

/// A distance in logical pixels, each part at most [`PAN_MAX`] either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pan {
    /// The distance to the right.
    pub left: i32,
    /// The distance down.
    pub top: i32,
}

/// A distance of at most half a logical pixel, in 65,536ths of one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rest {
    /// The distance to the right.
    pub left: i16,
    /// The distance down.
    pub top: i16,
}

/// A point of the window in logical pixels, from its top left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Point {
    /// The distance from the window's left side.
    pub left: i32,
    /// The distance from the window's top.
    pub top: i32,
}

/// The colours that a window is drawn in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    /// Light text on a dark background.
    Dark,
    /// Dark text on a light background.
    Light,
}

impl Theme {
    /// Every theme.
    pub const ALL: [Self; 2] = [Self::Dark, Self::Light];

    /// The theme's name in scripts and states.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }
}

/// What a user can do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Selects the task of this ID instead of the one selected before.
    Select(String),
    /// Selects no task.
    Deselect,
    /// Moves the board by this distance.
    Pan(Pan),
    /// Sets the zoom to this many percent.
    Zoom(u16),
    /// Sets the zoom, and moves the board so that what lies at a point of the window stays there.
    ZoomAt {
        /// The zoom to set, in percent.
        percent: u16,
        /// The point, such as the cursor's.
        place: Point,
    },
    /// Scrolls the details down by this many lines, or up by a negative number, and at most to
    /// their first or last line.
    ScrollDetails(i32),
    /// Draws the window in these colours.
    SetTheme(Theme),
    /// Folds the lane of the plan of this name to its heading, or unfolds it.
    ToggleLane(String),
}

impl View {
    /// The view that the app starts with: the board in its place, whole and with nothing
    /// selected.
    #[must_use]
    pub fn initial() -> Self {
        Self {
            selected: None,
            pan: Pan { left: 0, top: 0 },
            rest: Rest { left: 0, top: 0 },
            zoom: board::FULL_SIZE,
            scroll: 0,
            theme: Theme::Dark,
            folded: BTreeSet::new(),
        }
    }
}

impl State {
    /// The state that shows `board` as `view` says.
    ///
    /// # Errors
    ///
    /// When the board is too large to draw, `view` names a task or a plan that the board does not
    /// have, or its zoom, pan or scroll is out of range.
    pub fn new(board: model::Board, view: View) -> Result<Self> {
        let chart = Chart::new(&board)?;
        Self { board, chart, view }.checked()
    }

    /// The state itself, if its view fits its board.
    fn checked(self) -> Result<Self> {
        if let Some(task) = &self.view.selected {
            let mut tasks = self.board.plans().iter().flat_map(|plan| &plan.tasks);
            ensure!(tasks.any(|known| known.identifier == *task), "the board has no task `{task}`");
        }
        for name in &self.view.folded {
            let known = self.board.plans().iter().any(|plan| plan.name == *name);
            ensure!(known, "the board has no plan `{name}`");
        }
        let (scroll, end) = (self.view.scroll, self.scroll_max());
        ensure!(scroll <= end, "the details scroll by at most {end} lines, not {scroll}");
        let zoom = self.view.zoom;
        let allowed = (ZOOM_MIN..=ZOOM_MAX).contains(&zoom);
        ensure!(allowed, "a zoom is from {ZOOM_MIN} to {ZOOM_MAX} percent, not {zoom}");
        let Pan { left, top } = self.view.pan;
        for distance in [left, top] {
            let near = (-PAN_MAX..=PAN_MAX).contains(&distance);
            ensure!(near, "a pan ends at most {PAN_MAX} pixels away, not {distance}");
        }
        Ok(self)
    }

    /// The board that the state shows.
    #[must_use]
    pub fn board(&self) -> &model::Board {
        &self.board
    }

    /// How the window shows the board.
    #[must_use]
    pub fn view(&self) -> &View {
        &self.view
    }

    /// The state after `action`.
    ///
    /// # Errors
    ///
    /// As [`State::new`], for the view that `action` leads to.
    pub fn after(&self, action: &Action) -> Result<Self> {
        let mut next = self.clone();
        let view = &mut next.view;
        match action {
            Action::Select(task) => {
                view.selected = Some(task.clone());
                view.scroll = 0;
            }
            Action::Deselect => {
                view.selected = None;
                view.scroll = 0;
            }
            Action::Pan(distance) => {
                let Pan { left, top } = view.pan;
                view.pan = Pan {
                    left: left.saturating_add(distance.left),
                    top: top.saturating_add(distance.top),
                };
            }
            Action::Zoom(percent) => view.zoom = *percent,
            Action::ZoomAt { percent, place } => {
                (view.pan, view.rest) = pan_around(*place, view, *percent);
                view.zoom = *percent;
            }
            Action::ScrollDetails(lines) => {
                let end = self.scroll_max();
                let aim = i32::from(view.scroll).saturating_add(*lines).clamp(0, end.into());
                view.scroll = u16::try_from(aim).expect("it lies between two u16 numbers");
            }
            Action::SetTheme(theme) => view.theme = *theme,
            Action::ToggleLane(plan) => {
                if !view.folded.remove(plan) {
                    let added = view.folded.insert(plan.clone());
                    assert!(added, "`{plan}` was not folded");
                }
            }
        }
        next.checked()
    }

    /// The lines of the selected task's details; none without a selection.
    fn details(&self) -> Vec<Line> {
        let named = |name: &String| self.view.selected.as_ref() == Some(name);
        let plans = self.board.plans().iter();
        let mut tasks = plans.flat_map(|plan| plan.tasks.iter().map(move |task| (plan, task)));
        let found = tasks.find(|(_, task)| named(&task.identifier));
        found.map_or_else(Vec::new, |(plan, task)| details::lines(plan, task))
    }

    /// The farthest that the details scroll: until only their last line is left.
    fn scroll_max(&self) -> u16 {
        u16::try_from(self.details().len().saturating_sub(1)).unwrap_or(u16::MAX)
    }

    /// What a window of `window`'s size shows.
    #[must_use]
    pub fn scene(&self, window: WindowSize) -> Scene {
        let focus = self.view.selected.as_ref().map(|task| Focus {
            task: task.clone(),
            chain: self.board.chain(task).into_iter().map(str::to_owned).collect(),
            details: self.details(),
        });
        Scene::new(&self.chart, &self.view, focus, window)
    }
}

impl From<Point> for Pan {
    /// The way from the window's corner to `value`.
    fn from(value: Point) -> Self {
        Self { left: value.left, top: value.top }
    }
}

/// The pan and its rest with which the board at the zoom `percent` has at `place` what it has there
/// in `view`. The pan is rounded to the nearest pixel, and the rest is what that cuts off.
fn pan_around(place: Point, view: &View, percent: u16) -> (Pan, Rest) {
    assert!(view.zoom > 0, "a zoom is positive");
    let moved = |spot: i32, pan: i32, rest: i16| {
        let corner = i64::from(pan) * PARTS + i64::from(rest);
        // The distance from the board's corner to the place grows with the zoom.
        let distance = (i64::from(spot) * PARTS - corner) * i64::from(percent);
        let old = i64::from(view.zoom);
        let grown = (2 * distance + old).div_euclid(2 * old);
        let left = i64::from(spot) * PARTS - grown;
        let whole = (left + PARTS.div_euclid(2)).div_euclid(PARTS);
        let part = i16::try_from(left - whole * PARTS).expect("at most half a pixel is cut off");
        // One out of an i32's range is out of the pan's range too, which refuses it.
        let near = i32::try_from(whole).unwrap_or(if whole < 0 { i32::MIN } else { i32::MAX });
        (near, part)
    };
    let (left, left_rest) = moved(place.left, view.pan.left, view.rest.left);
    let (top, top_rest) = moved(place.top, view.pan.top, view.rest.top);
    (Pan { left, top }, Rest { left: left_rest, top: top_rest })
}

/// A board for the tests of the modules that show one.
#[cfg(test)]
pub(crate) mod testing {
    use super::{State, View};
    use crate::model::{Board, Holding, Plan, PlanTask, TaskState};

    /// Two plans: `alpha` with a done, a claimed and a blocked task, and `beta` with a ready one.
    pub(crate) fn state() -> State {
        let task = |name: &str, depends_on: &[&str], state: TaskState| PlanTask {
            identifier: name.to_owned(),
            title: format!("The task {name}"),
            depends_on: depends_on.iter().map(|&other| other.to_owned()).collect(),
            state,
            owner_paths: Vec::new(),
            acceptance: Vec::new(),
            section: String::new(),
        };
        let held = TaskState::Claimed(Holding {
            holder: "ada".to_owned(),
            session: Some("s-1".to_owned()),
            claimed_at: "2026-12-22T10:00:00Z".to_owned(),
            age: "5 hours ago".to_owned(),
            tip: "f".repeat(40),
        });
        let waiting = TaskState::Blocked {
            waiting: vec!["a-held".to_owned()],
            can_stack_on: vec!["task/a-held".to_owned()],
        };
        let alpha = vec![
            task("a-done", &[], TaskState::Done),
            task("a-held", &["a-done"], held),
            task("a-wait", &["a-held"], waiting),
        ];
        let beta = vec![task("b-ready", &[], TaskState::Ready)];
        let plans = [("alpha", alpha), ("beta", beta)];
        let board = Board::new(
            plans
                .into_iter()
                .map(|(name, tasks)| Plan { name: name.to_owned(), active: true, tasks })
                .collect(),
        );
        State::new(board.expect("a valid board"), View::initial()).expect("a valid state")
    }
}

#[cfg(test)]
mod tests {
    use super::testing::state;
    use super::{Action, PAN_MAX, Pan, Point, State, Theme, ZOOM_MAX, ZOOM_MIN};

    /// The state after `actions`, which it accepts.
    fn after(actions: &[Action]) -> State {
        let run = |shown: State, action: &Action| shown.after(action).expect("a valid action");
        actions.iter().fold(state(), run)
    }

    // Goal: each action changes its part of the view and no other, and its opposite undoes it:
    // pans add up, a second selection replaces the first, a zoom is set and not multiplied, and
    // a lane toggled twice is unfolded. Method: the views written out by hand.
    #[test]
    fn each_action_changes_its_part_of_the_view() {
        let start = state();
        let select = |task: &str| Action::Select(task.to_owned());
        let selected = after(&[select("a-done"), select("b-ready")]);
        assert_eq!(selected.view().selected.as_deref(), Some("b-ready"), "the last selection");
        assert_eq!(selected.after(&Action::Deselect).expect("valid"), start, "nothing selected");
        let away = Action::Pan(Pan { left: 30, top: -20 });
        let moved = after(&[away.clone(), away]);
        assert_eq!(moved.view().pan, Pan { left: 60, top: -40 }, "pans add up");
        let home = Action::Pan(Pan { left: -60, top: 40 });
        assert_eq!(moved.after(&home).expect("valid"), start, "back in its place");
        let zoomed = after(&[Action::Zoom(50), Action::Zoom(200)]);
        assert_eq!(zoomed.view().zoom, 200, "the last zoom");
        assert_eq!(zoomed.after(&Action::Zoom(100)).expect("valid"), start, "its full size");
        let toggle = Action::ToggleLane("alpha".to_owned());
        let folded = state().after(&toggle).expect("valid");
        assert!(folded.view().folded.contains("alpha"), "alpha is folded");
        assert_eq!(folded.view().folded.len(), 1, "beta is not");
        assert_eq!(folded.after(&toggle).expect("valid"), start, "unfolded again");
    }

    // Goal: an action that names no task or plan of the board, or leads out of a range, is an
    // error that says why, and the ends of the ranges are allowed.
    #[test]
    fn an_action_that_does_not_fit_the_board_is_refused() {
        let start = state();
        for (action, expected) in [
            (Action::Select("alpha".to_owned()), "the board has no task `alpha`"),
            (Action::ToggleLane("a-done".to_owned()), "the board has no plan `a-done`"),
            (Action::Zoom(ZOOM_MIN - 1), "a zoom is from 25 to 400 percent, not 24"),
            (Action::Zoom(ZOOM_MAX + 1), "a zoom is from 25 to 400 percent, not 401"),
            (
                Action::Pan(Pan { left: PAN_MAX + 1, top: 0 }),
                "a pan ends at most 300000 pixels away, not 300001",
            ),
            (
                Action::Pan(Pan { left: 0, top: i32::MIN }),
                "a pan ends at most 300000 pixels away, not -2147483648",
            ),
        ] {
            let error = start.after(&action).expect_err("it does not fit");
            assert_eq!(error.to_string(), expected, "{action:?}");
        }
        let ends = Action::Pan(Pan { left: PAN_MAX, top: -PAN_MAX });
        for allowed in [Action::Zoom(ZOOM_MIN), Action::Zoom(ZOOM_MAX), ends] {
            assert!(start.after(&allowed).is_ok(), "{allowed:?} is within its range");
        }
    }

    // Goal: the details scroll by lines between their first and their last one, and another
    // selection, or none, starts at the top again. Method: a task with ten lines of details.
    #[test]
    fn the_details_scroll_between_their_ends() {
        let held = after(&[Action::Select("a-held".to_owned())]);
        let scrolled = |from: &State, lines: i32| {
            let next = from.after(&Action::ScrollDetails(lines)).expect("a scroll");
            next.view().scroll
        };
        assert_eq!(scrolled(&held, 3), 3, "three lines down");
        assert_eq!(scrolled(&held, -1), 0, "at the top");
        assert_eq!(scrolled(&held, i32::MAX), 9, "the last line stays");
        let down = held.after(&Action::ScrollDetails(4)).expect("a scroll");
        assert_eq!(scrolled(&down, i32::MIN), 0, "back to the top");
        for action in [Action::Select("a-held".to_owned()), Action::Deselect] {
            assert_eq!(down.after(&action).expect("valid").view().scroll, 0, "{action:?}");
        }
        assert_eq!(scrolled(&state(), 5), 0, "no details, no lines");
        let mut view = down.view().clone();
        view.scroll = 10;
        let error = State::new(down.board().clone(), view).expect_err("a line too far");
        assert_eq!(error.to_string(), "the details scroll by at most 9 lines, not 10");
    }

    // Goal: a theme is set, and nothing else changes with it.
    #[test]
    fn a_theme_changes_only_the_colours() {
        let light = after(&[Action::SetTheme(Theme::Light)]);
        assert_eq!(light.view().theme, Theme::Light, "the light theme");
        assert_eq!(light.after(&Action::SetTheme(Theme::Dark)).expect("valid"), state(), "back");
    }

    // Goal: a zoom around a point that would leave the board out of the pan's range is refused
    // like a pan that does, however far the point is.
    #[test]
    fn a_zoom_around_a_far_point_is_refused() {
        for left in [2 * PAN_MAX, i32::MAX, i32::MIN] {
            let far = Action::ZoomAt { percent: ZOOM_MAX, place: Point { left, top: 0 } };
            let error = state().after(&far).expect_err("too far").to_string();
            assert!(error.starts_with("a pan ends at most 300000 pixels away"), "{error}");
        }
    }
}
