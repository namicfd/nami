//! The app's state, the board and how the window shows it, and the actions that change it.
//!
//! Plain Rust, so that a script runs an [`Action`] exactly as a click in the window does.
//! [`State::scene`] gives what the window draws and what the text snapshot names.

use std::collections::BTreeSet;

use anyhow::{Result, bail, ensure};

use crate::chart::Chart;
use crate::headless::WindowSize;
use crate::scene::{Focus, Highlights, Scene};
use crate::{board, details, model};

/// The smallest zoom, in percent.
pub const ZOOM_MIN: u16 = 25;

/// The largest zoom, in percent.
pub const ZOOM_MAX: u16 = 400;

/// The farthest that the board moves from its place in either direction, in logical pixels: more
/// than the largest board's size at the largest zoom.
pub const PAN_MAX: i32 = 300_000;

/// The parts of a logical pixel in which a [`Rest`] counts.
const PARTS: i64 = 65_536;

/// The most characters of a search's text.
pub const QUERY_MAX: u32 = 100;

/// The size of the window that shows a state, in logical pixels.
pub const WINDOW: WindowSize = WindowSize { width: 1280, height: 800 };

/// The board and how the window shows it. [`State::new`] refuses a view that does not fit the
/// board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    /// The plans and their tasks.
    board: model::Board,
    /// The IDs of the tasks that have a card, as `view` chooses them.
    shown: BTreeSet<String>,
    /// Where the lanes, cards and edges sit, worked out from the board and `shown`.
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
    /// Which tasks have a card.
    pub scope: Scope,
    /// The text that is searched for, at most [`QUERY_MAX`] characters; `None` without a search.
    /// An empty one is a search that has just begun, and dims nothing.
    pub query: Option<String>,
    /// True while the critical path is highlighted.
    pub critical: bool,
    /// The IDs of the tasks that a refresh changed and that were not selected since.
    pub changed: BTreeSet<String>,
    /// Why the last refresh failed or could not start; `None` otherwise. The board is then the one
    /// before it.
    pub problem: Option<String>,
}

/// Which tasks have a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// The now view: the claimed and ready tasks and the next layer after them. The selected and
    /// the changed tasks, and those of the critical path while it is highlighted, are there too,
    /// whatever their state. A lane's heading counts the others.
    Now,
    /// Every task.
    Everything,
}

impl Scope {
    /// Every scope.
    pub const ALL: [Self; 2] = [Self::Now, Self::Everything];

    /// The scope's name in scripts and states.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Now => "now",
            Self::Everything => "everything",
        }
    }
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
    /// Shows the tasks of this scope.
    Show(Scope),
    /// Searches for the tasks whose ID or title holds this text, instead of the text before; `None`
    /// ends the search.
    Search(Option<String>),
    /// Highlights the critical path, or no longer.
    ToggleCriticalPath,
    /// Reads the plans and claims again. A state cannot do that by itself: [`crate::live::step`]
    /// reads them for a script and the window for a key.
    Refresh,
}

impl View {
    /// The view that the app starts with: the now view, in its place and with nothing selected.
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
            scope: Scope::Now,
            query: None,
            critical: false,
            changed: BTreeSet::new(),
            problem: None,
        }
    }
}

impl State {
    /// The state that shows `board` as `view` says.
    ///
    /// # Errors
    ///
    /// When the board is too large to draw, `view` names a task or a plan that the board does not
    /// have, its zoom, pan or scroll is out of range, or its search is too long.
    pub fn new(board: model::Board, view: View) -> Result<Self> {
        let shown = shown(&board, &view);
        let chart = Chart::of_shown(&board, &shown)?;
        Self { board, shown, chart, view }.checked()
    }

