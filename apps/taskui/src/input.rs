//! What the mouse and the keys mean: they turn presses, moves, wheel turns, pinches and keystrokes
//! into [`Action`]s.
//!
//! Plain Rust, so that tests check it without a window. A press that moves drags the board; one
//! that does not is a click, on a card, a heading or the background. The wheel zooms around the
//! cursor, or scrolls the details when it is above them. [`key`] lists the keys.

use crate::app::{Action, Point, Scope, State, View, ZOOM_MAX, ZOOM_MIN};
use crate::scene::{Kind, Scene};

/// How far the mouse moves from where it was pressed before the press is a drag, in logical
/// pixels, so that a click with an unsteady hand still selects.
const DRAG_MIN: u32 = 4;

/// The units of a wheel's turn in one logical pixel: a trackpad turns by less than a pixel at a
/// time.
pub const TURNS_PER_PIXEL: u16 = 16;

/// The wheel's turn that zooms by one step: 8 logical pixels.
const TURN_ZOOM: i32 = 8 * 16;

/// The wheel's turn that scrolls the details by one line: 24 logical pixels.
const TURN_LINE: i32 = 24 * 16;

/// The turn of a pinch that doubles the distance between the fingers: 18 steps, which about double
/// the zoom, as each adds a twenty-fifth to it.
///
/// A pinch that closes them to half the distance makes 9 steps, so it zooms out by less
/// than the fingers move.
pub const TURNS_PER_PINCH: u16 = 18 * 8 * 16;

/// The most zoom steps in one turn of the wheel: more than lead from one end of the zoom to the
/// other.
const STEPS_MAX: i32 = 128;

/// The mouse's button and wheel, as far as they matter for what comes next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pointer {
    /// The press on the board that has not ended, if any.
    press: Option<Press>,
    /// The wheel's turn above the board that did not make a whole zoom step yet.
    zoom_rest: i32,
    /// The wheel's turn above the details that did not make a whole line yet.
    line_rest: i32,
}

/// A press of the button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Press {
    /// Where it began.
    start: Point,
    /// Where the mouse was when it last asked for a pan. At the end of the pan's range the state
    /// refuses, and the board falls behind the mouse.
    last: Point,
    /// True once it moved far enough to be a drag.
    dragging: bool,
}

impl Pointer {
    /// A mouse whose button is up.
    #[must_use]
    pub fn idle() -> Self {
        Self { press: None, zoom_rest: 0, line_rest: 0 }
    }

    /// The button goes down at `place` in a window that shows `scene`. A press on the details or
    /// the status line is none on the board below them.
    pub fn press(&mut self, place: Point, scene: &Scene) {
        let covered = scene.is_covered(place);
        self.press = (!covered).then_some(Press { start: place, last: place, dragging: false });
    }

    /// The mouse moves to `place` with the button down: the board follows it once it is a drag.
    pub fn drag(&mut self, place: Point) -> Option<Action> {
        let press = self.press.as_mut()?;
        let far = |from: i32, into: i32| from.abs_diff(into) >= DRAG_MIN;
        press.dragging |= far(press.start.left, place.left) || far(press.start.top, place.top);
        if !press.dragging || press.last == place {
            return None;
        }
        let distance = Point {
            left: place.left.saturating_sub(press.last.left),
            top: place.top.saturating_sub(press.last.top),
        };
        press.last = place;
        Some(Action::Pan(distance.into()))
    }

    /// The button is up, as a move after a release outside the window tells: a drag ends.
    pub fn lift(&mut self) {
        self.press = None;
    }

    /// The button goes up at `place` in a window that shows `scene`: without a drag, it was a
    /// click on what lies there.
    pub fn release(&mut self, place: Point, scene: &Scene) -> Option<Action> {
        let press = self.press.take()?;
        if press.dragging || scene.is_covered(place) {
            return None;
        }
        let clicked = scene.elements.iter().rev().find(|element| {
            matches!(element.kind, Kind::Card { .. } | Kind::Lane) && element.area.contains(place)
        });
        Some(match clicked {
            Some(element) if matches!(element.kind, Kind::Lane) => {
                Action::ToggleLane(element.identifier.clone())
            }
            Some(element) => Action::Select(element.identifier.clone()),
            None => Action::Deselect,
        })
    }

