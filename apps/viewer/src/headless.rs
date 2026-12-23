//! The headless renderer: any state of the app to PNG, without a window, for agents and tests
//! (ADR-20261217-0004, point 7; ADR-20261201-2115, point 5).
//!
//! [`render_state`] renders a state of the app, and [`render`] any gpui view, such as a
//! [`Label`], one line of text on the background, whose render shows that the text system draws
//! glyphs. On Linux the renderer is gpui's wgpu renderer, which in CI runs on Mesa's software
//! Vulkan. The generic headless platform there lays text out but draws no glyphs, so the text
//! system is gpui's cosmic-text system, with the system's fonts, as for taskui. On macOS the
//! renderer is Metal, which renders headlessly only on the main thread: a test runs on a worker
//! thread there, so the tests that render are compiled only off macOS, and the binary renders
//! instead.
//!
//! gpui takes the text system as an `Arc<dyn PlatformTextSystem>`. tidy's `kernel-indirection`
//! excuses that `dyn` only in this file's two variants of `text_system`
//! (ADR-20261204-1111, as ADR-20261222-0904 amends it).

use std::rc::Rc;
use std::sync::Arc;

use anyhow::Context as _;
use gpui::{
    AnyWindowHandle, AppContext as _, Context, HeadlessAppContext, IntoElement, ParentElement as _,
    Pixels, PlatformTextSystem, Render, Size, Styled as _, TextSystem, Window, WindowTextSystem,
    div, px, rgb, size,
};
use image::RgbaImage;

use crate::app::State;
use crate::paint::Measurer;
use crate::window::AppView;

/// The font that the Linux text system falls back to when a style names none it has.
#[cfg(target_os = "linux")]
const FALLBACK_FONT: &str = "DejaVu Sans";

/// The background colour of a label's window.
const BACKGROUND: u32 = 0x000D_1017;

/// The colour of a label's text.
const FOREGROUND: u32 = 0x00F7_FAFC;

/// The space between the window's edges and a label's text, in logical pixels.
const MARGIN: f32 = 16.0;

/// The text of the fixed label.
pub const FIXED_LABEL: &str = "nami viewer";

/// The size of the fixed label's window, in logical pixels.
pub const WINDOW: WindowSize = WindowSize { width: 320, height: 80 };

/// The reason that [`refuse_blank`] gives for a render of one colour.
pub const BLANK: &str = "the window rendered as one colour: nothing was drawn";

/// A window's size in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowSize {
    /// The width.
    pub width: u16,
    /// The height.
    pub height: u16,
}

/// A rendered window: the image, in device pixels, and the window's scale factor.
#[derive(Debug)]
pub struct Shot {
    /// The window's pixels.
    pub image: RgbaImage,
    /// Device pixels per logical pixel.
    pub scale: f32,
}

/// One line of text on the background.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    /// The text it draws, which may be empty.
    text: String,
}

impl Label {
    /// A view that draws `text`.
    #[must_use]
    pub fn new(text: &str) -> Self {
        let label = Self { text: text.to_owned() };
        assert_eq!(label.text, text, "the label draws the text it was given");
        label
    }
}

impl Render for Label {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .p(px(MARGIN))
            .bg(rgb(BACKGROUND))
            .text_color(rgb(FOREGROUND))
            .child(self.text.clone())
    }
}

/// Renders `state`, as the app's window shows it, in a headless window of the state's size.
///
/// On macOS, call it on the main thread only.
///
/// # Errors
///
/// As [`render`].
pub fn render_state(state: State) -> anyhow::Result<Shot> {
    let window = state.window;
    render(AppView::new(state), window)
}

/// A measurer that uses the text system of the headless renders, so that an SVG exported with
/// it is laid out as the renders are.
#[must_use]
pub fn measurer() -> Measurer {
    Measurer::new(Rc::new(WindowTextSystem::new(Arc::new(TextSystem::new(text_system())))))
}

/// Renders `view` in a headless window of `window`'s size.
///
/// On macOS, call it on the main thread only.
///
/// # Errors
///
/// When gpui cannot open the window, has no headless renderer for this platform, or cannot
/// capture the frame.
pub fn render<View: Render>(view: View, window: WindowSize) -> anyhow::Result<Shot> {
    draw(&mut app(), view, window)
}