    /// The state itself, if its view fits its board.
    fn checked(self) -> Result<Self> {
        for task in self.view.selected.iter().chain(&self.view.changed) {
            let mut tasks = self.board.plans().iter().flat_map(|plan| &plan.tasks);
            ensure!(tasks.any(|known| known.identifier == *task), "the board has no task `{task}`");
        }
        for name in &self.view.folded {
            let known = self.board.plans().iter().any(|plan| plan.name == *name);
            ensure!(known, "the board has no plan `{name}`");
        }
        let (scroll, end) = (self.view.scroll, self.scroll_max());
        ensure!(scroll <= end, "the details scroll by at most {end} lines, not {scroll}");
        // #[gamma::skip(literal.int_increment, reason = "0 and 1 are both below QUERY_MAX")]
        let letters = self.view.query.as_ref().map_or(0, |query| query.chars().count());
        let short = u32::try_from(letters).is_ok_and(|count| count <= QUERY_MAX);
        ensure!(short, "a search has at most {QUERY_MAX} characters, not {letters}");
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
    /// As [`State::new`], for the view that `action` leads to, and for [`Action::Refresh`].
    pub fn after(&self, action: &Action) -> Result<Self> {
        let mut next = self.clone();
        let view = &mut next.view;
        match action {
            Action::Select(task) => {
                view.selected = Some(task.clone());
                view.scroll = 0;
                // #[gamma::skip(bool_expr.negate, reason = "the result is dropped")]
                let _: bool = view.changed.remove(task);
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
            Action::Show(scope) => view.scope = *scope,
            Action::Search(query) => view.query.clone_from(query),
            Action::ToggleCriticalPath => view.critical = !view.critical,
            Action::Refresh => bail!("a refresh reads the plans and claims, which a state cannot"),
        }
        let shown = shown(&next.board, &next.view);
        // #[gamma::skip(cond.always_true, reason = "the same tasks give the same chart")]
        if shown != next.shown {
            next.chart = Chart::of_shown(&next.board, &shown)?;
            next.shown = shown;
        }
        next.checked()
    }

    /// The state that shows `board`, read after this state's, in the same view. The tasks that
    /// changed show as changed, but for the selected one, whose details show the change. What the
    /// view says of tasks and plans that are gone is dropped.
    ///
    /// # Errors
    ///
    /// When the board is too large to draw.
    pub fn refreshed(&self, board: model::Board) -> Result<Self> {
        let mut view = self.view.clone();
        let tasks = board.plans().iter().flat_map(|plan| &plan.tasks);
        let known: BTreeSet<&str> = tasks.map(|task| task.identifier.as_str()).collect();
        view.changed.extend(board.changed_since(&self.board).into_iter().map(str::to_owned));
        view.changed.retain(|task| known.contains(task.as_str()));
        view.selected = view.selected.filter(|task| known.contains(task.as_str()));
        if let Some(task) = &view.selected {
            // #[gamma::skip(bool_expr.negate, reason = "the result is dropped")]
            let _: bool = view.changed.remove(task);
        }
        view.folded.retain(|name| board.plans().iter().any(|plan| plan.name == *name));
        view.scroll = view.scroll.min(scroll_max(&board, view.selected.as_deref()));
        view.problem = None;
        Self::new(board, view)
    }

    /// This state after a refresh that failed or could not start for `reason`: the same board, and
    /// the reason.
    #[must_use]
    pub fn not_refreshed(&self, reason: String) -> Self {
        assert!(!reason.is_empty(), "there is a reason");
        let mut next = self.clone();
        next.view.problem = Some(reason);
        next
    }

    /// The farthest that the details scroll: until only their last line is left.
    fn scroll_max(&self) -> u16 {
        scroll_max(&self.board, self.view.selected.as_deref())
    }

    /// What a window of `window`'s size shows.
    #[must_use]
    pub fn scene(&self, window: WindowSize) -> Scene {
        let selected = self.view.selected.as_deref();
        let focus = selected.and_then(|name| found(&self.board, name)).map(|(plan, task)| Focus {
            task: task.identifier.clone(),
            state: board::drawn_state(&task.identifier, &task.state),
            details: details::lines(plan, task),
        });
        let path = self.is_path_bright().then(|| {
            self.board.critical_path().into_iter().map(str::to_owned).collect::<Vec<String>>()
        });
        let highlights = Highlights { bright: self.bright(), path, focus, status: self.status() };
        Scene::new(&self.chart, &self.view, highlights, window)
    }

    /// True if the critical path is what stays bright: it is highlighted, and no search has a text.
    fn is_path_bright(&self) -> bool {
        self.view.critical && self.view.query.as_ref().is_none_or(String::is_empty)
    }

    /// The IDs of the tasks that stay bright while the others are dimmed: those that a search
    /// finds, or else those of the critical path while it is highlighted, or else the selected
    /// task's chain. `None` if nothing is dimmed.
    fn bright(&self) -> Option<BTreeSet<String>> {
        let View { selected, query, .. } = &self.view;
        let names: BTreeSet<&str> = if let Some(text) = query.as_ref().filter(|q| !q.is_empty()) {
            self.board.matching(text)
        } else if self.is_path_bright() {
            self.board.critical_path().into_iter().collect()
        } else {
            self.board.chain(selected.as_ref()?)
        };
        Some(names.into_iter().map(str::to_owned).collect())
    }

    /// The text of the status line: a failed refresh, the search with what it found, the critical
    /// path's length and the number of changed tasks. `None` if there is nothing to say.
    fn status(&self) -> Option<String> {
        let View { query, critical, changed, problem, .. } = &self.view;
        let mut parts = Vec::new();
        if let Some(reason) = problem {
            let words: Vec<&str> = reason.split_whitespace().collect();
            parts.push(format!("not refreshed: {}", words.join(" ")));
        }
        match query.as_deref() {
            None => {}
            Some("") => parts.push("search: type an ID or a title".to_owned()),
            Some(text) => parts.push(self.found_text(text)),
        }
        if *critical {
            parts.push(format!("critical path: {} unfinished", self.board.critical_path().len()));
        }
        if !changed.is_empty() {
            parts.push(format!("{} changed", changed.len()));
        }
        (!parts.is_empty()).then(|| parts.join(" | "))
    }

    /// How many tasks a search for `text` finds, and how many of them have no card in the window's
    /// lanes, since the now view leaves them out or their lane is folded.
    fn found_text(&self, text: &str) -> String {
        let matches = self.board.matching(text);
        let plans = self.board.plans().iter();
        let open = plans.clone().filter(|plan| !self.view.folded.contains(&plan.name));
        let carded = open
            .flat_map(|plan| &plan.tasks)
            .filter(|task| self.shown.contains(&task.identifier))
            .filter(|task| matches.contains(task.identifier.as_str()));
        let every: usize = plans.map(|plan| plan.tasks.len()).sum();
        let hidden = matches.len() - carded.count();
        let rest = if hidden == 0 { String::new() } else { format!(", {hidden} not shown") };
        format!("search {text:?}: {} of {every} tasks{rest}", matches.len())
    }
}

/// The IDs of the tasks of `board` that have a card in `view`, as [`Scope`] says.
fn shown(board: &model::Board, view: &View) -> BTreeSet<String> {
    let names: BTreeSet<&str> = match view.scope {
        Scope::Everything => {
            let tasks = board.plans().iter().flat_map(|plan| &plan.tasks);
            tasks.map(|task| task.identifier.as_str()).collect()
        }
        Scope::Now => {
            let mut now = board.current();
            now.extend(view.changed.iter().chain(&view.selected).map(String::as_str));
            if view.critical {
                now.extend(board.critical_path());
            }
            now
        }
    };
    names.into_iter().map(str::to_owned).collect()
}

/// The task of the ID `name` on `board`, after its plan.
fn found<'board>(
    board: &'board model::Board,
    name: &str,
) -> Option<(&'board model::Plan, &'board model::PlanTask)> {
    let plans = board.plans().iter();
    let mut tasks = plans.flat_map(|plan| plan.tasks.iter().map(move |task| (plan, task)));
    tasks.find(|(_, task)| task.identifier == name)
}

/// The farthest that the details of the task `selected` of `board` scroll; zero without one.
fn scroll_max(board: &model::Board, selected: Option<&str>) -> u16 {
    let chosen = selected.and_then(|name| found(board, name));
    let lines = chosen.map_or_else(Vec::new, |(plan, task)| details::lines(plan, task));
    u16::try_from(lines.len().saturating_sub(1)).unwrap_or(u16::MAX)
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
        // #[gamma::skip(relational.lt_to_le, literal, reason = "only a whole far from 0 uses it")]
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
    use super::{Scope, State, View};
    use crate::model::{Board, Holding, Plan, PlanTask, TaskState};

    /// The first view, but of every task.
    pub(crate) fn whole() -> View {
        View { scope: Scope::Everything, ..View::initial() }
    }

    /// Two plans: `alpha` with a done, a claimed and a blocked task, and `beta` with a ready one,
    /// all of them shown.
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
        State::new(board.expect("a valid board"), whole()).expect("a valid state")
    }
}

