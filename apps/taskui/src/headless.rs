//! Headless rendering: a board drawn to an image, with no display (ADR-20261201-2115, point 5).
//!
//! On Linux the renderer is gpui's wgpu renderer, which in CI runs on Mesa's software Vulkan.
//! The generic headless platform there lays text out but draws no glyphs, so the text system
//! is gpui's cosmic-text system, with the system's fonts. On macOS the renderer is Metal, which
//! renders headlessly only on the main thread: a test runs on a worker thread there, so the
//! tests that render are compiled only off macOS, and the binary renders instead.

use std::fmt::{self, Debug, Formatter};
use std::sync::Arc;

use anyhow::{Context as _, anyhow};
use gpui::{
    AnyWindowHandle, AppContext as _, HeadlessAppContext, Pixels, PlatformTextSystem, Size,
    WindowHandle, px, size,
};
use image::RgbaImage;

use crate::app::View;
use crate::board::Board;
use crate::chart::Chart;
use crate::scene::{Highlights, Scene};
use crate::view::BoardView;

/// The font that the Linux text system falls back to when a style names none it has.
#[cfg(target_os = "linux")]
const FALLBACK_FONT: &str = "DejaVu Sans";

/// The size of the window the binary renders the fixed board in, in logical pixels.
pub const WINDOW: WindowSize = WindowSize { width: 860, height: 180 };

/// A window's size in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowSize {
    /// The width.
    pub width: u16,
    /// The height.
    pub height: u16,
}

impl WindowSize {
    /// The size as gpui has it.
    fn bounds(self) -> Size<Pixels> {
        size(px(f32::from(self.width)), px(f32::from(self.height)))
    }
}

/// A rendered board: the image, in device pixels, and the window's scale factor.
#[derive(Debug)]
pub struct Shot {
    /// The window's pixels.
    pub image: RgbaImage,
    /// Device pixels per logical pixel.
    pub scale: f32,
}

/// A headless window that stays open while it shows one scene after another, as a script needs.
pub struct SceneWindow {
    /// The app that the window belongs to.
    headless: HeadlessAppContext,
    /// The window.
    handle: WindowHandle<BoardView>,
    /// Its size in logical pixels.
    size: WindowSize,
    /// True if a whole card of the scene lies in it, so that a picture of one colour is a failure.
    card: bool,
}

impl Debug for SceneWindow {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("SceneWindow").field("size", &self.size).finish_non_exhaustive()
    }
}

impl SceneWindow {
    /// Opens a window of `window`'s size that shows `scene`.
    ///
    /// On macOS, call it on the main thread only.
    ///
    /// # Errors
    ///
    /// When gpui cannot open the window.
    pub fn open(scene: Scene, window: WindowSize) -> anyhow::Result<Self> {
        let mut headless = app();
        let card = scene.shows_a_whole_card(window);
        let (handle, _) = open(&mut headless, BoardView::showing(scene), window)?;
        Ok(Self { headless, handle, size: window, card })
    }

    /// Shows `scene` instead of the one before.
    ///
    /// # Errors
    ///
    /// When the window is gone.
    pub fn show(&mut self, scene: Scene) -> anyhow::Result<()> {
        self.card = scene.shows_a_whole_card(self.size);
        let update =
            self.handle.update(&mut self.headless, |view, _, context| view.show(scene, context));
        update.context("show the scene")
    }

    /// What the window shows.
    ///
    /// # Errors
    ///
    /// When gpui has no headless renderer for this platform or cannot capture the frame, or the
    /// frame is one colour although a whole card lies in the window. A view moved off the board is
    /// one colour, and no error.
    pub fn shot(&mut self) -> anyhow::Result<Shot> {
        let bounds = self.size.bounds();
        let shot = capture(&mut self.headless, self.handle.into(), bounds)?;
        if self.card { refuse_blank(shot).map_err(|reason| anyhow!(reason)) } else { Ok(shot) }
    }
}

