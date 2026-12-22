//! The gpui view of the app: the view switcher's bar, and below it the scene of the state.

use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb,
};

use crate::app::{Action, BAR_HEIGHT, FONT_FAMILY, State, ViewKind};
use crate::paint::{self, Measurer};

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
}

impl Render for AppView {
    /// Draws the bar, with a tab for each view that switches to it when clicked and the current
    /// one on the scene's background; then the scene, or, in a window too small for it, why
    /// there is none.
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
            .child(bar)
            .child(content)
    }
}

/// The tests that render; on macOS only the main thread renders, so they are not compiled there.
#[cfg(all(test, not(target_os = "macos")))]
mod tests {
    use image::Rgba;

    use crate::app::{BAR_HEIGHT, State};
    use crate::headless::render_state;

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
