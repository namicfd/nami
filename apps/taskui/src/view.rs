//! The gpui view of a board: it draws the elements of a [`Scene`] and applies the input's actions.
//!
//! It hands the mouse's and the keyboard's input to [`input`], which says what it means. A live
//! view also reads its board again, every [`PERIOD`] and for a key.

use std::future::{self, Future as _};
use std::pin::Pin;
use std::task::{self, Poll, ready};

use anyhow::Result;
use gpui::{
    AppContext as _, AsyncApp, Context, Div, FocusHandle, Hsla, InteractiveElement as _,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement as _, PathBuilder, PinchEvent, Pixels, Render, ScrollEvent, Styled as _, Task,
    WeakEntity, Window, WindowAppearance, canvas, div, point, px, rgb, size,
};
use task_model::State;

use crate::app::{self, Action, Point, Theme, View, WINDOW};
use crate::board::{Board, FULL_SIZE};
use crate::chart::Chart;
use crate::details::{Line, Style};
use crate::headless::WindowSize;
use crate::input::{self, Pointer, Shown, TURNS_PER_PINCH, TURNS_PER_PIXEL};
use crate::live::{PERIOD, Source};
use crate::model;
use crate::scene::{Area, Details, Element, Emphasis, Highlights, Kind, Scene, Spot};

/// A card's background colour in the dark theme.
const CARD: u32 = 0x001F_2430;

/// The colour of the text on a state's colour, in both themes.
const ON_STATE: u32 = 0x00FF_FFFF;

/// The size of a heading's text, in logical pixels at full size.
const HEADING_TEXT: f32 = 16.0;

/// The size of a card's task ID, in logical pixels at full size.
const LABEL_TEXT: f32 = 14.0;

/// The size of the text for a card's state, in logical pixels at full size.
const NOTE_TEXT: f32 = 12.0;

/// The space at the left and right of a card's text, in logical pixels at full size.
const PADDING: f32 = 8.0;

/// The radius of a card's corners, in logical pixels at full size.
const CORNER: f32 = 6.0;

/// The width of a card's coloured edge, in logical pixels at full size.
const EDGE: f32 = 4.0;

/// The width of the line of a dependency, in logical pixels at full size.
const LINE: f32 = 1.5;

/// The least width of that line, in logical pixels, so that it stays visible in a small board.
const LINE_MIN: f32 = 0.75;

/// The radius of that line's turns, in logical pixels at full size.
const TURN: f32 = 3.0;

/// How much of a dimmed card or edge is left: enough to find it, too little to distract.
const DIMMED: f32 = 0.3;

/// The colour of the dot on a changed task's card, in both themes: no state's.
const CHANGED: u32 = 0x00E0_4F9E;

/// The width and height of that dot, in logical pixels at full size.
const DOT: f32 = 10.0;

/// The space around the details, in logical pixels.
const DETAILS_PADDING: f32 = 16.0;

/// The height of a wheel's line, in logical pixels, for a wheel that turns by lines.
const WHEEL_LINE: f32 = 20.0;

/// The colours of a theme. The states' are [`state_colour`]'s, in both.
#[derive(Debug, Clone, Copy)]
struct Palette {
    /// The window's background.
    background: u32,
    /// A card's background.
    card: u32,
    /// The selected card's background.
    selected: u32,
    /// A heading, a card's task ID, the name and text in the details, and the status line's text.
    label: u32,
    /// A card's state word, and the title and headings in the details.
    note: u32,
    /// The line of a dependency, the line below a heading, the left border of the details and the
    /// upper one of the status line.
    line: u32,
    /// The line of a highlighted dependency: a step of the critical path, or one between two tasks
    /// of the selected task's chain or that a search finds.
    chain: u32,
    /// The background of the details and of the status line.
    panel: u32,
}

/// The colours of the dark theme.
const DARK: Palette = Palette {
    background: 0x000D_1017,
    card: CARD,
    selected: 0x003B_4660,
    label: 0x00F7_FAFC,
    note: 0x00A0_AEC0,
    line: 0x0046_5064,
    chain: 0x00A9_BCDC,
    panel: 0x0015_1A23,
};

/// The colours of the light theme.
const LIGHT: Palette = Palette {
    background: 0x00EC_EFF4,
    card: 0x00FF_FFFF,
    selected: 0x00CF_DEF5,
    label: 0x001A_202C,
    note: 0x0056_6275,
    line: 0x00B0_BAC9,
    chain: 0x0043_5F8C,
    panel: 0x00F8_FAFC,
};

/// What the window says when a refresh is due while the one before it still reads.
const STILL_READING: &str = "the one before it is still reading";