/// Renders `board` in a headless window of `window`'s size.
///
/// On macOS, call it on the main thread only.
///
/// # Errors
///
/// When gpui cannot open the window, has no headless renderer for this platform, or cannot
/// capture the frame.
pub fn render(board: &Board, window: WindowSize) -> anyhow::Result<Shot> {
    draw(&mut app(), board, window)
}

/// `shot`, unless it is one colour, so that nothing was drawn. The binary writes no such shot of
/// the fixed board, nor of a scene with a whole card in the window ([`SceneWindow::shot`]).
///
/// # Errors
///
/// The reason to print, when `shot` is one colour.
pub fn refuse_blank(shot: Shot) -> Result<Shot, &'static str> {
    if is_one_colour(&shot.image) {
        return Err("the board rendered as one colour: nothing was drawn");
    }
    assert!(!is_one_colour(&shot.image), "a drawn shot has at least two colours");
    Ok(shot)
}

/// A headless app with this platform's text system and headless renderer.
fn app() -> HeadlessAppContext {
    HeadlessAppContext::with_platform(
        text_system(),
        Arc::new(()),
        gpui_platform::current_headless_renderer,
    )
}

/// The app of [`app`], for the other modules' tests that render.
#[cfg(all(test, not(target_os = "macos")))]
pub(crate) fn headless_app() -> HeadlessAppContext {
    app()
}

/// Draws `board` with `headless` in a window of `window`'s size.
///
/// # Errors
///
/// When gpui cannot open the window, or cannot capture the frame.
fn draw(
    headless: &mut HeadlessAppContext,
    board: &Board,
    window: WindowSize,
) -> anyhow::Result<Shot> {
    let scene = Scene::new(
        &Chart::of_columns(board.clone()),
        &View::initial(),
        Highlights::default(),
        window,
    );
    let (handle, bounds) = open(headless, BoardView::showing(scene), window)?;
    capture(headless, handle.into(), bounds)
}

/// Opens a window of `window`'s size that shows `view`, and returns it with its logical size.
///
/// # Errors
///
/// When gpui cannot open the window.
fn open(
    headless: &mut HeadlessAppContext,
    view: BoardView,
    window: WindowSize,
) -> anyhow::Result<(WindowHandle<BoardView>, Size<Pixels>)> {
    assert!(window.width > 0, "a window is not empty: {window:?}");
    assert!(window.height > 0, "a window is not empty: {window:?}");
    let bounds = window.bounds();
    let handle =
        headless.open_window(bounds, |_, app| app.new(|_| view)).context("open a window")?;
    Ok((handle, bounds))
}

/// The frame of `window`, which `headless` opened with the logical size `bounds`.
///
/// # Errors
///
/// When the window is gone, or gpui cannot capture the frame.
fn capture(
    headless: &mut HeadlessAppContext,
    window: AnyWindowHandle,
    bounds: Size<Pixels>,
) -> anyhow::Result<Shot> {
    let image = headless.capture_screenshot(window).context("capture the window")?;
    let scale = headless
        .update_window(window, |_, drawn, _| drawn.scale_factor())
        .expect("the window just captured is open");
    assert!(scale > 0.0, "a window has a positive scale factor, not {scale}");
    let device = bounds.to_device_pixels(scale);
    let expected = (u32::try_from(device.width.0), u32::try_from(device.height.0));
    assert_eq!(
        (Ok(image.width()), Ok(image.height())),
        expected,
        "the capture is the window's size in device pixels, at scale {scale}"
    );
    Ok(Shot { image, scale })
}

/// True if every pixel of `image` has the same colour, as when nothing was drawn.
#[must_use]
pub fn is_one_colour(image: &RgbaImage) -> bool {
    let mut pixels = image.pixels();
    let Some(first) = pixels.next() else {
        return true;
    };
    pixels.all(|pixel| pixel == first)
}

