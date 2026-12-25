//! The gpui view of the app: the view switcher's bar, below it the time slider of the profile view,
//! and then the scene of the state; and the window on the desktop that shows it.

use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use anyhow::{Context as _, Result};
use gpui::{
    AnyElement, App, AppContext as _, Application, Bounds, Context, DispatchPhase,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement as _, Pixels, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, TextSystem, TitlebarOptions, Window,
    WindowBounds, WindowHandle, WindowOptions, WindowTextSystem, canvas, div, px, rgb, size,
};

use crate::app::{Action, BAR_HEIGHT, FONT_FAMILY, State, ViewKind};
use crate::headless::WindowSize;
use crate::paint::{self, Measurer};
use crate::views::profile::{BUTTON_WIDTH, KNOB_WIDTH, Profiles, SLIDER_HEIGHT, Track};
use crate::{frame, script};

/// The window's title.
const TITLE: &str = "nami viewer";

/// The background of the scene, on which its ink is black.
const PAPER: u32 = 0x00FF_FFFF;

/// The background of the switcher's bar.
const BAR: u32 = 0x00E2_E8F0;

/// The colour of the text of the bar and of messages.
const INK: u32 = 0x001A_202C;

/// The colour of the slider's rail.
const RAIL: u32 = 0x00A0_AEC0;

/// The space between the slider's row and its knob, above and below, in logical pixels.
const KNOB_MARGIN: u16 = 6;

/// The thickness of the slider's rail, in logical pixels.
const RAIL_HEIGHT: u16 = 2;

/// The gpui view of one state of the app.
#[derive(Debug)]
pub struct AppView {
    /// The state it shows.
    state: State,
    /// Whether the left button went down on the slider's track and has not gone up since.
    sliding: bool,
}

/// One of the two buttons at the slider's ends.
#[derive(Debug, Clone, Copy)]
struct StepButton {
    /// Its element's name.
    name: &'static str,
    /// The sign it shows.
    sign: &'static str,
    /// The position it moves the slider to, if there is one.
    target: Option<u32>,
}

impl AppView {
    /// A view that shows `state`.
    #[must_use]
    pub const fn new(state: State) -> Self {
        Self { state, sliding: false }
    }

    /// The state it shows.
    #[must_use]
    pub fn state(&self) -> State {
        self.state.clone()
    }

    /// Resizes the state to the content of `window`, so that the scene is laid out for it.
    fn fit(&mut self, window: &Window, context: &mut Context<Self>) {
        self.act(&Action::Resize(content_size(window)), context);
    }

    /// Does `action`, one that the window offers, and draws the state after it.
    fn act(&mut self, action: &Action, context: &mut Context<Self>) {
        self.state = self.state.after(action).expect("the window offers what the state takes");
        context.notify();
    }

    /// Moves the slider to `target`, if there is such a position.
    fn step(&mut self, target: Option<u32>, context: &mut Context<Self>) {
        if let Some(position) = target {
            self.act(&Action::Time(position), context);
        }
    }

    /// Moves the slider to the position of `track` nearest to `left`, a place in the window. A
    /// place at the slider's own position draws nothing again.
    fn slide(&mut self, track: Track, left: Pixels, context: &mut Context<Self>) {
        let position = track.position_at(f64::from(f32::from(left)));
        if self.state.profile.as_ref().is_some_and(|open| open.position() != position) {
            self.act(&Action::Time(position), context);
        }
    }

    /// Follows the mouse to `event`'s place, if the drag began on `track`.
    fn drag(&mut self, track: Track, event: &MouseMoveEvent, context: &mut Context<Self>) {
        if self.sliding && event.dragging() {
            self.slide(track, event.position.x, context);
        }
    }