/// The gpui view of one scene, or of a state that the mouse, the keyboard and refreshes change.
#[derive(Debug)]
pub struct BoardView {
    /// The scene it draws.
    scene: Scene,
    /// The state that the scene shows, and that the mouse, the keyboard and refreshes change;
    /// `None` for a scene that takes no input.
    state: Option<app::State>,
    /// The mouse.
    pointer: Pointer,
    /// The keyboard's focus, which a view that takes input asks for when it is first drawn.
    keyboard: Option<FocusHandle>,
    /// Where a refresh reads the board; `None` for a view that never refreshes.
    source: Option<Source>,
    /// True while a refresh reads, so that a second one does not start.
    reading: bool,
}

impl BoardView {
    /// A view that draws every card of `board`, with the pan, zoom and theme that the app starts
    /// with, for a window of [`WINDOW`]'s size.
    #[must_use]
    pub fn new(board: Board) -> Self {
        let chart = Chart::of_columns(board);
        Self::showing(Scene::new(&chart, &View::initial(), Highlights::default(), WINDOW))
    }

    /// A view that draws `scene`.
    #[must_use]
    pub fn showing(scene: Scene) -> Self {
        let pointer = Pointer::idle();
        Self { scene, state: None, pointer, keyboard: None, source: None, reading: false }
    }

    /// A view that draws `state` in its window, whatever its size, and that the mouse and the
    /// keyboard change. It has nothing to refresh from.
    #[must_use]
    pub fn interactive(state: app::State) -> Self {
        let scene = state.scene(WINDOW);
        Self { state: Some(state), ..Self::showing(scene) }
    }

    /// An interactive view of `state` that reads its board from `source` again every [`PERIOD`], as
    /// long as its window is open, and for a key.
    #[must_use]
    pub fn live(state: app::State, source: Source, context: &Context<'_, Self>) -> Self {
        // The app waits through futures: gpui calls these plain functions whenever there may be
        // news, and each runs to its end every time.
        let ticking = context.spawn(|view: WeakEntity<Self>, app: &mut AsyncApp| {
            let mut updates = app.clone();
            let mut timer = updates.background_executor().timer(PERIOD);
            future::poll_fn(move |waiting| tick(&view, &mut updates, &mut timer, waiting))
        });
        ticking.detach();
        Self { source: Some(source), ..Self::interactive(state) }
    }

    /// The state that the input and the refreshes have led to; `None` for a scene that takes no
    /// input.
    #[must_use]
    pub fn state(&self) -> Option<&app::State> {
        self.state.as_ref()
    }

    /// Draws `scene` from the next frame on.
    pub fn show(&mut self, scene: Scene, context: &mut Context<'_, Self>) {
        self.scene = scene;
        context.notify();
    }