/// The text system: cosmic-text on Linux, where the headless platform draws no glyphs, and the
/// platform's own elsewhere.
#[cfg(target_os = "linux")]
fn text_system() -> Arc<dyn PlatformTextSystem> {
    Arc::new(gpui_wgpu::CosmicTextSystem::new(FALLBACK_FONT))
}

/// The text system: cosmic-text on Linux, where the headless platform draws no glyphs, and the
/// platform's own elsewhere.
#[cfg(not(target_os = "linux"))]
fn text_system() -> Arc<dyn PlatformTextSystem> {
    gpui_platform::current_platform(true).text_system()
}

#[cfg(test)]
mod tests {
    #[cfg(not(target_os = "macos"))]
    use std::sync::Arc;

    #[cfg(not(target_os = "macos"))]
    use gpui::{
        AppContext as _, Bounds, HeadlessAppContext, InputEvent as _, MouseButton, MouseDownEvent,
        MouseMoveEvent, MouseUpEvent, PinchEvent, PlatformInput, ScrollDelta, ScrollEvent,
        WindowHandle, point, px, size,
    };
    use image::{Rgba, RgbaImage};

    use super::{Shot, WINDOW, is_one_colour, refuse_blank};
    #[cfg(not(target_os = "macos"))]
    use super::{app, capture, draw, open, render, text_system};
    use crate::board;
    #[cfg(not(target_os = "macos"))]
    use crate::board::{Board, Rect};
    #[cfg(not(target_os = "macos"))]
    use crate::view::BoardView;
    #[cfg(not(target_os = "macos"))]
    use crate::{app as state, headless::SceneWindow};

    /// What a render needs on Linux, for the message when it fails.
    #[cfg(not(target_os = "macos"))]
    const RENDERS: &str = "the board renders; on Linux that needs a Vulkan driver (Mesa's \
                           lavapipe: mesa-vulkan-drivers and libvulkan1) and DejaVu Sans \
                           (fonts-dejavu-core)";

    // Goal: an image is one colour exactly when no pixel differs from the first, so that
    // `refuse_blank` finds a blank render, and an empty image counts as blank.
    #[test]
    fn one_colour_means_nothing_was_drawn() {
        let mut image = RgbaImage::from_pixel(3, 2, Rgba([13, 16, 23, 255]));
        assert!(is_one_colour(&image), "a blank image");
        image.put_pixel(2, 1, Rgba([13, 16, 23, 254]));
        assert!(!is_one_colour(&image), "one pixel differs, in alpha only");
        assert!(is_one_colour(&RgbaImage::new(0, 0)), "an empty image");
    }

    // Goal: where a card should be seen, the binary writes only a shot in which something was
    // drawn: a shot of two colours passes unchanged, and one of one colour is refused with the
    // reason that the binary prints. It renders nothing, so it runs on macOS too.
    #[test]
    fn a_shot_of_one_colour_is_refused() {
        let mut image = RgbaImage::from_pixel(3, 2, Rgba([13, 16, 23, 255]));
        let why = "the board rendered as one colour: nothing was drawn";
        let blank = refuse_blank(Shot { image: image.clone(), scale: 2.0 });
        assert_eq!(blank.map(|shot| shot.image), Err(why), "a blank shot is refused");
        image.put_pixel(2, 1, Rgba([247, 250, 252, 255]));
        let drawn = refuse_blank(Shot { image: image.clone(), scale: 2.0 }).expect("drawn");
        assert_eq!(drawn.image, image, "a drawn shot passes unchanged");
        assert!(drawn.scale.total_cmp(&2.0).is_eq(), "with its scale factor");
    }