    /// An element that draws nothing and follows a drag that began on `track` wherever the mouse
    /// goes, also outside the track, where the track's own listeners are not called.
    fn drag_listener(track: Track, context: &Context<Self>) -> impl IntoElement + use<> {
        let slide = context.listener(move |shown, event: &MouseMoveEvent, _, listener_cx| {
            shown.drag(track, event, listener_cx);
        });
        let end = context.listener(|shown, _: &MouseUpEvent, _, _| shown.sliding = false);
        let moves = move |event: &MouseMoveEvent, phase, window: &mut Window, app: &mut App| {
            // #[gamma::skip(cond.always_true, reason = "a slide to the same place is nothing")]
            if phase == DispatchPhase::Capture {
                slide(event, window, app);
            }
        };
        let releases = move |event: &MouseUpEvent, phase, window: &mut Window, app: &mut App| {
            // #[gamma::skip(logical.and_remove_left, reason = "a drag that has ended ends again")]
            if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                end(event, window, app);
            }
        };
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                window.on_mouse_event(moves);
                window.on_mouse_event(releases);
            },
        )
        .absolute()
    }

    /// The row of the slider of `profiles`: a button to the time before, the track with its knob,
    /// which is clicked or dragged, and a button to the time after. The row is empty in a window
    /// with no room for the track.
    fn slider(&self, profiles: &Profiles, context: &Context<Self>) -> AnyElement {
        let row = div().flex().flex_none().h(px(f32::from(SLIDER_HEIGHT))).w_full();
        let Some(track) = profiles.track(self.state.window.width) else {
            return row.into_any_element();
        };
        let position = profiles.position();
        let button = |StepButton { name, sign, target }: StepButton| {
            let width = px(f32::from(BUTTON_WIDTH));
            let look = div().id(name).flex().flex_none().justify_center().w(width).child(sign);
            look.on_click(context.listener(move |shown, _, _, listener_cx| {
                shown.step(target, listener_cx);
            }))
        };
        // #[gamma::skip(literal, collection.reverse_array, reason = "ids only have to differ")]
        let [earlier_id, slider_id, later_id] = ["earlier", "slider", "later"];
        let before = position.checked_sub(1);
        let after = Some(position + 1).filter(|&next| next <= profiles.last());
        let earlier = button(StepButton { name: earlier_id, sign: "<", target: before });
        let later = button(StepButton { name: later_id, sign: ">", target: after });
        let middle = f32::from(SLIDER_HEIGHT - RAIL_HEIGHT) / 2.0;
        let rail = div().absolute().left_0().top(px(middle)).w_full();
        let knob = div().absolute().left(Pixels::from(track.knob(position)));
        let slot = div()
            .id(slider_id)
            .relative()
            .flex_1()
            .h_full()
            .child(rail.h(px(f32::from(RAIL_HEIGHT))).bg(rgb(RAIL)))
            .child(
                knob.top(px(f32::from(KNOB_MARGIN)))
                    .w(px(f32::from(KNOB_WIDTH)))
                    .h(px(f32::from(SLIDER_HEIGHT - 2 * KNOB_MARGIN)))
                    .bg(rgb(INK)),
            )
            .on_mouse_down(
                MouseButton::Left,
                context.listener(move |shown, event: &MouseDownEvent, _, listener_cx| {
                    shown.sliding = true;
                    shown.slide(track, event.position.x, listener_cx);
                }),
            )
            .child(Self::drag_listener(track, context));
        row.child(earlier).child(slot).child(later).into_any_element()
    }
}

/// The size of the content of `window`, in whole logical pixels, rounded down so that a scene of
/// that size fits.
fn content_size(window: &Window) -> WindowSize {
    let viewport = window.viewport_size();
    let whole = size(viewport.width.floor(), viewport.height.floor()).to_device_pixels(1.0);
    let side = |length: i32| u16::try_from(length).expect("a window's side is from 0 to 65535");
    WindowSize { width: side(whole.width.0), height: side(whole.height.0) }
}

/// The gpui application on this desktop, which has not started yet. Call
/// [`crate::display::check`] first: without a Wayland display that answers, gpui panics.
#[cfg(target_os = "linux")]
#[must_use]
pub fn application() -> Application {
    gpui_platform::linux(gpui::WindowingModes::WAYLAND)
}

/// The gpui application on this desktop, which has not started yet.
#[cfg(not(target_os = "linux"))]
#[must_use]
pub fn application() -> Application {
    gpui_platform::application()
}