    /// Draws the state in the colours that the desktop asks for.
    pub fn follow(&mut self, appearance: WindowAppearance, context: &mut Context<'_, Self>) {
        let theme = match appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Theme::Dark,
            WindowAppearance::Light | WindowAppearance::VibrantLight => Theme::Light,
        };
        self.act(Some(&Action::SetTheme(theme)), context);
    }

    /// Starts to read the board again, if there is something to read it from. The window goes on
    /// meanwhile: git asks the remote, which takes a while. While an earlier refresh still reads,
    /// none starts, and the window says so: git has no time limit, so a stalled one would
    /// otherwise leave an old board that looks live.
    fn refresh(&mut self, context: &mut Context<'_, Self>) {
        let Some(source) = self.source.clone() else { return };
        if self.reading {
            let waiting = |state: &app::State| state.not_refreshed(STILL_READING.to_owned());
            self.state = self.state.as_ref().map(waiting);
            context.notify();
            return;
        }
        self.reading = true;
        let read = context.background_spawn(future::poll_fn(move |_| Poll::Ready(source.read())));
        context.spawn(Self::receiving(read)).detach();
    }

    /// What waits for `read` and then has the view draw what it found.
    fn receiving(
        mut read: Task<Result<model::Board>>,
    ) -> impl AsyncFnOnce(WeakEntity<Self>, &mut AsyncApp) + 'static {
        |view: WeakEntity<Self>, app: &mut AsyncApp| {
            let mut updates = app.clone();
            future::poll_fn(move |waiting| {
                let found = ready!(Pin::new(&mut read).poll(waiting));
                // Without a window, nobody waits for the board.
                let shown = view.update(&mut updates, |board, own| board.receive(found, own));
                shown.unwrap_or(());
                Poll::Ready(())
            })
        }
    }

    /// Draws the board that a refresh `found`, or why it found none.
    fn receive(&mut self, found: Result<model::Board>, context: &mut Context<'_, Self>) {
        assert!(self.reading, "a refresh was reading");
        self.reading = false;
        if let Some(state) = &self.state {
            let next = found.and_then(|board| state.refreshed(board));
            let failed = |error: anyhow::Error| state.not_refreshed(format!("{error:#}"));
            self.state = Some(next.unwrap_or_else(failed));
            context.notify();
        }
    }

    /// Does `action`, if there is one, and draws the state after it. The mouse can lead out of the
    /// pan's range, and a key past a search's longest text or to more cards than a chart holds,
    /// which the state refuses: it then stays as it is.
    fn act(&mut self, action: Option<&Action>, context: &mut Context<'_, Self>) {
        if action == Some(&Action::Refresh) {
            self.refresh(context);
            return;
        }
        let after = self.state.as_ref().zip(action).map(|(state, wanted)| state.after(wanted));
        if let Some(Ok(state)) = after {
            self.state = Some(state);
            context.notify();
        }
    }

    /// Turns the wheel, or what a pinch makes of it, by `turn` with the cursor at `place`.
    fn turn(&mut self, turn: i32, place: Point, context: &mut Context<'_, Self>) {
        let Some(state) = &self.state else { return };
        let action = self.pointer.turn(turn, place, Shown { state, scene: &self.scene });
        self.act(action.as_ref(), context);
    }

    /// The keyboard's focus, which it asks `window` for the first time.
    fn focused(&mut self, window: &mut Window, context: &mut Context<'_, Self>) -> FocusHandle {
        if let Some(handle) = &self.keyboard {
            return handle.clone();
        }
        let handle = context.focus_handle();
        window.focus(&handle, context);
        self.keyboard = Some(handle.clone());
        handle
    }

    /// Does what the key of `event` means. One with control or the platform's key held means
    /// nothing, nor does one with alt that types nothing.
    fn press_key(&mut self, event: &KeyDownEvent, context: &mut Context<'_, Self>) {
        let stroke = &event.keystroke;
        let held = stroke.modifiers;
        if held.control || held.platform || (held.alt && stroke.key_char.is_none()) {
            return;
        }
        let view = self.state.as_ref().map(app::State::view);
        let action =
            view.and_then(|shown| input::key(&stroke.key, stroke.key_char.as_deref(), shown));
        self.act(action.as_ref(), context);
    }

    /// `root`, which covers the window, with the mouse's input.
    fn listening(root: Div, context: &Context<'_, Self>) -> Div {
        root.on_mouse_down(
            MouseButton::Left,
            context.listener(|view, event: &MouseDownEvent, _, _| {
                view.pointer.press(place(event.position), &view.scene);
            }),
        )
        .on_mouse_move(context.listener(|view, event: &MouseMoveEvent, _, view_context| {
            if event.dragging() {
                let action = view.pointer.drag(place(event.position));
                view.act(action.as_ref(), view_context);
            } else {
                view.pointer.lift();
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            context.listener(|view, event: &MouseUpEvent, _, view_context| {
                let action = view.pointer.release(place(event.position), &view.scene);
                view.act(action.as_ref(), view_context);
            }),
        )
        .on_scroll(context.listener(|view, event: &ScrollEvent, _, view_context| {
            let turned = event.delta.pixel_delta(px(WHEEL_LINE)).y;
            let units = whole(turned, f32::from(TURNS_PER_PIXEL));
            view.turn(units, place(event.position), view_context);
        }))
        .on_pinch(context.listener(|view, event: &PinchEvent, _, view_context| {
            let units = whole(px(event.delta), f32::from(TURNS_PER_PINCH));
            view.turn(units, place(event.position), view_context);
        }))
    }
}

impl Render for BoardView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(state) = &self.state {
            self.scene = state.scene(content_size(window));
        }
        let zoom = f32::from(self.scene.zoom) / f32::from(FULL_SIZE);
        assert!(zoom > 0.0, "a zoom is positive, not {zoom}");
        let palette = match self.scene.theme {
            Theme::Dark => DARK,
            Theme::Light => LIGHT,
        };
        let pen = Pen { palette, zoom };
        let rulings = self.scene.rulings.iter().map(|area| placed(*area).bg(rgb(palette.line)));
        let elements = self.scene.elements.iter().filter_map(|element| pen.drawn(element));
        let root = div().relative().size_full().overflow_hidden().bg(rgb(palette.background));
        let drawn = Self::listening(root, cx)
            .child(pen.lines(&self.scene.elements))
            .children(rulings)
            .children(elements);
        if self.state.is_none() {
            return drawn;
        }
        let pressed = cx.listener(|view, event: &KeyDownEvent, _, view_context| {
            view.press_key(event, view_context);
        });
        drawn.track_focus(&self.focused(window, cx)).on_key_down(pressed)
    }
}

/// Refreshes `view` and starts `timer` again if it is over. It is ready, and called no more, once
/// the view's window is closed; else `waiting` is called when the timer is over.
fn tick(
    view: &WeakEntity<BoardView>,
    app: &mut AsyncApp,
    timer: &mut Task<()>,
    waiting: &mut task::Context<'_>,
) -> Poll<()> {
    ready!(Pin::new(&mut *timer).poll(waiting));
    if view.update(app, BoardView::refresh).is_err() {
        return Poll::Ready(());
    }
    *timer = app.background_executor().timer(PERIOD);
    // The new timer knows whom to call only once it was asked.
    waiting.waker().wake_by_ref();
    Poll::Pending
}