    // Goal: the board that `taskui <png>` draws has three lanes, each with a heading and a card,
    // cards in all four states, and every label inside that command's window. It renders nothing,
    // so it runs on macOS too, where the tests that render are not compiled.
    #[test]
    fn the_fixed_board_has_three_lanes() {
        let fixed = board::fixed();
        assert_eq!(fixed.lanes.len(), 3, "three lanes: {fixed:?}");
        for lane in &fixed.lanes {
            assert!(!lane.plan.is_empty(), "{lane:?}");
            assert!(!lane.cards.is_empty(), "{lane:?}");
        }
        let mut states: Vec<&str> = fixed
            .lanes
            .iter()
            .flat_map(|lane| &lane.cards)
            .map(|card| board::state_name(&card.state))
            .collect();
        states.sort_unstable();
        states.dedup();
        assert_eq!(states, ["blocked", "claimed", "done", "ready"], "every state is shown");
        for area in fixed.label_areas() {
            assert!(
                u32::from(area.left) + u32::from(area.width) <= u32::from(WINDOW.width),
                "{area:?}"
            );
            assert!(
                u32::from(area.top) + u32::from(area.height) <= u32::from(WINDOW.height),
                "{area:?}"
            );
        }
    }

    // Goal: every label is drawn. The same board with empty labels must differ inside every
    // heading's and card's area, so a text system that lays text out but draws no glyphs
    // fails here.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_shot_draws_every_label() {
        let fixed = board::fixed();
        let labelled = render(&fixed, WINDOW).expect(RENDERS);
        let blank = render(&fixed.without_labels(), WINDOW).expect(RENDERS);
        assert_eq!(labelled.image.dimensions(), blank.image.dimensions(), "the same window");
        let areas = fixed.label_areas();
        assert_eq!(areas.len(), 3 + 5, "three headings and five cards");
        for area in areas {
            let changed = changed_pixels(&labelled, &blank, area);
            assert!(changed > 0, "no glyph drawn in {area:?}");
        }
    }

    // Goal: the image is the window's size in device pixels: its logical size times its
    // scale factor, as gpui rounds it.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_shot_has_the_window_size() {
        let shot = render(&Board { lanes: Vec::new() }, WINDOW).expect(RENDERS);
        let logical = size(px(f32::from(WINDOW.width)), px(f32::from(WINDOW.height)));
        let device = logical.to_device_pixels(shot.scale);
        let expected =
            (u32::try_from(device.width.0).unwrap(), u32::try_from(device.height.0).unwrap());
        assert_eq!(shot.image.dimensions(), expected, "scale factor {}", shot.scale);
        assert!(expected.0 >= u32::from(WINDOW.width), "a scale factor of at least one");
    }

    // Goal: a capture fails when its window is gone, and its error names the step. Method: open
    // a window, close it, then capture it.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_capture_of_a_closed_window_names_the_step() {
        let mut headless = app();
        let bounds = size(px(8.0), px(8.0));
        let view = BoardView::new(Board { lanes: Vec::new() });
        let handle = headless.open_window(bounds, |_, app| app.new(|_| view)).expect(RENDERS);
        let closed = headless.update_window(handle.into(), |_, window, _| window.remove_window());
        assert!(closed.is_ok(), "the window was open: {closed:?}");
        let error = capture(&mut headless, handle.into(), bounds).expect_err("the window is gone");
        assert_eq!(error.to_string(), "capture the window", "{error:#}");
    }

    // Goal: a window that gpui cannot open, as when it has no renderer, fails the draw, and its
    // error names the step. Method: an app whose renderer cannot be made. It draws nothing, but
    // its app makes the platform's text system, which on macOS no run of this test has tried
    // off the main thread, so it stays off macOS like the tests that render.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_window_without_a_renderer_names_the_step() {
        let mut headless = HeadlessAppContext::with_platform(text_system(), Arc::new(()), || {
            Err(anyhow::anyhow!("no renderer"))
        });
        let error = draw(&mut headless, &board::fixed(), WINDOW).expect_err("no renderer");
        assert_eq!(error.to_string(), "open a window", "{error:#}");
    }

    // Goal: a window that shows one scene after another draws each as a new window would, so that
    // a script's render after a step shows that step's state. Method: select a card, which
    // changes the picture, zoom, and go back, and compare each frame with a new window's.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_window_shows_each_scene_in_turn() {
        let small = super::WindowSize { width: 600, height: 240 };
        let start = state::testing::state();
        let selected = start.after(&state::Action::Select("a-held".to_owned())).expect("a task");
        let zoomed = selected.after(&state::Action::Zoom(150)).expect("a zoom");
        let mut window = SceneWindow::open(start.scene(small), small).expect(RENDERS);
        let mut frames = vec![window.shot().expect(RENDERS).image];
        for next in [&selected, &zoomed, &start] {
            window.show(next.scene(small)).expect("the window is open");
            let frame = window.shot().expect(RENDERS).image;
            let mut fresh = SceneWindow::open(next.scene(small), small).expect(RENDERS);
            let other = fresh.shot().expect(RENDERS).image;
            assert_eq!(differing(&frame, &other), 0, "as a new window: {next:?}");
            let before = &frames[frames.len() - 1];
            assert!(differing(&frame, before) > 0, "the picture changed: {next:?}");
            frames.push(frame);
        }
        assert_eq!(differing(&frames[0], &frames[3]), 0, "back at the first scene");
    }

    // Goal: a frame of one colour is refused exactly while a whole card lies in the window, so that
    // a lost picture is an error and a view moved off the board is none. Method: a scene moved off
    // the board draws no card, which is a real frame of one colour; then the window is told that a
    // card lies in it, as if the renderer had lost that card.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_blank_frame_is_refused_only_with_a_whole_card() {
        let start = state::testing::state();
        let far = state::Pan { left: -state::PAN_MAX, top: 0 };
        let away = start.after(&state::Action::Pan(far)).expect("a pan");
        let mut window = SceneWindow::open(start.scene(WINDOW), WINDOW).expect(RENDERS);
        assert!(window.card, "the first scene has a whole card");
        window.show(away.scene(WINDOW)).expect("the window is open");
        let blank = window.shot().expect("no card is missing from the frame");
        assert!(is_one_colour(&blank.image), "nothing lies in the window");
        window.card = true;
        let refused = window.shot().map(|shot| shot.image.dimensions());
        let error = refused.expect_err("a card is missing from the frame");
        let why = "the board rendered as one colour: nothing was drawn";
        assert_eq!(error.to_string(), why, "{error:#}");
        window.show(start.scene(WINDOW)).expect("the window is open");
        assert!(window.card, "the first scene again");
        assert!(!is_one_colour(&window.shot().expect(RENDERS).image), "its cards are drawn");
    }

    /// How many pixels differ between two images of one size.
    #[cfg(not(target_os = "macos"))]
    fn differing(first: &RgbaImage, second: &RgbaImage) -> usize {
        assert_eq!(first.dimensions(), second.dimensions(), "the same window");
        first.pixels().zip(second.pixels()).filter(|(one, other)| one != other).count()
    }

    /// How many pixels inside `area` differ between two shots of the same window.
    #[cfg(not(target_os = "macos"))]
    fn changed_pixels(first: &Shot, second: &Shot, area: Rect) -> usize {
        assert!(first.scale.total_cmp(&second.scale).is_eq(), "the same scale factor");
        let logical = Bounds::new(
            point(px(f32::from(area.left)), px(f32::from(area.top))),
            size(px(f32::from(area.width)), px(f32::from(area.height))),
        );
        let device = logical.to_device_pixels(first.scale);
        let left = u32::try_from(device.origin.x.0).unwrap();
        let top = u32::try_from(device.origin.y.0).unwrap();
        let right = left + u32::try_from(device.size.width.0).unwrap();
        let bottom = top + u32::try_from(device.size.height.0).unwrap();
        assert!(right <= first.image.width(), "{area:?}");
        assert!(bottom <= first.image.height(), "{area:?}");
        (top..bottom)
            .flat_map(|row| (left..right).map(move |column| (column, row)))
            .filter(|&(column, row)| {
                first.image.get_pixel(column, row) != second.image.get_pixel(column, row)
            })
            .count()
    }

    /// Hands `event` to `window`, as the desktop does.
    #[cfg(not(target_os = "macos"))]
    fn send(
        headless: &mut HeadlessAppContext,
        window: WindowHandle<BoardView>,
        event: PlatformInput,
    ) {
        let sent = headless
            .update_window(window.into(), |_, target, app| target.dispatch_event(event, app));
        assert!(sent.is_ok(), "the window is open");
    }

    // Goal: the mouse drives a window: a click selects the card under it, a drag moves the board, a
    // wheel turn and a pinch zoom around the cursor, and a click on the background deselects.
    // Method: hand gpui the events that a desktop sends, with a frame drawn between them, and read
    // the view's state after each.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_mouse_drives_the_window() {
        let mut headless = app();
        let size = state::WINDOW;
        let view = BoardView::interactive(state::testing::state());
        let (handle, bounds) = open(&mut headless, view, size).expect(RENDERS);
        let position = point(px(100.0), px(120.0));
        let away = point(px(130.0), px(110.0));
        let button = MouseButton::Left;
        let down = MouseDownEvent { button, position, ..MouseDownEvent::default() };
        let click = MouseUpEvent { button, position, ..MouseUpEvent::default() };
        let drag = MouseMoveEvent {
            position: away,
            pressed_button: Some(button),
            ..MouseMoveEvent::default()
        };
        let release = MouseUpEvent { position: away, ..click.clone() };
        let wheel = ScrollEvent {
            position,
            delta: ScrollDelta::Lines(point(0.0, 2.0)),
            ..ScrollEvent::default()
        };
        let pinch = PinchEvent { position, delta: -0.28, ..PinchEvent::default() };
        let empty = point(px(700.0), px(600.0));
        let mut views = Vec::new();
        for events in [
            vec![down.clone().to_platform_input(), click.clone().to_platform_input()],
            vec![
                down.clone().to_platform_input(),
                drag.to_platform_input(),
                release.to_platform_input(),
            ],
            vec![wheel.to_platform_input()],
            vec![pinch.to_platform_input()],
            vec![
                MouseDownEvent { position: empty, ..down }.to_platform_input(),
                MouseUpEvent { position: empty, ..click }.to_platform_input(),
            ],
        ] {
            let _: Shot = capture(&mut headless, handle.into(), bounds).expect(RENDERS);
            for event in events {
                send(&mut headless, handle, event);
            }
            let shown = handle.update(&mut headless, |board, _, _| board.state().cloned());
            views.push(shown.expect("the window is open").expect("a state").view().clone());
        }
        let selected: Vec<bool> = views.iter().map(|shown| shown.selected.is_some()).collect();
        assert_eq!(selected, [true, true, true, true, false], "selected until the last click");
        assert_eq!(views[0].selected.as_deref(), Some("a-held"), "the card under the click");
        assert_eq!(views[1].pan, state::Pan { left: 30, top: -10 }, "the drag's way");
        let zooms: Vec<u16> = views.iter().map(|shown| shown.zoom).collect();
        assert_eq!(zooms, [100, 100, 120, 100, 100], "in by five steps and out by five");
        let first = &views[2].pan;
        assert_eq!((first.left, first.top), (16, -36), "around the cursor");
    }

    // Goal: the two themes draw one board in other colours.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_themes_have_their_backgrounds() {
        let dark = state::testing::state();
        let light = dark.after(&state::Action::SetTheme(state::Theme::Light)).expect("a theme");
        for (shown, expected) in
            [(dark, [0x0D, 0x10, 0x17, 0xFF]), (light, [0xEC, 0xEF, 0xF4, 0xFF])]
        {
            let mut window = SceneWindow::open(shown.scene(WINDOW), WINDOW).expect(RENDERS);
            let picture = window.shot().expect(RENDERS).image;
            assert_eq!(picture.get_pixel(2, 2).0, expected, "{:?}", shown.view().theme);
        }
    }
}