#[cfg(test)]
mod tests {
    use super::testing::state;
    use super::{
        Action, PAN_MAX, Pan, Point, QUERY_MAX, Scope, State, Theme, View, ZOOM_MAX, ZOOM_MIN,
    };
    use crate::board::CARDS_MAX;
    use crate::model::{Board, PlanTask, TaskState};
    use crate::snapshot;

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

    /// The board of `shown` with the state of its task `name` set to `state`.
    fn with_state(shown: &State, name: &str, state: &TaskState) -> Board {
        let mut plans = shown.board().plans().to_vec();
        let mut tasks = plans.iter_mut().flat_map(|plan| &mut plan.tasks);
        let task = tasks.find(|task| task.identifier == name).expect("a task of the board");
        task.state = state.clone();
        Board::new(plans).expect("a valid board")
    }

    // Goal: a task that a refresh changed shows as changed until it is selected, a second refresh
    // without news does not end that, and a task that is done by then keeps its card in the now
    // view until it was looked at. A task that changes while it is selected does not show so.
    #[test]
    fn a_changed_task_shows_so_until_it_is_selected() {
        let start = after(&[Action::Show(Scope::Now)]);
        let line = |shown: &State, name: &str| {
            let text = snapshot::text(&shown.scene(super::WINDOW));
            text.lines().find(|line| line.starts_with(&format!("card {name} "))).map(str::to_owned)
        };
        let done = with_state(&start, "b-ready", &TaskState::Done);
        let first = start.refreshed(done.clone()).expect("a small board");
        let second = first.refreshed(done.clone()).expect("a small board");
        assert_eq!(second, first, "nothing new");
        let card = line(&second, "b-ready").expect("it keeps its card");
        assert!(card.starts_with("card b-ready \"done\" at "), "{card}");
        assert!(card.ends_with(" changed"), "{card}");
        let held = line(&second, "a-held").expect("a claimed task");
        assert!(!held.contains("changed"), "the others did not change: {held}");
        let select = Action::Select("b-ready".to_owned());
        let seen = second.after(&select).expect("a task");
        let selected = line(&seen, "b-ready").expect("its card");
        assert!(selected.ends_with(" selected"), "no longer changed: {selected}");
        let left = seen.after(&Action::Deselect).expect("valid");
        assert_eq!(line(&left, "b-ready"), None, "a done task has no card now");
        let watched = start.after(&select).expect("a task").refreshed(done).expect("a board");
        assert!(watched.view().changed.is_empty(), "its details show the change");
    }