/// The size of the content of `window`, in whole logical pixels.
fn content_size(window: &Window) -> WindowSize {
    let viewport = window.viewport_size();
    let side = |length: Pixels| u16::try_from(whole(length, 1.0)).expect("a window's side");
    WindowSize { width: side(viewport.width), height: side(viewport.height) }
}

/// `position` as the state has it.
fn place(position: gpui::Point<Pixels>) -> Point {
    // Rounded down, so that a place in a pixel is that pixel.
    Point { left: whole(position.x.floor(), 1.0), top: whole(position.y.floor(), 1.0) }
}

/// `length` times `factor`, rounded to a whole number.
fn whole(length: Pixels, factor: f32) -> i32 {
    assert!(factor > 0.0, "a length is scaled by a positive factor, not {factor}");
    size(length, length).to_device_pixels(factor).width.0
}

/// What the elements of one scene are drawn with.
#[derive(Debug, Clone, Copy)]
struct Pen {
    /// The colours.
    palette: Palette,
    /// The zoom, 1 being full size.
    zoom: f32,
}

/// A level or upright part of an edge, between two of its corners.
#[derive(Debug, Clone, Copy)]
struct Stretch {
    /// The corner whose turn is drawn.
    corner: Spot,
    /// The other end.
    other: Spot,
}

impl Pen {
    /// `element` with its text; `None` for an edge, which [`Pen::lines`] draws.
    fn drawn(self, element: &Element) -> Option<Div> {
        let Self { palette, zoom } = self;
        let place = placed(element.area);
        let text = element.text.clone();
        Some(match &element.kind {
            Kind::Edge { .. } => return None,
            Kind::Lane => place
                .truncate()
                .text_size(px(HEADING_TEXT * zoom))
                .text_color(rgb(palette.label))
                .child(text),
            Kind::Card { state, selected, changed, emphasis } => place
                .flex()
                .flex_col()
                .px(px(PADDING * zoom))
                .rounded(px(CORNER * zoom))
                .bg(rgb(if *selected { palette.selected } else { palette.card }))
                .border_l(px(EDGE * zoom))
                .border_color(rgb(state_colour(state)))
                .opacity(if *emphasis == Emphasis::Dimmed { DIMMED } else { 1.0 })
                .child(line(LABEL_TEXT * zoom, palette.label).child(element.identifier.clone()))
                .child(line(NOTE_TEXT * zoom, palette.note).child(text))
                .children(changed.then(|| self.dot())),
            Kind::Status => place
                .px(px(PADDING))
                .flex()
                .items_center()
                .bg(rgb(palette.panel))
                .border_t_1()
                .border_color(rgb(palette.line))
                .child(line(NOTE_TEXT, palette.label).child(text)),
            Kind::Details(details) => self.panel(place, details),
        })
    }

    /// The dot in the upper right corner of a changed task's card.
    fn dot(self) -> Div {
        let length = px(DOT * self.zoom);
        let away = px(PADDING * self.zoom);
        div().absolute().top(away).right(away).size(length).rounded_full().bg(rgb(CHANGED))
    }

    /// `place` as the panel that shows `details`. The zoom does not change it.
    fn panel(self, place: Div, details: &Details) -> Div {
        let Palette { label, note, .. } = self.palette;
        let lines = details.lines.iter().map(|Line { style, text }| {
            let row = div().w_full();
            let styled = match style {
                Style::Name => row.text_size(px(HEADING_TEXT)).text_color(rgb(label)),
                Style::Title => row.text_size(px(LABEL_TEXT)).text_color(rgb(note)),
                Style::State => row
                    .px(px(PADDING))
                    .rounded(px(CORNER))
                    .bg(rgb(state_colour(&details.state)))
                    .text_size(px(NOTE_TEXT))
                    .text_color(rgb(ON_STATE)),
                Style::Heading => {
                    row.pt(px(PADDING)).text_size(px(NOTE_TEXT)).text_color(rgb(note))
                }
                Style::Text => row.text_size(px(NOTE_TEXT)).text_color(rgb(label)),
            };
            styled.flex_none().child(text.clone())
        });
        place
            .flex()
            .flex_col()
            .gap(px(PADDING / 2.0))
            .p(px(DETAILS_PADDING))
            .overflow_hidden()
            .bg(rgb(self.palette.panel))
            .border_l_1()
            .border_color(rgb(self.palette.line))
            .children(lines)
    }