/// `shot`, unless it is one colour, so that nothing was drawn: the binary writes no such shot.
///
/// # Errors
///
/// [`BLANK`], the reason to print, when `shot` is one colour.
pub fn refuse_blank(shot: Shot) -> Result<Shot, &'static str> {
    if is_one_colour(&shot.image) {
        return Err(BLANK);
    }
    Ok(shot)
}

/// True if every pixel of `image` has the same colour, as when nothing was drawn. An empty
/// image counts as one colour.
#[must_use]
pub fn is_one_colour(image: &RgbaImage) -> bool {
    let mut pixels = image.pixels();
    let Some(first) = pixels.next() else {
        return true;
    };
    pixels.all(|pixel| pixel == first)
}

/// A headless app with this platform's text system and headless renderer.
fn app() -> HeadlessAppContext {
    HeadlessAppContext::with_platform(
        text_system(),
        Arc::new(()),
        gpui_platform::current_headless_renderer,
    )
}

/// Draws `view` with `headless` in a window of `window`'s size.
///
/// # Errors
///
/// When gpui cannot open the window, or cannot capture the frame.
fn draw<View: Render>(
    headless: &mut HeadlessAppContext,
    view: View,
    window: WindowSize,
) -> anyhow::Result<Shot> {
    assert!(window.width > 0, "a window is not empty: {window:?}");
    assert!(window.height > 0, "a window is not empty: {window:?}");
    let bounds = size(px(f32::from(window.width)), px(f32::from(window.height)));
    let handle =
        headless.open_window(bounds, |_, app| app.new(|_| view)).context("open a window")?;
    capture(headless, handle.into(), bounds)
}

/// Renders `state` as [`render_state`] does, after a left click at each of `clicks`, in order: a
/// place in the window in logical pixels, from its top-left corner.
#[cfg(all(test, not(target_os = "macos")))]
pub(crate) fn render_clicked(state: State, clicks: &[(f32, f32)]) -> anyhow::Result<Shot> {
    let inputs: Vec<_> = clicks.iter().flat_map(|&place| [press(place), release(place)]).collect();
    render_after(state, &inputs)
}

/// Renders `state` as [`render_state`] does, after a drag along each of `paths`, in order: the left
/// button goes down at the path's first place, is held over the others and goes up at the last.
/// Then the mouse moves to the first place of all with no button held.
#[cfg(all(test, not(target_os = "macos")))]
pub(crate) fn render_dragged(state: State, paths: &[&[(f32, f32)]]) -> anyhow::Result<Shot> {
    let mut inputs = Vec::new();
    for path in paths {
        let (Some(&first), Some(&last)) = (path.first(), path.last()) else {
            anyhow::bail!("a drag needs a place to start");
        };
        inputs.push(press(first));
        let held = path.iter().skip(1);
        inputs.extend(held.map(|&place| moved(place, Some(gpui::MouseButton::Left))));
        inputs.push(release(last));
    }
    let first = paths.first().and_then(|path| path.first());
    inputs.extend(first.map(|&place| moved(place, None)));
    render_after(state, &inputs)
}

/// The left button going down at `place`.
#[cfg(all(test, not(target_os = "macos")))]
fn press((left, top): (f32, f32)) -> gpui::PlatformInput {
    gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
        button: gpui::MouseButton::Left,
        position: gpui::point(px(left), px(top)),
        modifiers: gpui::Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    })
}

/// The left button going up at `place`.
#[cfg(all(test, not(target_os = "macos")))]
fn release((left, top): (f32, f32)) -> gpui::PlatformInput {
    gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
        button: gpui::MouseButton::Left,
        position: gpui::point(px(left), px(top)),
        modifiers: gpui::Modifiers::default(),
        click_count: 1,
    })
}

/// The mouse arriving at `place` with `pressed_button` held.
#[cfg(all(test, not(target_os = "macos")))]
fn moved(
    (left, top): (f32, f32),
    pressed_button: Option<gpui::MouseButton>,
) -> gpui::PlatformInput {
    gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
        position: gpui::point(px(left), px(top)),
        pressed_button,
        modifiers: gpui::Modifiers::default(),
    })
}

