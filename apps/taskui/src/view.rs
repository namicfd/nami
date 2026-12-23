//! The gpui view of a board: it draws the elements of a [`Scene`], at their places, and hands the
//! mouse's input to [`Pointer`], whose actions it applies to its state.

use gpui::{
    Context, Div, Hsla, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, PathBuilder, PinchEvent, Pixels, Render,
    ScrollEvent, Styled as _, Window, WindowAppearance, canvas, div, point, px, rgb, size,
};
use task_model::State;

use crate::app::{self, Action, Point, Theme, View, WINDOW};
use crate::board::{Board, FULL_SIZE};
use crate::chart::Chart;
use crate::details::{Line, Style};
use crate::headless::WindowSize;
use crate::input::{Pointer, Shown, TURNS_PER_PINCH, TURNS_PER_PIXEL};
use crate::scene::{Area, Details, Element, Emphasis, Kind, Scene, Spot};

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
    /// A heading, a card's task ID, and the name and text in the details.
    label: u32,
    /// A card's state word, and the title and headings in the details.
    note: u32,
    /// The line of a dependency, the line below a heading and the left border of the details.
    line: u32,
    /// The line of a dependency in the selected task's chain.
    chain: u32,
    /// The background of the details.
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

/// The gpui view of one scene, or of a state that the mouse changes.
#[derive(Debug)]
pub struct BoardView {
    /// The scene it draws.
    scene: Scene,
    /// The state that the scene shows and the mouse changes; `None` for a scene that takes no
    /// input.
    state: Option<app::State>,
    /// The mouse.
    pointer: Pointer,
}

impl BoardView {
    /// A view that draws `board` in the view that the app starts with, for a window of [`WINDOW`]'s
    /// size.
    #[must_use]
    pub fn new(board: Board) -> Self {
        Self::showing(Scene::new(&Chart::of_columns(board), &View::initial(), None, WINDOW))
    }

    /// A view that draws `scene`.
    #[must_use]
    pub fn showing(scene: Scene) -> Self {
        Self { scene, state: None, pointer: Pointer::idle() }
    }

    /// A view that draws `state` in its window, whatever its size, and that the mouse changes.
    #[must_use]
    pub fn interactive(state: app::State) -> Self {
        let scene = state.scene(WINDOW);
        Self { scene, state: Some(state), pointer: Pointer::idle() }
    }

    /// The state that the mouse has led to; `None` for a scene that takes no input.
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

    /// Does `action`, if there is one, and draws the state after it. The mouse can lead out of the
    /// pan's range, which the state refuses: the board then stays where it is.
    fn act(&mut self, action: Option<&Action>, context: &mut Context<'_, Self>) {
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
        Self::listening(root, cx)
            .child(pen.lines(&self.scene.elements))
            .children(rulings)
            .children(elements)
    }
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
            Kind::Card { state, selected, emphasis } => place
                .flex()
                .flex_col()
                .px(px(PADDING * zoom))
                .rounded(px(CORNER * zoom))
                .bg(rgb(if *selected { palette.selected } else { palette.card }))
                .border_l(px(EDGE * zoom))
                .border_color(rgb(state_colour(state)))
                .opacity(if *emphasis == Emphasis::Dimmed { DIMMED } else { 1.0 })
                .child(line(LABEL_TEXT * zoom, palette.label).child(element.identifier.clone()))
                .child(line(NOTE_TEXT * zoom, palette.note).child(text)),
            Kind::Details(details) => self.panel(place, details),
        })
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
                Kind::Lane | Kind::Card { .. } | Kind::Details(_) => None,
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
            path.line_to(self.towards(*corner, *before));
            path.curve_to(self.towards(*corner, *after), end(*corner));
        }
        path.line_to(end(*last));
        path
    }

    /// The point where the turn at `corner` meets its stretch to `other`: a turn takes at most
    /// half of a stretch, so that two never overlap.
    fn towards(self, corner: Spot, other: Spot) -> gpui::Point<Pixels> {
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
    use gpui::{Bounds, point, px, size};
    use image::Rgba;

    use crate::board::{self, Board, Rect};
    use crate::headless::{Shot, WINDOW, render};

    /// The colour, as `0x00RRGGBB`, of the device pixel at the logical point `(left, top)`.
    fn colour_at(shot: &Shot, left: u16, top: u16) -> u32 {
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
        assert_eq!(colour_at(&shot, 2, 2), 0x000D_1017, "the window's background");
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
                let rect = Board::card(index, row);
                assert_eq!(rect.height, 48, "a card is 48 pixels high");
                let middle = rect.top + 24;
                assert_eq!(colour_at(&shot, rect.left + 1, middle), edge, "a {state} card's edge");
                let inside = colour_at(&shot, rect.left + rect.width - 16, middle);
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
                let rect = Board::card(index, row);
                let (right, bottom) = (rect.left + rect.width, rect.top + rect.height);
                let (column, middle) = (right - 16, rect.top + 24);
                assert_ne!(colour_at(&shot, rect.left, middle), background, "{rect:?}: left");
                assert_eq!(colour_at(&shot, rect.left - 1, middle), background, "{rect:?}");
                assert_eq!(colour_at(&shot, right - 1, middle), card, "{rect:?}: right");
                assert_eq!(colour_at(&shot, right, middle), background, "{rect:?}: right");
                assert_eq!(colour_at(&shot, column, rect.top), card, "{rect:?}: top");
                assert_eq!(colour_at(&shot, column, rect.top - 1), background, "{rect:?}: top");
                assert_eq!(colour_at(&shot, column, bottom - 1), card, "{rect:?}: bottom");
                assert_eq!(colour_at(&shot, column, bottom), background, "{rect:?}: bottom");
            }
        }
    }

    /// How many pixels inside `rect` have the colour `colour`.
    fn pixels_of(shot: &Shot, rect: Rect, colour: u32) -> usize {
        assert!(rect.width > 0, "an area is not empty: {rect:?}");
        assert!(rect.height > 0, "an area is not empty: {rect:?}");
        let rows = rect.top..rect.top + rect.height;
        rows.flat_map(|top| (rect.left..rect.left + rect.width).map(move |left| (left, top)))
            .filter(|&(left, top)| colour_at(shot, left, top) == colour)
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
                let area = Board::card(index, row);
                assert_eq!(area.height, 48, "a card is 48 pixels high");
                let top = Rect { height: 24, ..area };
                let bottom = Rect { top: area.top + 24, height: 24, ..area };
                assert!(pixels_of(&shot, top, label) > 0, "{}'s task ID", card.task);
                assert!(pixels_of(&shot, bottom, note) > 0, "{}'s state word", card.task);
            }
        }
    }
}