    /// The lines of the edges among `elements`, in their order, over the whole window.
    fn lines(self, elements: &[Element]) -> impl IntoElement + use<> {
        let edges: Vec<(Vec<Spot>, Emphasis)> = elements
            .iter()
            .filter_map(|element| match &element.kind {
                Kind::Edge { route, emphasis } => Some((route.clone(), *emphasis)),
                Kind::Lane | Kind::Card { .. } | Kind::Status | Kind::Details(_) => None,
            })
            .collect();
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                for (route, emphasis) in edges {
                    let (colour, opacity) = match emphasis {
                        Emphasis::Plain => (self.palette.line, 1.0),
                        Emphasis::Chained => (self.palette.chain, 1.0),
                        Emphasis::Dimmed => (self.palette.line, DIMMED),
                    };
                    let path = self.path(&route).build().expect("a line of finite points");
                    window.paint_path(path, Hsla::from(rgb(colour)).opacity(opacity));
                }
            },
        )
        .absolute()
        .size_full()
    }

    /// The line through `route`, whose stretches are level or upright, with round turns.
    fn path(self, route: &[Spot]) -> PathBuilder {
        let [first, .., last] = route else { unreachable!("a line has two ends: {route:?}") };
        let end = |spot: Spot| point(px(f32::from(spot.left)), px(f32::from(spot.top)));
        let width = if LINE * self.zoom < LINE_MIN { LINE_MIN } else { LINE * self.zoom };
        let mut path = PathBuilder::stroke(px(width));
        path.move_to(end(*first));
        for [before, corner, after] in route.array_windows() {
            path.line_to(self.towards(Stretch { corner: *corner, other: *before }));
            path.curve_to(self.towards(Stretch { corner: *corner, other: *after }), end(*corner));
        }
        path.line_to(end(*last));
        path
    }

    /// The point where the turn at the stretch's `corner` meets the stretch: a turn takes at most
    /// half of a stretch, so that two never overlap.
    fn towards(self, stretch: Stretch) -> gpui::Point<Pixels> {
        let Stretch { corner, other } = stretch;
        let reach = TURN * self.zoom;
        assert!(reach > 0.0, "a turn is round");
        let part = |from: i16, into: i16| {
            let half = (f32::from(into) - f32::from(from)) / 2.0;
            let step = if half.abs() < reach { half } else { reach.copysign(half) };
            px(f32::from(from) + step)
        };
        point(part(corner.left, other.left), part(corner.top, other.top))
    }
}

/// An empty line for text of `size` logical pixels in `colour`, which is cut where it is too long.
fn line(size: f32, colour: u32) -> Div {
    div().truncate().text_size(px(size)).text_color(rgb(colour))
}

/// A `div` at `area`, positioned from the window's top left corner.
fn placed(area: Area) -> Div {
    assert!(area.width > 0, "an element is not empty: {area:?}");
    assert!(area.height > 0, "an element is not empty: {area:?}");
    div()
        .absolute()
        .left(px(f32::from(area.left)))
        .top(px(f32::from(area.top)))
        .w(px(f32::from(area.width)))
        .h(px(f32::from(area.height)))
}

/// The colour of a card's edge for `state`.
fn state_colour(state: &State) -> u32 {
    match state {
        State::Done => 0x002F_7D4F,
        State::Claimed(_) => 0x00B7_791F,
        State::Ready => 0x002B_6CB0,
        State::Blocked(_) => 0x004A_5568,
    }
}

/// The tests that do not render, so that they run on macOS too.
#[cfg(test)]
mod colours {
    use task_model::State;

    use super::{CARD, state_colour};
    use crate::board;

    // Goal: each state has its own edge colour, and none is the card's background, so that a
    // card shows its state. Method: read the colour of each card of the fixed board, which has
    // a card in every state, without rendering.
    #[test]
    fn each_state_has_its_colour() {
        let mut edges = Vec::new();
        for card in board::fixed().lanes.iter().flat_map(|lane| &lane.cards) {
            let edge = match card.state {
                State::Done => 0x002F_7D4F,
                State::Claimed(_) => 0x00B7_791F,
                State::Ready => 0x002B_6CB0,
                State::Blocked(_) => 0x004A_5568,
            };
            assert_eq!(state_colour(&card.state), edge, "{}'s edge", card.task);
            assert_ne!(edge, CARD, "{}'s edge is not the card's background", card.task);
            edges.push(edge);
        }
        edges.sort_unstable();
        edges.dedup();
        assert_eq!(edges.len(), 4, "four states, four edge colours");
    }
}

/// The tests that render; on macOS only the main thread renders, so they are not compiled there.
#[cfg(all(test, not(target_os = "macos")))]
mod tests {
    use std::path::PathBuf;
    use std::{env, fs, process};

    use gpui::{
        AppContext as _, Bounds, HeadlessAppContext, InputEvent as _, KeyDownEvent, Keystroke,
        WindowHandle, point, px, size,
    };
    use image::Rgba;

    use super::{BoardView, CARD, STILL_READING};
    use crate::app::{self, Scope, testing};
    use crate::board::{self, Board, CardPlace, Rect};
    use crate::headless::{SceneWindow, Shot, WINDOW, headless_app, render};
    use crate::live::{PERIOD, Source};
    use crate::model;
    use crate::scene::Area;

    /// A point of the window, in whole logical pixels from its top left corner.
    #[derive(Debug, Clone, Copy)]
    struct Pixel {
        /// The distance from the window's left edge.
        left: u16,
        /// The distance from the window's top edge.
        top: u16,
    }

