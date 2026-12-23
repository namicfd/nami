//! The gpui view of the app: the view switcher's bar, and below it the scene of the state; and the
//! window on the desktop that shows it.

use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use anyhow::{Context as _, Result};
use gpui::{
    App, AppContext as _, Application, Bounds, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    TextSystem, TitlebarOptions, Window, WindowBounds, WindowHandle, WindowOptions,
    WindowTextSystem, div, px, rgb, size,
};

use crate::app::{Action, BAR_HEIGHT, FONT_FAMILY, State, ViewKind};
#[cfg(target_os = "linux")]
use crate::display;
use crate::headless::WindowSize;
use crate::paint::{self, Measurer};
use crate::{frame, script};

/// The window's title.
const TITLE: &str = "nami viewer";

/// The background of the scene, on which its ink is black.
const PAPER: u32 = 0x00FF_FFFF;

/// The background of the switcher's bar.
const BAR: u32 = 0x00E2_E8F0;

/// The colour of the text of the bar and of messages.
const INK: u32 = 0x001A_202C;

/// The gpui view of one state of the app.
#[derive(Debug)]
pub struct AppView {
    /// The state it shows.
    state: State,
}

impl AppView {
    /// A view that shows `state`.
    #[must_use]
    pub const fn new(state: State) -> Self {
        Self { state }
    }

    /// The state it shows.
    #[must_use]
    pub const fn state(&self) -> State {
        self.state
    }

    /// Resizes the state to the content of `window`, so that the scene is laid out for it.
    fn fit(&mut self, window: &Window, context: &mut Context<Self>) {
        self.state = self.state.after(&Action::Resize(content_size(window)));
        context.notify();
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

/// The gpui application on this desktop, which has not started yet.
///
/// # Errors
///
/// On Linux, [`display::check`] finds no Wayland display that answers, without which gpui would
/// panic.
#[cfg(target_os = "linux")]
pub fn application() -> Result<Application> {
    display::check(&gpui::GraphicalEnvironment::detect())?;
    Ok(gpui_platform::linux(gpui::WindowingModes::WAYLAND))
}

/// The gpui application on this desktop, which has not started yet.
///
/// # Errors
///
/// None on this platform.
#[cfg(not(target_os = "linux"))]
pub fn application() -> Result<Application> {
    Ok(gpui_platform::application())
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
    let steps = script::run(State::initial(), actions, Path::new(""), &measure)?;
    Ok(steps.last().map_or_else(State::initial, |step| step.state))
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
    /// one on the scene's background; then the scene, or, in a window too small for it, why
    /// there is none. Where the desktop draws no frame around the window, it adds one.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.state.view;
        let tabs = ViewKind::ALL.map(|view| {
            let background = if view == current { PAPER } else { BAR };
            div().id(view.name()).px_3().bg(rgb(background)).child(view.name()).on_click(
                cx.listener(move |shown, _, _, listener_cx| {
                    shown.state = shown.state.after(&Action::View(view));
                    listener_cx.notify();
                }),
            )
        });
        let height = px(f32::from(BAR_HEIGHT));
        let bar = div().flex().flex_none().h(height).w_full().bg(rgb(BAR)).children(tabs);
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
                bar.children(framed.then(frame::handle)).children(framed.then(frame::close_button)),
            )
            .child(content)
            .children(framed.then(frame::edges).into_iter().flatten())
    }
}

/// The tests of the view and its window. One renders, which macOS does only on the main thread, so
/// the module is not compiled there; the others need no renderer.
#[cfg(all(test, not(target_os = "macos")))]
mod tests {
    use anyhow::Result;
    use gpui::{App, TestAppContext, WindowHandle, px, size};
    use image::Rgba;

    use super::{AppView, open, state_after};
    use crate::app::{Action, BAR_HEIGHT, State};
    use crate::headless::{WindowSize, render_state};
    use crate::script;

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
