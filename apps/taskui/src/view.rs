//! The gpui view of a board: it only draws the elements of a [`Scene`], at their places.

use gpui::{
    Context, Div, IntoElement, ParentElement as _, Render, Styled as _, Window, div, px, rgb,
};
use task_model::State;

use crate::app::{View, WINDOW};
use crate::board::{Board, FULL_SIZE};
use crate::scene::{Area, Element, Kind, Scene};

/// The window's background colour.
const BACKGROUND: u32 = 0x000D_1017;

/// A card's background colour.
const CARD: u32 = 0x001F_2430;

/// The selected card's background colour.
const SELECTED: u32 = 0x003B_4660;

/// The colour of a heading and a card's task ID.
const LABEL: u32 = 0x00F7_FAFC;

/// The colour of a card's state word.
const NOTE: u32 = 0x00A0_AEC0;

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

/// The gpui view of one scene.
#[derive(Debug)]
pub struct BoardView {
    /// The scene it draws.
    scene: Scene,
}

impl BoardView {
    /// A view that draws `board` as the window of the app starts, of [`WINDOW`]'s size: at full
    /// size, with nothing selected.
    #[must_use]
    pub fn new(board: Board) -> Self {
        Self::showing(Scene::new(board, &View::initial(), WINDOW))
    }

    /// A view that draws `scene`.
    #[must_use]
    pub fn showing(scene: Scene) -> Self {
        Self { scene }
    }

    /// Draws `scene` from the next frame on.
    pub fn show(&mut self, scene: Scene, context: &mut Context<'_, Self>) {
        self.scene = scene;
        context.notify();
    }
}

impl Render for BoardView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let zoom = f32::from(self.scene.zoom) / f32::from(FULL_SIZE);
        assert!(zoom > 0.0, "a zoom is positive, not {zoom}");
        let elements = self.scene.elements.iter().map(|element| drawn(element, zoom));
        div().relative().size_full().overflow_hidden().bg(rgb(BACKGROUND)).children(elements)
    }
}

/// `element` with its text, drawn `zoom` times its full size.
fn drawn(element: &Element, zoom: f32) -> Div {
    let place = placed(element.area);
    let text = element.text.clone();
    match &element.kind {
        Kind::Lane => place.text_size(px(HEADING_TEXT * zoom)).text_color(rgb(LABEL)).child(text),
        Kind::Card { state, selected } => place
            .flex()
            .flex_col()
            .px(px(PADDING * zoom))
            .rounded(px(CORNER * zoom))
            .bg(rgb(if *selected { SELECTED } else { CARD }))
            .border_l(px(EDGE * zoom))
            .border_color(rgb(state_colour(state)))
            .child(line(LABEL_TEXT * zoom, LABEL).child(element.identifier.clone()))
            .child(line(NOTE_TEXT * zoom, NOTE).child(text)),
    }
}

/// An empty line for text of `size` logical pixels in `colour`.
fn line(size: f32, colour: u32) -> Div {
    div().text_size(px(size)).text_color(rgb(colour))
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