    /// The colour, as `0x00RRGGBB`, of the device pixel at the logical point `pixel`.
    fn colour_at(shot: &Shot, pixel: Pixel) -> u32 {
        let Pixel { left, top } = pixel;
        let origin = point(px(f32::from(left)), px(f32::from(top)));
        let device = Bounds::new(origin, size(px(1.0), px(1.0))).to_device_pixels(shot.scale);
        let column = u32::try_from(device.origin.x.0).expect("a point right of the window's edge");
        let row = u32::try_from(device.origin.y.0).expect("a point below the window's edge");
        assert!(column < shot.image.width(), "({left}, {top}) is inside the window");
        assert!(row < shot.image.height(), "({left}, {top}) is inside the window");
        let Rgba([red, green, blue, alpha]) = *shot.image.get_pixel(column, row);
        assert_eq!(alpha, u8::MAX, "the window is opaque at ({left}, {top})");
        u32::from_be_bytes([0, red, green, blue])
    }

    // Goal: the board is drawn in its colours: the window's background outside the cards, each
    // card's background inside it, and its left edge in its state's colour, four states in four
    // colours. Method: render the fixed board, which has a card in every state, and read pixels
    // away from the text and the rounded corners: one in the 4-pixel edge, one near the right.
    #[test]
    fn cards_are_drawn_in_their_colours() {
        let fixed = board::fixed();
        let shot = render(&fixed, WINDOW).expect("the board renders (see headless.rs's tests)");
        assert_eq!(
            colour_at(&shot, Pixel { left: 2, top: 2 }),
            0x000D_1017,
            "the window's background"
        );
        let mut edges = Vec::new();
        for (lane, index) in fixed.lanes.iter().zip(0_u16..) {
            for (card, row) in lane.cards.iter().zip(0_u16..) {
                let state = board::state_name(&card.state);
                let edge = match state {
                    "done" => 0x002F_7D4F,
                    "claimed" => 0x00B7_791F,
                    "ready" => 0x002B_6CB0,
                    "blocked" => 0x004A_5568,
                    other => unreachable!("a card's state is one of four, not {other}"),
                };
                let rect = Board::card(CardPlace { lane: index, row });
                assert_eq!(rect.height, 48, "a card is 48 pixels high");
                let middle = rect.top + 24;
                assert_eq!(
                    colour_at(&shot, Pixel { left: rect.left + 1, top: middle }),
                    edge,
                    "a {state} card's edge"
                );
                let inside =
                    colour_at(&shot, Pixel { left: rect.left + rect.width - 16, top: middle });
                assert_eq!(inside, 0x001F_2430, "a {state} card's background");
                edges.push(edge);
            }
        }
        edges.sort_unstable();
        edges.dedup();
        assert_eq!(edges.len(), 4, "four states, four edge colours");
    }

    // Goal: each card covers exactly its place: its first and last column and row are the
    // card's, and the pixels just outside them the window's background. Method: read the left
    // and right sides halfway down, and the top and bottom 16 pixels left of the right side,
    // away from the rounded corners and the text.
    #[test]
    fn cards_sit_exactly_in_their_places() {
        let fixed = board::fixed();
        let shot = render(&fixed, WINDOW).expect("the board renders (see headless.rs's tests)");
        let (card, background) = (0x001F_2430, 0x000D_1017);
        for (lane, index) in fixed.lanes.iter().zip(0_u16..) {
            for (_, row) in lane.cards.iter().zip(0_u16..) {
                let rect = Board::card(CardPlace { lane: index, row });
                let (right, bottom) = (rect.left + rect.width, rect.top + rect.height);
                let (column, middle) = (right - 16, rect.top + 24);
                assert_ne!(
                    colour_at(&shot, Pixel { left: rect.left, top: middle }),
                    background,
                    "{rect:?}: left"
                );
                assert_eq!(
                    colour_at(&shot, Pixel { left: rect.left - 1, top: middle }),
                    background,
                    "{rect:?}"
                );
                assert_eq!(
                    colour_at(&shot, Pixel { left: right - 1, top: middle }),
                    card,
                    "{rect:?}: right"
                );
                assert_eq!(
                    colour_at(&shot, Pixel { left: right, top: middle }),
                    background,
                    "{rect:?}: right"
                );
                assert_eq!(
                    colour_at(&shot, Pixel { left: column, top: rect.top }),
                    card,
                    "{rect:?}: top"
                );
                assert_eq!(
                    colour_at(&shot, Pixel { left: column, top: rect.top - 1 }),
                    background,
                    "{rect:?}: top"
                );
                assert_eq!(
                    colour_at(&shot, Pixel { left: column, top: bottom - 1 }),
                    card,
                    "{rect:?}: bottom"
                );
                assert_eq!(
                    colour_at(&shot, Pixel { left: column, top: bottom }),
                    background,
                    "{rect:?}: bottom"
                );
            }
        }
    }