    /// The wheel turns by `turn`, up being positive, with the cursor at `place` in a window that
    /// shows `scene` of `state`.
    pub fn turn(&mut self, turn: i32, place: Point, shown: Shown<'_>) -> Option<Action> {
        if shown.scene.on_details(place) {
            let lines = whole_steps(&mut self.line_rest, Turned { turn, size: TURN_LINE });
            return (lines != 0).then(|| Action::ScrollDetails(lines.saturating_neg()));
        }
        let steps = whole_steps(&mut self.zoom_rest, Turned { turn, size: TURN_ZOOM });
        let zoom = shown.state.view().zoom;
        let percent = zoomed(zoom, steps);
        (percent != zoom).then_some(Action::ZoomAt { percent, place })
    }
}

/// A state and the scene of it that the window shows.
#[derive(Debug, Clone, Copy)]
pub struct Shown<'window> {
    /// The state.
    pub state: &'window State,
    /// Its scene.
    pub scene: &'window Scene,
}

/// What the key `name` does in the view `view`, where `typed` is the text that it types, if any.
///
/// `/` begins a search. During one, a key that types adds to its text, backspace takes the last
/// character away, and escape ends it. Otherwise `r` refreshes, `a` shows every task or the now
/// view again, `c` highlights the critical path or no longer, and escape deselects.
#[must_use]
pub fn key(name: &str, typed: Option<&str>, view: &View) -> Option<Action> {
    let text = typed.unwrap_or(name);
    if let Some(query) = &view.query {
        let mut next = query.clone();
        match name {
            "escape" => return Some(Action::Search(None)),
            "backspace" => {
                let _: Option<char> = next.pop();
            }
            // A key that types nothing, such as an arrow, has a name of several letters.
            _ if typed.is_none() && name.chars().count() > 1 => return None,
            _ if text.chars().any(char::is_control) => return None,
            _ => next.push_str(text),
        }
        return (next != *query).then_some(Action::Search(Some(next)));
    }
    match (name, text) {
        ("escape", _) => Some(Action::Deselect),
        (_, "/") => Some(Action::Search(Some(String::new()))),
        (_, "r") => Some(Action::Refresh),
        (_, "a") => Some(Action::Show(match view.scope {
            Scope::Now => Scope::Everything,
            Scope::Everything => Scope::Now,
        })),
        (_, "c") => Some(Action::ToggleCriticalPath),
        _ => None,
    }
}

/// A turn of the wheel, to be counted in steps.
#[derive(Debug, Clone, Copy)]
struct Turned {
    /// How far it turned, up being positive.
    turn: i32,
    /// The turn that makes one step.
    size: i32,
}

/// How many whole steps `turned` makes together with the turn `rest`. What is left over stays in
/// `rest`.
fn whole_steps(rest: &mut i32, turned: Turned) -> i32 {
    let Turned { turn, size } = turned;
    assert!(size > 0, "a step has a size, not {size}");
    let whole = rest.saturating_add(turn);
    // A turn back starts at the last step, not past it, so both directions take as long.
    let steps = whole.checked_div(size).expect("a step is not zero");
    *rest = whole - steps * size;
    assert!(rest.abs() < size, "less than a step is left");
    steps
}

/// The zoom `steps` steps after `zoom`, in for positive steps, within the zoom's range. A step is
/// a twenty-fifth of the zoom, so that it looks the same at each.
fn zoomed(zoom: u16, steps: i32) -> u16 {
    let mut percent = zoom;
    let count = steps
        .saturating_abs()
        // #[gamma::skip(expr.increment, expr.decrement, reason = "fewer lead from end to end")]
        .min(STEPS_MAX);
    for _ in 0..count {
        // At least 1, as the smallest zoom is 25 percent.
        let step = percent.div_euclid(25);
        // #[gamma::skip(relational.gt_to_ge, literal.int_decrement, reason = "steps is not 0")]
        let next = if steps > 0 { percent + step } else { percent - step };
        percent = next.clamp(ZOOM_MIN, ZOOM_MAX);
    }
    assert!((ZOOM_MIN..=ZOOM_MAX).contains(&percent), "{percent} percent is in the range");
    percent
}

#[cfg(test)]
mod tests {
    use std::iter::successors;

    use super::{Pointer, STEPS_MAX, Shown, TURN_LINE, TURN_ZOOM, key, zoomed};
    use crate::app::testing::state;
    use crate::app::{Action, Pan, Point, Scope, State, View, WINDOW, ZOOM_MAX, ZOOM_MIN};