/// The state that `actions` leave, run from the app's first state, with text measured by `system`.
///
/// The actions run as `viewer run` runs them, but no step files are written, and an export's
/// relative path is taken from the current directory.
///
/// # Errors
///
/// An action fails.
pub fn state_after(actions: &[Action], system: Arc<TextSystem>) -> Result<State> {
    let measure = Measurer::new(Rc::new(WindowTextSystem::new(system)));
    let last = script::run(State::initial(), actions, Path::new(""), &measure)?.pop();
    Ok(last.map_or_else(State::initial, |step| step.state))
}

/// Opens a window on `state`, at its size. From then on the state follows the window's size.
///
/// # Errors
///
/// A window that gpui cannot make.
pub fn open(state: State, app: &mut App) -> Result<WindowHandle<AppView>> {
    let WindowSize { width, height } = state.window;
    let bounds = Bounds::centered(None, size(px(f32::from(width)), px(f32::from(height))), app);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(SharedString::from(TITLE)),
            ..TitlebarOptions::default()
        }),
        ..WindowOptions::default()
    };
    let opened = app.open_window(options, |window, windows_app| {
        windows_app.new(|context| {
            context
                .observe_window_bounds(window, |view: &mut AppView, resized, view_context| {
                    view.fit(resized, view_context);
                })
                .detach();
            // This runs when the desktop starts or stops drawing the frame: gpui
            // does not redraw then.
            context.observe_window_appearance(window, |_, _, changed| changed.notify()).detach();
            // The desktop may give the window another size than it was asked for.
            let mut view = AppView::new(state);
            view.fit(window, context);
            view
        })
    });
    opened.context("open a window")
}

impl Render for AppView {
    /// Draws the bar, with a tab for each view that switches to it when clicked and the current
    /// one on the scene's background, and the slider's time at its right end; then the slider, if
    /// the view has one; then the scene, or why there is none, as in a window too small for it.
    /// Where the desktop draws no frame around the window, it adds one.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.state.view;
        let tabs = ViewKind::ALL.map(|view| {
            let background = if view == current { PAPER } else { BAR };
            div().id(view.name()).px_3().bg(rgb(background)).child(view.name()).on_click(
                cx.listener(move |shown, _, _, listener_cx| {
                    shown.act(&Action::View(view), listener_cx);
                }),
            )
        });
        let height = px(f32::from(BAR_HEIGHT));
        let profiles = self.state.profile.as_ref().filter(|_| current == ViewKind::Profile);
        let caption = profiles.map(|open| div().ml_auto().px_3().child(open.caption()));
        let bar = div().flex().flex_none().h(height).w_full().bg(rgb(BAR));
        let slider = profiles.map(|open| self.slider(open, cx));
        let framed = frame::is_needed(window);
        let measure = Measurer::new(window.text_system().clone());
        let content = match self.state.scene(&measure) {
            Ok(scene) => paint::element(scene).into_any_element(),
            Err(error) => div().child(format!("{error:#}")).into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(PAPER))
            .font_family(FONT_FAMILY)
            .text_sm()
            .text_color(rgb(INK))
            .child(
                bar.children(tabs)
                    .children(framed.then(frame::handle))
                    .children(caption)
                    .children(framed.then(frame::close_button)),
            )
            .children(slider)
            .child(content)
            .children(framed.then(frame::edges).into_iter().flatten())
    }
}

/// Tests of the view and its window. Some render, which macOS does only on the main thread, so the
/// module is not compiled there. The others need no renderer, but macOS does not run them either;
/// those in `platform_tests` it does.
#[cfg(all(test, not(target_os = "macos")))]
mod tests {
    use anyhow::Result;
    use gpui::{App, TestAppContext, WindowHandle, px, size};
    use image::Rgba;
    use viewer_core::scene::{Font, MeasureText as _};