    /// How many pixels inside `rect` have the colour `colour`.
    fn pixels_of(shot: &Shot, rect: Rect, colour: u32) -> usize {
        assert!(rect.width > 0, "an area is not empty: {rect:?}");
        assert!(rect.height > 0, "an area is not empty: {rect:?}");
        let rows = rect.top..rect.top + rect.height;
        rows.flat_map(|top| (rect.left..rect.left + rect.width).map(move |left| (left, top)))
            .filter(|&(left, top)| colour_at(shot, Pixel { left, top }) == colour)
            .count()
    }

    // Goal: the text is drawn in its colours: each heading and task ID in the label colour, and
    // each state word in the note colour. Method: a glyph's solid pixels have the text's colour
    // exactly, so each heading's area holds pixels of the label colour, and each card's top half
    // pixels of the label colour, for its task ID, and its bottom half of the note colour, for
    // its state word below, so that swapped colours fail too.
    #[test]
    fn labels_are_drawn_in_their_colours() {
        let fixed = board::fixed();
        let shot = render(&fixed, WINDOW).expect("the board renders (see headless.rs's tests)");
        let (label, note) = (0x00F7_FAFC, 0x00A0_AEC0);
        for (lane, index) in fixed.lanes.iter().zip(0_u16..) {
            let heading = Board::heading(index);
            assert!(pixels_of(&shot, heading, label) > 0, "{}'s heading", lane.plan);
            for (card, row) in lane.cards.iter().zip(0_u16..) {
                let area = Board::card(CardPlace { lane: index, row });
                assert_eq!(area.height, 48, "a card is 48 pixels high");
                let top = Rect { height: 24, ..area };
                let bottom = Rect { top: area.top + 24, height: 24, ..area };
                assert!(pixels_of(&shot, top, label) > 0, "{}'s task ID", card.task);
                assert!(pixels_of(&shot, bottom, note) > 0, "{}'s state word", card.task);
            }
        }
    }

    /// The distances from the left side of `rect` to the first column with text and to the end of
    /// the last one. Text is what has more blue than halfway: the dark theme's text has, and its
    /// backgrounds and a done card's edge have not.
    fn text_columns(shot: &Shot, rect: Rect) -> (u16, u16) {
        let blue = |left: u16, top: u16| colour_at(shot, Pixel { left, top }).to_be_bytes()[3];
        let inked = |column: &u16| {
            (rect.top..rect.top + rect.height).any(|top| blue(rect.left + column, top) >= 0x80)
        };
        let first = (0..rect.width).find(inked).expect("the area has text");
        let last = (0..rect.width).rev().find(inked).expect("the area has text");
        (first, last + 1)
    }