    // Goal: a refresh keeps the view, and drops what it says of tasks and plans that are gone.
    // Method: fold one plan and select the other's task, scrolled down, then read the same
    // board, one on which that task's details are shorter, and one without the task and the plan.
    #[test]
    fn a_refresh_keeps_what_is_still_there() {
        let select = Action::Select("a-held".to_owned());
        let fold = Action::ToggleLane("beta".to_owned());
        let start = after(&[Action::Zoom(50), fold, select, Action::ScrollDetails(9)]);
        assert_eq!(start.refreshed(start.board().clone()).expect("valid"), start, "the same");
        let bare = with_state(&start, "a-held", &TaskState::Ready);
        let shorter = start.refreshed(bare).expect("a small board");
        assert_eq!(shorter.view().scroll, 5, "the last line of fewer");
        let mut plans = start.board().plans().to_vec();
        plans[0].tasks.truncate(1);
        let _: Option<_> = plans.pop();
        let less = start.refreshed(Board::new(plans).expect("valid")).expect("a small board");
        let expected = View { zoom: 50, ..super::testing::whole() };
        assert_eq!(less.view(), &expected, "no selection, no scroll, no folded plan");
    }

    // Goal: a failed refresh keeps the board and says why, on one line, until one succeeds.
    #[test]
    fn a_failed_refresh_keeps_the_board_and_says_why() {
        let start = state();
        let failed = start.not_refreshed("no\nremote".to_owned());
        assert_eq!(failed.board(), start.board(), "the board as it was");
        let text = snapshot::text(&failed.scene(super::WINDOW));
        let expected = "status status \"not refreshed: no remote\" at 0,772 1280x28\n";
        assert!(text.ends_with(expected), "{text}");
        let again = failed.refreshed(start.board().clone()).expect("valid");
        assert_eq!(again, start, "the reason is gone");
        let error = start.after(&Action::Refresh).expect_err("a state reads nothing");
        assert!(error.to_string().starts_with("a refresh reads the plans"), "{error}");
    }