    use super::{AppView, open, state_after};
    use crate::app::{Action, BAR_HEIGHT, FONT_FAMILY, State, ViewKind};
    use crate::headless::{WindowSize, measurer, render_clicked, render_dragged, render_state};
    use crate::script;
    use crate::views::profile::testing::Scratch;
    use crate::views::profile::{BUTTON_WIDTH, SLIDER_HEIGHT};

    /// The size of the content of `window`, as gpui's test platform gives it, and the state that
    /// its view shows.
    fn shown(window: WindowHandle<AppView>, context: &mut TestAppContext) -> ((f32, f32), State) {
        let read = window.update(context, |view, opened, _| {
            let content = opened.viewport_size();
            ((f32::from(content.width), f32::from(content.height)), view.state())
        });
        read.expect("the window is open")
    }

    // Goal: the command's window opens at the size of the state that it shows, the initial one
    // without a script, and leaves that state as it is. gpui's test platform holds the window,
    // so this shows nothing of a desktop.
    #[test]
    fn the_window_opens_at_the_size_of_its_state() {
        let mut context = TestAppContext::single();
        let window = context.update(|app| open(State::initial(), app)).expect("the window opens");
        assert_eq!(context.windows().len(), 1, "one window");
        assert_eq!(
            shown(window, &mut context),
            ((640.0, 480.0), State::initial()),
            "the first state"
        );
    }

    // Goal: the state follows the window's size, in whole logical pixels, so that the scene is
    // laid out for what the window shows. Method: resize the window on gpui's test platform to a
    // whole size, then to one with fractions, which round down so that the scene fits.
    #[test]
    fn a_resized_window_resizes_the_state() {
        let mut context = TestAppContext::single();
        let window = context.update(|app| open(State::initial(), app)).expect("the window opens");
        for (given, width, height) in [((800.0, 600.0), 800, 600), ((512.75, 300.5), 512, 300)] {
            context.simulate_window_resize(window.into(), size(px(given.0), px(given.1)));
            context.run_until_parked();
            let expected = State { window: WindowSize { width, height }, ..State::initial() };
            assert_eq!(shown(window, &mut context), (given, expected), "resized to {given:?}");
        }
    }

    /// A window on the state that `actions` leave, opened by the command's own two steps.
    fn start(actions: &[Action], app: &mut App) -> Result<WindowHandle<AppView>> {
        let state = state_after(actions, app.text_system().clone())?;
        open(state, app)
    }

    // Goal: the window opens on the state that a script leaves, and a script that fails opens
    // none, so that the command never shows a state the script did not reach. Method: a script
    // that resizes twice, then one whose size has no room for a scene, in an app of its own.
    #[test]
    fn a_script_sets_the_state_the_window_opens_with() {
        let mut context = TestAppContext::single();
        let actions = script::parse("resize 800 600\nresize 400 300\n").expect("two sizes");
        let window = context.update(|app| start(&actions, app)).expect("the window opens");
        let left = State { window: WindowSize { width: 400, height: 300 }, ..State::initial() };
        assert_eq!(
            shown(window, &mut context),
            ((400.0, 300.0), left),
            "the state the script leaves"
        );

        let refusing = TestAppContext::single();
        let small = script::parse("resize 20 20").expect("a size");
        let error = refusing.update(|app| start(&small, app)).expect_err("no room for a scene");
        assert!(error.to_string().starts_with("after Resize"), "the script's error: {error:#}");
        assert!(refusing.windows().is_empty(), "no window is open");
    }

    // Goal: clicking a tab shows its view, and clicking it again keeps it. Method: from the test
    // view click the profile tab, the first, and from there the test tab, which starts where the
    // first ends, its name's width and its padding of 12 on both sides; each render is that of
    // the state with the view, and the two differ.
    #[test]
    fn clicking_a_tab_shows_its_view() {
        let renders = "it renders (see headless.rs's tests)";
        let bar = f32::from(BAR_HEIGHT) / 2.0;
        let state = |view| State { view, ..State::initial() };
        let [profile, test] = [ViewKind::Profile, ViewKind::Test]
            .map(|view| render_state(state(view)).expect(renders).image);
        assert_ne!(profile, test, "the views differ");
        let first = (6.0, bar);
        let clicked = render_clicked(state(ViewKind::Test), &[first, first]).expect(renders);
        assert_eq!(clicked.image, profile, "the profile's tab");
        let font = Font { family: FONT_FAMILY.to_owned(), size: 14.0 };
        let end = measurer().width(ViewKind::Profile.name(), &font) + 24.0;
        let mut columns = (0_u16..640).map(f32::from);
        let second = columns.find(|&left| f64::from(left) > end + 6.0).expect("it lies inside");
        let back = render_clicked(state(ViewKind::Test), &[first, (second, bar)]).expect(renders);
        assert_eq!(back.image, test, "the test's tab");
    }