    /// The lengths, in logical pixels, that the zoom scales in the lane `alpha` and its card
    /// `a-done` at `percent`: the widths of the heading, the task ID and the state word, the place
    /// where the task ID begins, the width of the card's edge and the reach of its round corner.
    fn drawn_lengths(percent: u16) -> [(&'static str, u16); 6] {
        let window = app::WINDOW;
        let zoomed = testing::state().after(&app::Action::Zoom(percent)).expect("a zoom");
        let scene = zoomed.scene(window);
        let area = |name: &str| {
            let element = scene.elements.iter().find(|element| element.identifier == name);
            let Area { left, top, width, height } = element.expect("it is shown").area;
            let distance = |side: i16| u16::try_from(side).expect("it begins in the window");
            Rect { left: distance(left), top: distance(top), width, height }
        };
        let (heading, card) = (area("alpha"), area("a-done"));
        let mut opened = SceneWindow::open(scene, window).expect("it opens (see headless.rs)");
        let shot = opened.shot().expect("the board renders (see headless.rs's tests)");
        let half = card.height.div_euclid(2);
        let columns = |from: Rect| text_columns(&shot, from);
        let width = |(first, end): (u16, u16)| end - first;
        let label = columns(Rect { height: half, ..card });
        let note = columns(Rect { top: card.top + half, height: half, ..card });
        let right = card.left + card.width - 1;
        let edge = (0..card.width).find(|column| {
            colour_at(&shot, Pixel { left: card.left + column, top: card.top + half })
                != 0x002F_7D4F
        });
        let corner = (0..card.width)
            .find(|column| colour_at(&shot, Pixel { left: right - column, top: card.top }) == CARD);
        [
            ("the heading's width", width(columns(heading))),
            ("the task ID's width", width(label)),
            ("the state word's width", width(note)),
            ("the task ID's start", label.0),
            ("the edge's width", edge.expect("the edge ends")),
            ("the corner's reach", corner.expect("the corner ends")),
        ]
    }

    // Goal: the zoom scales a heading's text and a card's texts, padding, edge and round corners,
    // as it does their places. Method: measure each in the picture at full and at double size: the
    // second length is twice the first, give or take two pixels for the glyphs' rounding and the
    // smoothing. The shortest, the edge, is four pixels at full size, so one that does not grow is
    // farther off than that.
    #[test]
    fn the_zoom_scales_what_is_drawn() {
        let (full, double) = (drawn_lengths(100), drawn_lengths(200));
        assert_eq!(full[4].1, 4, "the edge at full size");
        for ((name, small), (_, large)) in full.into_iter().zip(double) {
            assert!(small >= 4, "{name} is long enough to tell, not {small}");
            assert!(large.abs_diff(2 * small) <= 2, "{name}: {small}, then {large}");
        }
    }

    /// A headless window of a live view of a board in a file that this writes for the test `name`,
    /// and that file.
    fn live(name: &str) -> (HeadlessAppContext, WindowHandle<BoardView>, PathBuf) {
        let start = testing::state();
        let file = env::temp_dir().join(format!("taskui-live-{name}-{}.json", process::id()));
        fs::write(&file, model::to_json(start.board())).expect("the board is written");
        let mut headless = headless_app();
        let bounds = size(px(1280.0), px(800.0));
        let source = Source::File(file.clone());
        let opened = headless.open_window(bounds, |_, app| {
            app.new(|context| BoardView::live(start, source, context))
        });
        let handle = opened.expect("it opens (see headless.rs's tests)");
        headless.run_until_parked();
        (headless, handle, file)
    }

    /// The view of the state that `window` shows, once everything that can run has.
    fn shown(headless: &mut HeadlessAppContext, window: WindowHandle<BoardView>) -> app::View {
        headless.run_until_parked();
        let state = window.update(headless, |view, _, _| view.state().cloned());
        state.expect("the window is open").expect("a state").view().clone()
    }

    /// Presses the key `key`, with its modifiers before it, in `window`.
    fn press(
        headless: &mut HeadlessAppContext,
        window: WindowHandle<BoardView>,
        key: &'static str,
    ) {
        let keystroke = Keystroke::parse(key).expect("a key");
        let event = KeyDownEvent { keystroke, is_held: false, prefer_character_input: false };
        let sent = headless.update_window(window.into(), |_, target, app| {
            target.dispatch_event(event.to_platform_input(), app)
        });
        assert!(sent.is_ok(), "the window is open");
    }

    // Goal: the keyboard drives a window without a click first: `/` begins a search, letters are
    // its text, escape ends it, and `a` and `c` are commands again; a key with control is none.
    #[test]
    fn the_keyboard_drives_the_window() {
        let (mut headless, window, file) = live("keys");
        for key in ["/", "a", "c", "ctrl-r", "x", "backspace"] {
            press(&mut headless, window, key);
        }
        let searching = shown(&mut headless, window);
        assert_eq!(searching.query.as_deref(), Some("ac"), "the text");
        assert_eq!(searching.scope, Scope::Everything, "no command");
        for key in ["escape", "a", "c"] {
            press(&mut headless, window, key);
        }
        let after = shown(&mut headless, window);
        fs::remove_file(&file).expect("the test's file is removed");
        assert_eq!((after.query, after.scope, after.critical), (None, Scope::Now, true));
    }

    // Goal: a live window reads its board again by itself after each period and at once for a key,
    // and when it cannot be read, says so and keeps the board, until it can. While a refresh reads,
    // the next one says that it waits. Method: a file as the source, changed between the refreshes,
    // and gpui's test clock, on which nothing is read before the test lets it.
    #[test]
    fn a_live_window_refreshes_by_itself_and_for_a_key() {
        let (mut headless, window, file) = live("refresh");
        let first = model::to_json(testing::state().board());
        fs::write(&file, first.replace("The task a-wait", "More")).expect("writable");
        assert!(shown(&mut headless, window).changed.is_empty(), "the period is not over");
        headless.advance_clock(PERIOD);
        let ticked = shown(&mut headless, window);
        assert!(ticked.changed.iter().eq(["a-wait"]), "after a period: {:?}", ticked.changed);
        fs::write(&file, first.replace("The task b-ready", "More")).expect("writable");
        press(&mut headless, window, "r");
        press(&mut headless, window, "r");
        let waiting = window.update(&mut headless, |view, _, _| view.state().cloned());
        let stalled = waiting.expect("the window is open").expect("a state").view().problem.clone();
        assert_eq!(stalled.as_deref(), Some(STILL_READING), "the first one still reads");
        let keyed = shown(&mut headless, window);
        assert!(keyed.changed.iter().eq(["a-wait", "b-ready"]), "for a key: {:?}", keyed.changed);
        assert_eq!(keyed.problem, None, "it was read after all");
        fs::remove_file(&file).expect("the test's file is removed");
        headless.advance_clock(PERIOD);
        let failed = shown(&mut headless, window);
        let problem = failed.problem.expect("there is no file");
        assert!(problem.starts_with("cannot read "), "{problem}");
        fs::write(&file, first).expect("writable");
        headless.advance_clock(PERIOD);
        let again = shown(&mut headless, window);
        fs::remove_file(&file).expect("the test's file is removed");
        assert_eq!(again.problem, None, "the second period after it");
    }
}