    /// What a press and a release at `place` do to `shown`.
    fn click(shown: &State, place: Point) -> Option<Action> {
        let scene = shown.scene(WINDOW);
        let mut pointer = Pointer::idle();
        pointer.press(place, &scene);
        pointer.release(place, &scene)
    }

    // Goal: a click means what lies under it: a card selects, a heading folds its lane, the
    // background deselects, and the details, which lie over the board, do nothing. Method: the
    // test board, whose first lane is at 16,16, and its details, 380 wide at the right.
    #[test]
    fn a_click_acts_on_what_lies_under_it() {
        let start = state();
        let held = Action::Select("a-held".to_owned());
        assert_eq!(click(&start, Point { left: 100, top: 120 }), Some(held.clone()), "a card");
        let toggle = Action::ToggleLane("alpha".to_owned());
        assert_eq!(
            click(&start, Point { left: 16, top: 16 }),
            Some(toggle),
            "a heading's first pixel"
        );
        assert_eq!(click(&start, Point { left: 15, top: 16 }), Some(Action::Deselect), "beside it");
        assert_eq!(
            click(&start, Point { left: 1000, top: 400 }),
            Some(Action::Deselect),
            "the background"
        );
        let selected = start.after(&held).expect("a task");
        assert_eq!(click(&selected, Point { left: 1000, top: 400 }), None, "the details");
        assert_eq!(
            click(&selected, Point { left: 899, top: 400 }),
            Some(Action::Deselect),
            "beside them"
        );
    }

    // Goal: the board follows a drag pixel for pixel, a press that shakes is still a click, and a
    // drag's end is none. A press on the details drags nothing.
    #[test]
    fn a_drag_pans_and_does_not_click() {
        let shown = state();
        let scene = shown.scene(WINDOW);
        let mut pointer = Pointer::idle();
        assert_eq!(pointer.drag(Point { left: 5, top: 5 }), None, "no press, no drag");
        pointer.press(Point { left: 100, top: 120 }, &scene);
        assert_eq!(pointer.drag(Point { left: 103, top: 117 }), None, "a shake");
        assert!(pointer.release(Point { left: 103, top: 117 }, &scene).is_some(), "still a click");
        pointer.press(Point { left: 100, top: 120 }, &scene);
        let pan = |left: i32, top: i32| Some(Action::Pan(Pan { left, top }));
        assert_eq!(
            pointer.drag(Point { left: 104, top: 120 }),
            pan(4, 0),
            "from where it was pressed"
        );
        assert_eq!(pointer.drag(Point { left: 104, top: 120 }), None, "the mouse rests");
        assert_eq!(
            pointer.drag(Point { left: 90, top: 125 }),
            pan(-14, 5),
            "from where it was last"
        );
        assert_eq!(
            pointer.release(Point { left: 100, top: 120 }, &scene),
            None,
            "a drag is no click"
        );
        assert_eq!(pointer.drag(Point { left: 0, top: 0 }), None, "the drag is over");
        pointer.press(Point { left: 100, top: 120 }, &scene);
        pointer.lift();
        assert_eq!(
            pointer.drag(Point { left: 0, top: 0 }),
            None,
            "the button went up outside the window"
        );
        let selected = shown.after(&Action::Select("a-held".to_owned())).expect("a task");
        pointer.press(Point { left: 1000, top: 400 }, &selected.scene(WINDOW));
        assert_eq!(pointer.drag(Point { left: 500, top: 400 }), None, "a press on the details");
    }