    // Goal: the slider's buttons step to the next time and the one before, and stop at the
    // ends; a click on the track goes to the time there, and a drag that starts on it follows the
    // mouse until the button goes up, also off the track and out of the window, while one that
    // starts elsewhere moves nothing. Method: click and drag in a window with a run of three
    // times, and compare with the render of the state at the expected position.
    #[test]
    fn clicking_or_dragging_the_slider_moves_it() {
        let renders = "it renders (see headless.rs's tests)";
        let scratch = Scratch::new("window");
        for (number, time) in [(0, 0.0), (1, 0.5), (2, 1.0)] {
            scratch.write("run", (number, time), &[time, 2.0]);
        }
        let open = Action::Profile(scratch.overlay(&["run"]));
        let first = State::initial().after(&open).expect("the run opens");
        let shots = [0, 1, 2].map(|position| {
            let state = first.after(&Action::Time(position)).expect("one of three");
            render_state(state).expect(renders).image
        });
        assert_ne!(shots[0], shots[1], "the times differ");
        assert_ne!(shots[1], shots[2], "the times differ");
        let row = f32::from(BAR_HEIGHT) + f32::from(SLIDER_HEIGHT) / 2.0;
        let earlier = (f32::from(BUTTON_WIDTH) / 2.0, row);
        let later = (640.0 - earlier.0, row);
        for (clicks, position) in [
            (&[later][..], 1),
            (&[later, later, later], 2),
            (&[later, later, earlier], 1),
            (&[earlier], 0),
            (&[(320.0, row)], 1),
            (&[(600.0, row)], 2),
            (&[(600.0, row), (40.0, row)], 0),
        ] {
            let clicked = render_clicked(first.clone(), clicks).expect(renders).image;
            assert_eq!(clicked, shots[position], "{clicks:?} lead to position {position}");
        }
        let [left, middle, right] = [40.0, 320.0, 600.0].map(|place| (place, row));
        let (below, outside) = ((320.0, 300.0), (700.0, 300.0));
        for (paths, position) in [
            (&[&[left, middle][..]][..], 1),
            (&[&[left, middle, right]], 2),
            (&[&[left, below]], 1),
            (&[&[left, outside]], 2),
            (&[&[below, middle, right]], 0),
            (&[&[left, middle], &[below, outside]], 1),
        ] {
            let dragged = render_dragged(first.clone(), paths).expect(renders).image;
            assert_eq!(dragged, shots[position], "drags along {paths:?} end at {position}");
        }
    }

