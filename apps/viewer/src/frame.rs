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
    div().id("close").px_3().child("×").on_click(|_, window, _| window.remove_window())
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
    use gpui::{Decorations, Modifiers, TestAppContext, Tiling, VisualTestContext, point, px};

    use crate::app::State;
    use crate::window::open;

    // Goal: where the desktop draws no frame, the bar has a button at its right end that closes
    // the window, and the frame takes no room from the scene; where the desktop draws one, the
    // app adds no button. Method: click at the bar's right end, short of the corner that resizes,
    // in a window of gpui's test platform under each kind of decorations.
    #[test]
    fn the_app_draws_a_close_button_only_without_a_desktop_frame() {
        let client = Decorations::Client { tiling: Tiling::default() };
        for (decorations, open_after) in [(Decorations::Server, 1), (client, 0)] {
            let mut context = TestAppContext::single();
            let window = context.update(|app| open(&[], app)).expect("the window opens");
            context.simulate_window_decorations_change(window.into(), decorations);
            context.run_until_parked();
            let state = window.update(&mut context, |view, _, _| view.state());
            assert_eq!(state.expect("it is open"), State::initial(), "{decorations:?}");
            let mut clicked = VisualTestContext::from_window(window.into(), &context);
            clicked.simulate_click(point(px(620.0), px(14.0)), Modifiers::default());
            context.run_until_parked();
            assert_eq!(context.windows().len(), open_after, "{decorations:?}");
        }
    }
}