    // Goal: the wheel keeps what is under the cursor there over a whole gesture, to the half pixel
    // that rounding costs once, and not once a step. Method: turn it by single steps from the
    // smallest zoom to the largest and back, with the board's corner close to the cursor, where one
    // step moves it by less than half a pixel, and farther away. After each step, the distance
    // between them is the first one, grown with the zoom.
    #[test]
    fn many_small_steps_keep_the_cursors_place() {
        let place = Point { left: 300, top: 200 };
        let turned = |shown: &State, turn: i32| {
            let scene = shown.scene(WINDOW);
            let action =
                Pointer::idle().turn(turn, place, Shown { state: shown, scene: &scene })?;
            Some(shown.after(&action).expect("a zoom"))
        };
        let gesture = |start: State, turn: i32| {
            let steps = successors(Some(start), |last| turned(last, turn));
            let (views, _): (Vec<State>, Vec<i32>) = steps.zip(0..STEPS_MAX).unzip();
            views
        };
        for (left, top) in [(12, 13), (-12, -13), (1, 300)] {
            let corner = Pan { left: place.left - left, top: place.top - top };
            let small = state().after(&Action::Zoom(ZOOM_MIN)).expect("a zoom");
            let larger = gesture(small.after(&Action::Pan(corner)).expect("a pan"), TURN_ZOOM);
            let smaller = gesture(larger.last().expect("the first view").clone(), -TURN_ZOOM);
            let ends = [&larger, &smaller].map(|views| views.last().map(|last| last.view().zoom));
            assert_eq!(ends, [Some(ZOOM_MAX), Some(ZOOM_MIN)], "to both ends of the zoom");
            assert!(larger.len().min(smaller.len()) > 50, "the steps are small");
            for view in larger.iter().chain(&smaller).map(State::view) {
                let zoom = i32::from(view.zoom);
                // In 25ths of a pixel, as the smallest zoom is 25 percent.
                let across = (place.left - view.pan.left) * 25 - left * zoom;
                let down = (place.top - view.pan.top) * 25 - top * zoom;
                assert!(across.abs().max(down.abs()) <= 13, "{left}, {top}: {view:?}");
            }
        }
    }

    // Goal: small turns of the wheel add up to a step, the zoom keeps the cursor's place, stops at
    // its ends, and above the details the wheel scrolls them, down for a turn down.
    #[test]
    fn the_wheel_zooms_or_scrolls() {
        let shown = state().after(&Action::Select("a-held".to_owned())).expect("a task");
        let scene = shown.scene(WINDOW);
        let view = Shown { state: &shown, scene: &scene };
        let mut pointer = Pointer::idle();
        let place = Point { left: 300, top: 200 };
        assert_eq!(pointer.turn(TURN_ZOOM - 1, place, view), None, "less than a step");
        let zoom_in = Some(Action::ZoomAt { percent: 104, place });
        assert_eq!(pointer.turn(1, place, view), zoom_in, "the rest of it");
        let out = Some(Action::ZoomAt { percent: 93, place });
        assert_eq!(pointer.turn(-2 * TURN_ZOOM, place, view), out, "two steps out");
        let details = Point { left: 1000, top: 200 };
        let down = Some(Action::ScrollDetails(2));
        assert_eq!(pointer.turn(-2 * TURN_LINE, details, view), down, "two lines down");
        assert_eq!(pointer.turn(TURN_LINE, details, view), Some(Action::ScrollDetails(-1)), "up");
        assert_eq!(zoomed(ZOOM_MIN, i32::MAX), ZOOM_MAX, "in to the end");
        assert_eq!(zoomed(ZOOM_MAX, i32::MIN), ZOOM_MIN, "out to the end");
        let far = shown.after(&Action::Zoom(ZOOM_MAX)).expect("a zoom");
        let end = Shown { state: &far, scene: &scene };
        assert_eq!(pointer.turn(TURN_ZOOM, place, end), None, "no farther");
    }

    // Goal: a click on the status line does nothing to the board behind it.
    #[test]
    fn a_click_on_the_status_line_is_none() {
        let shown = state().after(&Action::ToggleCriticalPath).expect("valid");
        assert_eq!(click(&shown, Point { left: 700, top: 780 }), None, "on the line");
        assert_eq!(
            click(&shown, Point { left: 700, top: 771 }),
            Some(Action::Deselect),
            "above it"
        );
    }

    // Goal: each key does what it is for: the commands outside a search, and during one the text,
    // whose keys are then no commands. Method: each command's key outside a
    // search, and during one letters and the keys that change or end it.
    #[test]
    fn keys_command_or_type() {
        let now = View::initial();
        let whole = View { scope: Scope::Everything, ..View::initial() };
        let search = |text: &str| Some(Action::Search(Some(text.to_owned())));
        for (name, typed, expected) in [
            ("r", Some("r"), Some(Action::Refresh)),
            ("r", None, Some(Action::Refresh)),
            ("a", Some("a"), Some(Action::Show(Scope::Everything))),
            ("c", Some("c"), Some(Action::ToggleCriticalPath)),
            ("7", Some("/"), search("")),
            ("escape", None, Some(Action::Deselect)),
            ("backspace", None, None),
            ("x", Some("x"), None),
        ] {
            assert_eq!(key(name, typed, &now), expected, "{name} outside a search");
        }
        assert_eq!(key("a", None, &whole), Some(Action::Show(Scope::Now)), "the now view again");
        let searching = View { query: Some("ab".to_owned()), ..View::initial() };
        for (name, typed, expected) in [
            ("r", Some("r"), search("abr")),
            ("space", Some(" "), search("ab ")),
            ("/", None, search("ab/")),
            ("backspace", None, search("a")),
            ("escape", None, Some(Action::Search(None))),
            ("left", None, None),
            ("enter", Some("\n"), None),
        ] {
            assert_eq!(key(name, typed, &searching), expected, "{name} during a search");
        }
        let begun = View { query: Some(String::new()), ..View::initial() };
        assert_eq!(key("backspace", None, &begun), None, "nothing to take away");
    }