    // Goal: any state renders as the bar, with its view's name, above the scene. Method: render
    // the initial state, and read the bar's colour at its right end, its text's colour inside
    // it, the scene's background just below it, and the colours of the two series only below it.
    #[test]
    fn a_state_renders_as_the_bar_above_its_scene() {
        let shot = render_state(State::initial()).expect("it renders (see headless.rs's tests)");
        let mut scales = 1_u32..=4;
        let scale = scales.find(|scale| scale * 640 == shot.image.width()).expect("whole");
        assert_eq!(shot.image.dimensions(), (scale * 640, scale * 480), "the window's size");
        let edge = scale * u32::from(BAR_HEIGHT);
        let count = |colour: [u8; 3], bar: bool| {
            let [red, green, blue] = colour;
            let sought = Rgba([red, green, blue, u8::MAX]);
            let pixels = shot.image.enumerate_pixels();
            pixels.filter(|&(_, row, pixel)| (row < edge) == bar && *pixel == sought).count()
        };
        let bar = Rgba([0xE2, 0xE8, 0xF0, u8::MAX]);
        let last = shot.image.width() - 1;
        assert_eq!(*shot.image.get_pixel(last, 0), bar, "the bar starts at the top");
        assert_eq!(*shot.image.get_pixel(last, edge - 1), bar, "the bar is as high as it says");
        let paper = Rgba([u8::MAX; 4]);
        assert_eq!(*shot.image.get_pixel(last, edge), paper, "the scene starts below it");
        assert!(count([0x1A, 0x20, 0x2C], true) > 0, "the tab's name is in the bar");
        for (name, colour) in [("line", [31, 119, 180]), ("steps", [214, 39, 40])] {
            assert!(count(colour, false) > 0, "the {name} is drawn");
            assert_eq!(count(colour, true), 0, "the {name} is not over the bar");
        }
    }
}

/// Tests of the window that need only gpui's test platform and no renderer, and run on macOS too.
/// Some others that need no renderer are in `tests`, which macOS does not compile.
#[cfg(test)]
mod platform_tests {
    use std::cell::Cell;
    use std::env;
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::sync::Arc;

    use gpui::{
        App, AppContext as _, Background, Bounds, Context, DispatchPhase, Entity,
        HeadlessAppContext, IntoElement, Modifiers, MouseButton, MouseMoveEvent, MouseUpEvent,
        NoopTextSystem, ParentElement as _, Render, Styled as _, TestAppContext, VisualTestContext,
        Window, WindowHandle, canvas, div, point, px, rgb, size,
    };

    use super::{AppView, open, state_after};
    use crate::app::{Action, BAR_HEIGHT, State};
    use crate::headless::WindowSize;
    use crate::views::profile::SLIDER_HEIGHT;
    use crate::views::profile::testing::Scratch;

    /// A window of gpui's test platform on a run of three times, at the first, where a click or a
    /// drag needs no renderer.
    fn slider_window(scratch: &Scratch) -> (WindowHandle<AppView>, VisualTestContext) {
        for (number, time) in [(0, 0.0), (1, 0.5), (2, 1.0)] {
            scratch.write("run", (number, time), &[time, 2.0]);
        }
        let opened = Action::Profile(scratch.overlay(&["run"]));
        let state = State::initial().after(&opened).expect("the run opens");
        let context = TestAppContext::single();
        let window = context.update(|app| open(state, app)).expect("the window opens");
        context.run_until_parked();
        (window, VisualTestContext::from_window(window.into(), &context))
    }

    /// The position of the slider in `window`.
    fn slider_position(window: WindowHandle<AppView>, context: &mut VisualTestContext) -> u32 {
        let state = window.update(&mut context.cx, |view, _, _| view.state());
        state.expect("the window is open").profile.expect("a run is open").position()
    }

    // Goal: a window that gpui cannot make is an error that says so, with gpui's reason after it.
    // Method: an app whose renderer cannot be made.
    #[test]
    fn a_window_that_cannot_be_made_is_an_error() {
        let system = Arc::new(NoopTextSystem::new());
        let mut headless = HeadlessAppContext::with_platform(system, Arc::new(()), || {
            Err(anyhow::anyhow!("no renderer"))
        });
        let error = headless.update(|app| open(State::initial(), app)).expect_err("no window");
        assert_eq!(format!("{error:#}"), "open a window: no renderer", "the reason");
    }

    // Goal: a state larger than the desktop's display is laid out for the window it gets, not for
    // the one it asks for. Method: `Bounds::centered`, which `open` calls, cuts the size to the
    // display's, 1920x1080 on gpui's test platform.
    #[test]
    fn a_state_larger_than_the_display_takes_the_size_of_its_window() {
        let large = WindowSize { width: 3000, height: 2000 };
        let mut context = TestAppContext::single();
        let state = State { window: large, ..State::initial() };
        let window = context.update(|app| open(state, app)).expect("the window opens");
        let fitted = window.update(&mut context, |view, _, _| view.state().window);
        let expected = WindowSize { width: 1920, height: 1080 };
        assert_eq!(fitted.expect("the window is open"), expected, "the display's size");
    }