    // Goal: the critical path keeps its tasks bright, dims the rest, and in the now view brings
    // the cards of its later tasks; toggled again, the view is as before. Of the edges, only the
    // path's steps stay bright. Method: a chain of three unfinished tasks, whose last one the now
    // view leaves out and also depends on the first, and a ready task beside it.
    #[test]
    fn the_critical_path_is_highlighted_on_demand() {
        let mut plans = state().board().plans().to_vec();
        let mut last = plans[0].tasks[2].clone();
        "a-last".clone_into(&mut last.identifier);
        last.depends_on = vec!["a-held".to_owned(), "a-wait".to_owned()];
        let waiting = last.depends_on.clone();
        last.state = TaskState::Blocked { waiting, can_stack_on: Vec::new() };
        plans[0].tasks.push(last);
        let start = State::new(Board::new(plans).expect("valid"), View::initial()).expect("valid");
        let cards = |shown: &State| {
            let text = snapshot::text(&shown.scene(super::WINDOW));
            let cards = text.lines().filter_map(|line| line.strip_prefix("card "));
            let marked = cards.map(|line| {
                let name = line.split(' ').next().expect("a name").to_owned();
                (name, line.ends_with(" dimmed"))
            });
            marked.collect::<Vec<(String, bool)>>()
        };
        let bright = |name: &str| (name.to_owned(), false);
        assert_eq!(cards(&start), ["a-held", "a-wait", "b-ready"].map(bright), "the now view");
        let path = start.after(&Action::ToggleCriticalPath).expect("valid");
        let [first, second, third] = ["a-held", "a-wait", "a-last"].map(bright);
        let expected = [first, second, third, ("b-ready".to_owned(), true)];
        assert_eq!(cards(&path), expected, "the path, and the rest dimmed");
        let text = snapshot::text(&path.scene(super::WINDOW));
        assert!(text.contains("status status \"critical path: 3 unfinished\" at "), "{text}");
        let edges = text.lines().filter(|line| line.starts_with("edge "));
        let steps = edges.filter(|line| !line.ends_with(" dimmed"));
        let names: Vec<_> = steps.filter_map(|line| line.split(' ').nth(1)).collect();
        assert_eq!(names, ["a-held->a-wait", "a-wait->a-last"], "no shortcut: {text}");
        assert!(text.contains("edge a-held->a-last "), "it is there, dimmed: {text}");
        assert_eq!(path.after(&Action::ToggleCriticalPath).expect("valid"), start, "as before");
    }

    // Goal: a search is as long as allowed and no longer.
    #[test]
    fn a_long_search_is_refused() {
        let search = |letters: u32| {
            let length = usize::try_from(letters).expect("a length fits");
            state().after(&Action::Search(Some("é".repeat(length))))
        };
        assert!(search(QUERY_MAX).is_ok(), "as long as allowed");
        let error = search(QUERY_MAX + 1).expect_err("too long");
        assert_eq!(error.to_string(), "a search has at most 100 characters, not 101");
    }

    // Goal: a board too large to draw is an error and not a panic, in a new state and once an
    // action shows all of it. Method: one done task more than a lane has cards, none of which the
    // now view shows.
    #[test]
    fn a_board_too_large_to_draw_is_refused() {
        let mut plans = state().board().plans().to_vec();
        let done = plans[0].tasks[0].clone();
        let named = |row: u16| PlanTask { identifier: format!("d-{row}"), ..done.clone() };
        plans[0].tasks = (0..=CARDS_MAX).map(named).collect();
        let board = Board::new(plans).expect("a valid board");
        let expected = "the 257 tasks of `alpha` are more than 256";
        let error = State::new(board.clone(), super::testing::whole()).expect_err("too large");
        assert_eq!(error.to_string(), expected, "a new state");
        let start = State::new(board, View::initial()).expect("one card");
        let shown = start.after(&Action::Show(Scope::Everything)).expect_err("too large");
        assert_eq!(shown.to_string(), expected, "the whole board");
    }