/// Renders `state` as [`render_state`] does, after the mouse's `inputs`, in order.
#[cfg(all(test, not(target_os = "macos")))]
fn render_after(state: State, inputs: &[gpui::PlatformInput]) -> anyhow::Result<Shot> {
    let WindowSize { width, height } = state.window;
    let bounds = size(px(f32::from(width)), px(f32::from(height)));
    let mut headless = app();
    let view = AppView::new(state);
    let handle =
        headless.open_window(bounds, |_, app| app.new(|_| view)).context("open a window")?.into();
    for input in inputs {
        // An input lands on what the last frame drew.
        let frame = capture(&mut headless, handle, bounds)?;
        assert!(!is_one_colour(&frame.image), "there is something under the mouse");
        headless.update_window(handle, |_, window, app| {
            let _: gpui::DispatchEventResult = window.dispatch_event(input.clone(), app);
        })?;
    }
    capture(&mut headless, handle, bounds)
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
    use image::{Rgba, RgbaImage};

    use super::{BLANK, Shot, is_one_colour, refuse_blank};

    // Goal: the binary writes only a render in which something was drawn. A shot of one colour
    // is refused with the reason that the binary prints, an empty image counts as one colour,
    // and a shot that differs in one pixel, if only in alpha, passes unchanged. It renders
    // nothing, so it runs on macOS too.
    #[test]
    fn a_render_of_one_colour_is_refused() {
        let mut image = RgbaImage::from_pixel(3, 2, Rgba([13, 16, 23, 255]));
        let blank = refuse_blank(Shot { image: image.clone(), scale: 2.0 });
        assert_eq!(blank.map(|shot| shot.image), Err(BLANK), "a blank shot is refused");
        let empty = refuse_blank(Shot { image: RgbaImage::new(0, 0), scale: 1.0 });
        assert_eq!(empty.map(|shot| shot.image), Err(BLANK), "an empty shot is refused");
        image.put_pixel(2, 1, Rgba([13, 16, 23, 254]));
        assert!(!is_one_colour(&image), "one pixel differs, in alpha only");
        let drawn = refuse_blank(Shot { image: image.clone(), scale: 2.0 }).expect("drawn");
        assert_eq!(drawn.image, image, "a drawn shot passes unchanged");
        assert!(drawn.scale.total_cmp(&2.0).is_eq(), "with its scale factor");
    }

    // Goal: the fixed label renders at the window's size in device pixels, its logical size
    // times its scale factor as gpui rounds it, and its glyphs are drawn: the render is not one
    // colour, while the same window with an empty label is, so a text system that lays text out
    // but draws no glyphs fails here. It renders, so it is compiled off macOS only, and names
    // what it needs in full rather than through imports that macOS would not use.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_fixed_label_renders_at_the_window_size() {
        let renders = "the label renders; on Linux that needs a Vulkan driver (Mesa's lavapipe: \
                       mesa-vulkan-drivers and libvulkan1) and DejaVu Sans (fonts-dejavu-core)";
        let window = super::WINDOW;
        let labelled = super::render(super::Label::new(super::FIXED_LABEL), window).expect(renders);
        let logical =
            gpui::size(gpui::px(f32::from(window.width)), gpui::px(f32::from(window.height)));
        let device = logical.to_device_pixels(labelled.scale);
        let width = u32::try_from(device.width.0).expect("a width is not negative");
        let height = u32::try_from(device.height.0).expect("a height is not negative");
        assert_eq!(labelled.image.dimensions(), (width, height), "scale {}", labelled.scale);
        assert!(width >= u32::from(window.width), "a scale factor of at least one");
        let blank = super::render(super::Label::new(""), window).expect(renders);
        assert_eq!(blank.image.dimensions(), (width, height), "the same window");
        assert!(is_one_colour(&blank.image), "an empty label leaves the background alone");
        assert!(!is_one_colour(&labelled.image), "the label's glyphs are drawn");
    }
}