    // Goal: an export in the script that `viewer open` runs lands at its relative path. Method:
    // export to a path that climbs from the current directory to the root, and down to the test's
    // directory. An absolute directory no deeper than the current one, put before the path, would
    // land there too, so this does not catch that.
    #[test]
    fn an_export_before_the_window_lands_at_its_relative_path() {
        let scratch = Scratch::new("window-export");
        let file = PathBuf::from(&*scratch.run("plot.svg"));
        let below = file.strip_prefix("/").expect("the test's directory has an absolute path");
        let current = env::current_dir().expect("there is a current directory");
        let climbed = current.components().skip(1).map(|_| "..").collect::<PathBuf>();
        let actions = [Action::Export(climbed.join(below))];
        let context = TestAppContext::single();
        let system = context.text_system().clone();
        let state = state_after(&actions, system).expect("the export is written");
        assert_eq!(state, State::initial(), "an export leaves the state");
        assert!(file.is_file(), "{} is written", file.display());
    }

    // Goal: a click on the track goes to the position whose knob is nearest. Method: click half a
    // pixel on either side of the middle between the first two of three positions, and no other: in
    // a window 640 wide the knob, 8 wide, travels 576 from the track's left end at 28, so that
    // middle lies at 28 + 4 + 576 / 4 = 176.
    #[test]
    fn a_click_on_the_track_goes_to_the_nearest_position() {
        let scratch = Scratch::new("window-nearest");
        let (window, mut context) = slider_window(&scratch);
        let row = px(f32::from(BAR_HEIGHT) + f32::from(SLIDER_HEIGHT) / 2.0);
        for (left, expected) in [(600.0, 2), (175.5, 0), (176.5, 1)] {
            context.simulate_click(point(px(left), row), Modifiers::default());
            assert_eq!(slider_position(window, &mut context), expected, "clicked at {left}");
        }
    }

    // Goal: in a drag that began on the slider, it follows the mouse while the left button is held
    // and not while none is, and that button's release ends the drag, but not the right one's.
    // Method: press on the track, and move with no button held, as after a release that the
    // window never heard of; let the right button go, and move with the left one held; then let
    // that go, and move with it held again.
    #[test]
    fn the_left_button_ends_a_drag_and_the_right_does_not() {
        let scratch = Scratch::new("window-release");
        let (window, mut context) = slider_window(&scratch);
        let row = px(f32::from(BAR_HEIGHT) + f32::from(SLIDER_HEIGHT) / 2.0);
        let [first, second, third] = [40.0, 320.0, 600.0].map(|left| point(px(left), row));
        let none = Modifiers::default();
        context.simulate_mouse_down(first, MouseButton::Left, none);
        context.simulate_mouse_move(third, None, none);
        assert_eq!(slider_position(window, &mut context), 0, "no button is held");
        context.simulate_mouse_up(first, MouseButton::Right, none);
        context.simulate_mouse_move(second, MouseButton::Left, none);
        assert_eq!(slider_position(window, &mut context), 1, "the left button is still down");
        context.simulate_mouse_up(second, MouseButton::Left, none);
        context.simulate_mouse_move(third, MouseButton::Left, none);
        assert_eq!(slider_position(window, &mut context), 1, "the drag has ended");
    }