    // Goal: the farthest pan has the same length to each side, and of a pan that is too far both
    // ways, the error names the distance to the right.
    #[test]
    fn a_pan_ends_as_far_on_each_side() {
        for (left, top, named) in [
            (-PAN_MAX - 1, 0, "-300001"),
            (0, -PAN_MAX - 1, "-300001"),
            (PAN_MAX + 1, PAN_MAX + 2, "300001"),
        ] {
            let error = state().after(&Action::Pan(Pan { left, top })).expect_err("too far");
            let expected = format!("a pan ends at most 300000 pixels away, not {named}");
            assert_eq!(error.to_string(), expected, "{left}, {top}");
        }
    }

    // Goal: a zoom that would move the board by more than an i32 holds is refused with the end of
    // the i32's range on that side. Method: four times as large, what lies at a far point moves
    // away by three times its distance, so the board moves as far the other way.
    #[test]
    fn a_zoom_that_moves_the_board_too_far_says_which_way() {
        for (left, end) in [(i32::MAX, i32::MIN), (i32::MIN, i32::MAX)] {
            let far = Action::ZoomAt { percent: 400, place: Point { left, top: 0 } };
            let error = state().after(&far).expect_err("too far");
            let expected = format!("a pan ends at most 300000 pixels away, not {end}");
            assert_eq!(error.to_string(), expected, "around {left}");
        }
    }

    // Goal: details of more lines than a scroll can count scroll to the last line that it can.
    #[test]
    fn very_long_details_scroll_as_far_as_a_scroll_counts() {
        let mut plans = state().board().plans().to_vec();
        plans[1].tasks[0].section = "- a line\n".repeat(70_000);
        let board = Board::new(plans).expect("a valid board");
        let start = State::new(board, View::initial()).expect("a valid state");
        let selected = start.after(&Action::Select("b-ready".to_owned())).expect("a task");
        let end = selected.after(&Action::ScrollDetails(i32::MAX)).expect("a scroll");
        assert_eq!(end.view().scroll, u16::MAX, "the farthest");
    }

    // Goal: a task that a refresh changed and the next one no longer has is not changed any more.
    #[test]
    fn a_changed_task_that_is_gone_is_dropped() {
        let start = state();
        let changed = start.refreshed(with_state(&start, "b-ready", &TaskState::Done));
        let first = changed.expect("a small board");
        assert!(first.view().changed.contains("b-ready"), "it changed");
        let mut plans = start.board().plans().to_vec();
        let _: Option<_> = plans.pop();
        let second = first.refreshed(Board::new(plans).expect("valid")).expect("a small board");
        assert!(second.view().changed.is_empty(), "it is gone");
    }

    // Goal: during a search for a text, the edges between the tasks that it finds stay bright, also
    // those that are no step of the critical path, which is highlighted too. Method: the three
    // tasks of alpha are found, and the path is the last two of them.
    #[test]
    fn a_search_goes_before_the_critical_path() {
        let search = Action::Search(Some("a-".to_owned()));
        let shown = after(&[Action::ToggleCriticalPath, search]);
        let text = snapshot::text(&shown.scene(super::WINDOW));
        let edges: Vec<&str> = text.lines().filter(|line| line.starts_with("edge ")).collect();
        assert_eq!(edges.len(), 2, "both edges: {text}");
        assert!(edges.iter().all(|line| !line.ends_with(" dimmed")), "both bright: {text}");
    }

    // Goal: the status line asks for a text when a search begins, keeps its parts apart, and
    // counts a task that is found in a folded lane as not shown.
    #[test]
    fn the_status_line_says_each_thing_apart() {
        let begun = after(&[Action::Search(Some(String::new())), Action::ToggleCriticalPath]);
        let expected = "search: type an ID or a title | critical path: 2 unfinished";
        assert_eq!(begun.status().as_deref(), Some(expected), "a search has just begun");
        let fold = Action::ToggleLane("beta".to_owned());
        let found = after(&[fold, Action::Search(Some("b-".to_owned()))]);
        let counted = "search \"b-\": 1 of 4 tasks, 1 not shown";
        assert_eq!(found.status().as_deref(), Some(counted), "its lane is folded");
    }
}