    // Goal: a press that moves straight up or down is a drag from the fourth pixel on, as one to
    // the side is.
    #[test]
    fn a_drag_may_go_straight_up_or_down() {
        let scene = state().scene(WINDOW);
        let start = Point { left: 100, top: 120 };
        for far in [-4, 4] {
            let mut pointer = Pointer::idle();
            pointer.press(start, &scene);
            let shake = Point { top: start.top + far - far.signum(), ..start };
            assert_eq!(pointer.drag(shake), None, "three pixels of {far}");
            let moved = Point { top: start.top + far, ..start };
            let pan = Some(Action::Pan(Pan { left: 0, top: far }));
            assert_eq!(pointer.drag(moved), pan, "all of {far}");
        }
    }

    // Goal: a click is on what is drawn last at its place, an edge is none to click on, and a
    // press that slips onto the details is no click. Method: the test board, where the edge between
    // the first two cards is at 44,100 and 9 high, and the second card begins at 108; a copy of
    // that card drawn over it; and the details, which begin at 900.
    #[test]
    fn a_click_is_on_the_topmost_card_or_heading() {
        let shown = state();
        assert_eq!(click(&shown, Point { left: 44, top: 103 }), Some(Action::Deselect), "an edge");
        let mut scene = shown.scene(WINDOW);
        let held = scene.elements.iter().find(|element| element.identifier == "a-held");
        let mut over = held.expect("the card").clone();
        over.identifier = "over".to_owned();
        scene.elements.push(over);
        let place = Point { left: 100, top: 120 };
        let mut pointer = Pointer::idle();
        pointer.press(place, &scene);
        let topmost = Some(Action::Select("over".to_owned()));
        assert_eq!(pointer.release(place, &scene), topmost, "the card drawn last");
        let selected = shown.after(&Action::Select("a-held".to_owned())).expect("a task");
        let beside = selected.scene(WINDOW);
        pointer.press(Point { left: 899, top: 400 }, &beside);
        assert_eq!(pointer.release(Point { left: 900, top: 400 }, &beside), None, "the details");
    }

    // Goal: the wheel scrolls the details by a single line down, and not before it is whole.
    #[test]
    fn the_wheel_scrolls_by_one_line() {
        let shown = state().after(&Action::Select("a-held".to_owned())).expect("a task");
        let scene = shown.scene(WINDOW);
        let view = Shown { state: &shown, scene: &scene };
        let details = Point { left: 1000, top: 200 };
        let mut pointer = Pointer::idle();
        assert_eq!(pointer.turn(1 - TURN_LINE, details, view), None, "less than a line");
        let down = Some(Action::ScrollDetails(1));
        assert_eq!(pointer.turn(-1, details, view), down, "the rest of it");
    }

    // Goal: during a search, a key whose name has two letters types nothing either, and neither
    // does a text with a control character among others.
    #[test]
    fn a_search_takes_only_text() {
        let searching = View { query: Some("ab".to_owned()), ..View::initial() };
        assert_eq!(key("up", None, &searching), None, "an arrow");
        assert_eq!(key("v", Some("c\n"), &searching), None, "a line's end after a letter");
    }

    // Goal: a zoom step is a twenty-fifth of the zoom, which is one percent at the smallest.
    #[test]
    fn a_zoom_step_is_a_twenty_fifth() {
        for (zoom, steps, expected) in [(25, 1, 26), (26, -1, 25), (100, 1, 104), (100, -1, 96)] {
            assert_eq!(zoomed(zoom, steps), expected, "{steps} from {zoom}");
        }
    }
}
