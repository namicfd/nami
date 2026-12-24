//! The window's frame, for a desktop that draws none: GNOME's Wayland compositor leaves it to the
//! app. It takes no room of its own: the switcher's bar moves the window and holds the button that
//! closes it, and strips over the window's edges resize it.

use gpui::{
    Decorations, Div, InteractiveElement as _, MouseButton, ParentElement as _, ResizeEdge,
    Stateful, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

/// The thickness of the strip over each edge that resizes the window, in logical pixels.
const EDGE: f32 = 6.0;

/// The side of the square over each corner that resizes the window, in logical pixels.
const CORNER: f32 = 12.0;

/// Every edge, the corners last, so that they lie over the strips.
const EDGES: [ResizeEdge; 8] = [
    ResizeEdge::Top,
    ResizeEdge::Right,
    ResizeEdge::Bottom,
    ResizeEdge::Left,
    ResizeEdge::TopLeft,
    ResizeEdge::TopRight,
    ResizeEdge::BottomLeft,
    ResizeEdge::BottomRight,
];

/// True if the app has to draw the frame of `window`, because the desktop does not.
pub(crate) fn is_needed(window: &Window) -> bool {
    match window.window_decorations() {
        Decorations::Server => false,
        Decorations::Client { .. } => true,
    }
}

/// The free part of the bar, which moves the window when dragged.
pub(crate) fn handle() -> Div {
    div()
        .flex_1()
        .h_full()
        .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
}

/// The button that closes the window, at the bar's right end.
pub(crate) fn close_button() -> Stateful<Div> {
    // #[gamma::skip(literal, reason = "an id only has to differ from the other elements' ids")]
    let name = "close";
    div().id(name).px_3().child("×").on_click(|_, window, _| window.remove_window())
}

/// The strips and squares that resize the window, to be drawn over all else.
pub(crate) fn edges() -> [Div; 8] {
    EDGES.map(|edge| {
        placed(edge).on_mouse_down(MouseButton::Left, move |_, window, app| {
            app.stop_propagation();
            window.start_window_resize(edge);
        })
    })
}

/// The strip or square over `edge`, with the cursor that says how it resizes the window.
fn placed(edge: ResizeEdge) -> Div {
    let strip = div().absolute().occlude();
    let square = div().absolute().occlude().size(px(CORNER));
    match edge {
        ResizeEdge::Top => strip.top_0().left_0().w_full().h(px(EDGE)).cursor_ns_resize(),
        ResizeEdge::Bottom => strip.bottom_0().left_0().w_full().h(px(EDGE)).cursor_ns_resize(),
        ResizeEdge::Left => strip.top_0().left_0().h_full().w(px(EDGE)).cursor_ew_resize(),
        ResizeEdge::Right => strip.top_0().right_0().h_full().w(px(EDGE)).cursor_ew_resize(),
        ResizeEdge::TopLeft => square.top_0().left_0().cursor_nwse_resize(),
        ResizeEdge::BottomRight => square.bottom_0().right_0().cursor_nwse_resize(),
        ResizeEdge::TopRight => square.top_0().right_0().cursor_nesw_resize(),
        ResizeEdge::BottomLeft => square.bottom_0().left_0().cursor_nesw_resize(),
    }
}

#[cfg(test)]
mod tests {
    use gpui::{
        Decorations, Modifiers, MouseButton, MouseDownEvent, Pixels, PlatformInput, TestAppContext,
        Tiling, VisualTestContext, WindowHandle, point, px, size,
    };
    use viewer_core::scene::{Font, MeasureText as _};

    use crate::app::{FONT_FAMILY, State, ViewKind};
    use crate::paint::Measurer;
    use crate::window::{AppView, open};

    // Goal: where the desktop draws no frame, the bar has a button at its right end that closes
    // the window; where the desktop draws one, the app adds no button. Method: click at the bar's
    // right end, short of the corner that resizes, in a window of gpui's test platform under each
    // kind of decorations. That platform records neither a move nor a resize, so those are not
    // tested.
    #[test]
    fn the_app_draws_a_close_button_only_without_a_desktop_frame() {
        let client = Decorations::Client { tiling: Tiling::default() };
        for (decorations, open_after) in [(Decorations::Server, 1), (client, 0)] {
            let context = TestAppContext::single();
            let window =
                context.update(|app| open(State::initial(), app)).expect("the window opens");
            context.simulate_window_decorations_change(window.into(), decorations);
            context.run_until_parked();
            let mut clicked = VisualTestContext::from_window(window.into(), &context);
            clicked.simulate_click(point(px(620.0), px(14.0)), Modifiers::default());
            context.run_until_parked();
            assert_eq!(context.windows().len(), open_after, "{decorations:?}");
        }
    }

    /// A window of gpui's test platform on the first state, 640 wide and `height` high, where the
    /// desktop draws no frame.
    fn unframed(height: f32) -> (WindowHandle<AppView>, VisualTestContext) {
        let context = TestAppContext::single();
        let window = context.update(|app| open(State::initial(), app)).expect("the window opens");
        context.simulate_window_resize(window.into(), size(px(640.0), px(height)));
        let client = Decorations::Client { tiling: Tiling::default() };
        context.simulate_window_decorations_change(window.into(), client);
        context.run_until_parked();
        (window, VisualTestContext::from_window(window.into(), &context))
    }

    // Goal: the strips that resize the window are 6 thick and the corners' squares 12 wide, and
    // what lies under them gets no click there, while just past them it does. Method: half a pixel
    // inside and outside each, click the first tab, which begins at the left edge, or the button
    // that closes the window, at its right end; for those at the bottom, in a window as high as
    // the bar.
    #[test]
    fn the_strips_and_corners_cover_what_lies_under_them() {
        for (height, left, top, reached) in [
            (480.0, 30.0, 5.5, false),
            (480.0, 30.0, 6.5, true),
            (480.0, 5.5, 20.0, false),
            (480.0, 6.5, 20.0, true),
            (28.0, 30.0, 22.5, false),
            (28.0, 30.0, 21.5, true),
            (480.0, 11.5, 9.0, false),
            (480.0, 12.5, 9.0, true),
            (28.0, 11.5, 19.0, false),
            (28.0, 12.5, 19.0, true),
        ] {
            let (window, mut clicked) = unframed(height);
            clicked.simulate_click(point(px(left), px(top)), Modifiers::default());
            let view = window.update(&mut clicked.cx, |view, _, _| view.state().view);
            let expected = if reached { ViewKind::Profile } else { ViewKind::Test };
            assert_eq!(view.expect("it is open"), expected, "{left}, {top} of {height}");
        }
        for (height, right, top, reached) in [
            (480.0, 5.5, 20.0, false),
            (480.0, 6.5, 20.0, true),
            (480.0, 11.5, 9.0, false),
            (480.0, 12.5, 9.0, true),
            (28.0, 11.5, 19.0, false),
            (28.0, 12.5, 19.0, true),
        ] {
            let (_, mut clicked) = unframed(height);
            clicked.simulate_click(point(px(640.0 - right), px(top)), Modifiers::default());
            clicked.run_until_parked();
            let closed = clicked.windows().is_empty();
            assert_eq!(closed, reached, "{right} from the right, {top} of {height}");
        }
    }

    // Goal: the button that closes the window shows its sign, so it is as wide as the sign and a
    // padding of 12 on both sides. Method: press half a pixel inside its left end, and let go
    // there, which closes the window, or half a pixel outside it, which does not. A press outside
    // would move the window, which gpui's test platform panics on.
    #[test]
    fn the_close_button_is_as_wide_as_its_sign() {
        for (beyond, open_after) in [(-0.5, 0), (0.5, 1)] {
            let (_, mut clicked) = unframed(480.0);
            let system = clicked.update(|window, _| window.text_system().clone());
            let font = Font { family: FONT_FAMILY.to_owned(), size: 14.0 };
            // gpui makes a text a whole number of pixels wide.
            let sign = Pixels::from(Measurer::new(system).width("×", &font)).ceil();
            let end = px(640.0) - px(24.0) - sign;
            let place = |left| point(left, px(20.0));
            let none = Modifiers::default();
            clicked.simulate_mouse_down(place(end + px(0.5)), MouseButton::Left, none);
            clicked.simulate_mouse_up(place(end - px(beyond)), MouseButton::Left, none);
            clicked.run_until_parked();
            assert_eq!(clicked.windows().len(), open_after, "released {beyond} outside its end");
        }
    }

    // Goal: a press on a strip that resizes the window reaches no listener after the strip's.
    // Method: press on the top strip, and in the scene, which has no listener, and read whether
    // gpui says that the event goes on.
    #[test]
    fn a_press_on_a_strip_goes_no_further() {
        let (_, mut pressed) = unframed(480.0);
        for (top, goes_on) in [(3.0, false), (300.0, true)] {
            let press = PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: point(px(320.0), px(top)),
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            });
            let result = pressed.update(|window, app| window.dispatch_event(press, app));
            assert_eq!(result.propagate, goes_on, "a press {top} below the top");
        }
    }
}