    // Goal: a place at the slider's own position draws nothing again, and one at another does.
    // Method: count what the view tells gpui while the mouse drags within the first position and
    // then to the second.
    #[test]
    fn a_drag_within_a_position_draws_nothing_again() {
        let scratch = Scratch::new("window-again");
        let (window, mut context) = slider_window(&scratch);
        let view = window.root(&mut context.cx).expect("the window is open");
        let told = Rc::new(Cell::new(0_u32));
        let counted = Rc::clone(&told);
        context.cx.update(|app| {
            app.observe(&view, move |_, _| counted.set(counted.get() + 1)).detach();
        });
        let row = px(f32::from(BAR_HEIGHT) + f32::from(SLIDER_HEIGHT) / 2.0);
        let none = Modifiers::default();
        context.simulate_mouse_down(point(px(40.0), row), MouseButton::Left, none);
        context.simulate_mouse_move(point(px(60.0), row), MouseButton::Left, none);
        assert_eq!(told.get(), 0, "still at the first position");
        context.simulate_mouse_move(point(px(320.0), row), MouseButton::Left, none);
        assert_eq!(told.get(), 1, "at the second");
    }

    /// Lets an event go no further once it bubbles.
    fn stop<Event>(_event: &Event, phase: DispatchPhase, _: &mut Window, app: &mut App) {
        if phase == DispatchPhase::Bubble {
            app.stop_propagation();
        }
    }

    /// The app's view under a layer that lets no movement and no release of the mouse go on.
    struct Covered(Entity<AppView>);

    impl Render for Covered {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let stops = |_, (), window: &mut Window, _: &mut App| {
                window.on_mouse_event(stop::<MouseMoveEvent>);
                window.on_mouse_event(stop::<MouseUpEvent>);
            };
            div().size_full().child(self.0.clone()).child(canvas(|_, _, _| (), stops).absolute())
        }
    }

    // Goal: a drag follows the mouse, and ends, also under an element that stops the mouse's events
    // once they bubble. Method: cover the view with a layer that does so.
    #[test]
    fn a_drag_goes_on_under_an_element_that_stops_events() {
        let scratch = Scratch::new("window-covered");
        let (window, mut context) = slider_window(&scratch);
        let on_screen = window.update(&mut context.cx, |view, _, _| view.state());
        let state = on_screen.expect("the window is open");
        let content = size(px(640.0), px(480.0));
        let covered = context
            .cx
            .open_window(content, |_, covered_cx| Covered(covered_cx.new(|_| AppView::new(state))));
        let mut events = VisualTestContext::from_window(covered.into(), &context.cx);
        events.run_until_parked();
        let row = px(f32::from(BAR_HEIGHT) + f32::from(SLIDER_HEIGHT) / 2.0);
        let [first, second, third] = [40.0, 320.0, 600.0].map(|left| point(px(left), row));
        let position = |seen: &mut VisualTestContext| {
            let read = covered.update(&mut seen.cx, |cover, _, app| cover.0.read(app).state());
            read.expect("the window is open").profile.expect("a run is open").position()
        };
        let none = Modifiers::default();
        events.simulate_mouse_down(first, MouseButton::Left, none);
        events.simulate_mouse_move(second, MouseButton::Left, none);
        assert_eq!(position(&mut events), 1, "the drag follows the mouse");
        events.simulate_mouse_up(second, MouseButton::Left, none);
        events.simulate_mouse_move(third, MouseButton::Left, none);
        assert_eq!(position(&mut events), 1, "the drag has ended");
    }

    // Goal: the slider's knob has the colour of the ink and its rail that of the rail. Method: at
    // the first position, find what the window painted where the knob lies, 6 inside the slider's
    // row, and where the rail lies, 2 thick in the row's middle, and compare its colour.
    #[test]
    fn the_slider_has_the_colours_of_ink_and_rail() {
        let scratch = Scratch::new("window-colours");
        let (_, mut context) = slider_window(&scratch);
        let (quads, scale) =
            context.update(|window, _| (window.painted_quads(), window.scale_factor()));
        let knob = Bounds::new(point(px(28.0), px(34.0)), size(px(8.0), px(16.0)));
        let rail = Bounds::new(point(px(28.0), px(41.0)), size(px(584.0), px(2.0)));
        for (name, place, colour) in [("knob", knob, 0x001A_202C), ("rail", rail, 0x00A0_AEC0)] {
            let painted = quads.iter().find(|quad| quad.bounds == place.scale(scale));
            let background = painted.expect("it is painted there").background;
            assert_eq!(background, Background::from(rgb(colour)), "the {name}");
        }
    }
}
