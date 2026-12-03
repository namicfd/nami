//! The gpui view of a board: it only draws the board, at the places that [`Board`] computes.

use gpui::{
    AnyElement, Context, Div, IntoElement, ParentElement as _, Render, Styled as _, Window, div,
    px, rgb,
};
use xtask::task::State;

use crate::board::{Board, Rect, state_name};

/// The window's background colour.
const BACKGROUND: u32 = 0x000D_1017;

/// A card's and a heading's background colour.
const CARD: u32 = 0x001F_2430;

/// The colour of a heading and a card's task ID.
const LABEL: u32 = 0x00F7_FAFC;

/// The colour of a card's state word.
const NOTE: u32 = 0x00A0_AEC0;

/// The gpui view of one board.
#[derive(Debug)]
pub struct BoardView {
    /// The board it draws.
    board: Board,
}

impl BoardView {
    /// A view that draws `board`.
    #[must_use]
    pub fn new(board: Board) -> Self {
        let lanes = board.lanes.len();
        let view = Self { board };
        assert_eq!(view.board.lanes.len(), lanes, "the view draws the board it is given");
        view
    }
}

impl Render for BoardView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let mut children: Vec<AnyElement> = Vec::new();
        for (lane, index) in self.board.lanes.iter().zip(0_u16..) {
            let heading =
                placed(Board::heading(index)).text_color(rgb(LABEL)).child(lane.plan.clone());
            children.push(heading.into_any_element());
            for (card, row) in lane.cards.iter().zip(0_u16..) {
                let drawn = placed(Board::card(index, row))
                    .flex()
                    .flex_col()
                    .px_2()
                    .rounded_md()
                    .bg(rgb(CARD))
                    .border_l_4()
                    .border_color(rgb(state_colour(&card.state)))
                    .child(div().text_sm().text_color(rgb(LABEL)).child(card.task.clone()))
                    .child(div().text_xs().text_color(rgb(NOTE)).child(state_name(&card.state)));
                children.push(drawn.into_any_element());
            }
        }
        let cards: usize = self.board.lanes.iter().map(|lane| lane.cards.len()).sum();
        assert_eq!(
            children.len(),
            self.board.lanes.len() + cards,
            "a heading per lane, a card each"
        );
        div().relative().size_full().bg(rgb(BACKGROUND)).children(children)
    }
}

/// A `div` at `rect`, positioned from the window's top left corner.
fn placed(rect: Rect) -> Div {
    assert!(rect.width > 0 && rect.height > 0, "a label area is not empty: {rect:?}");
    div()
        .absolute()
        .left(px(f32::from(rect.left)))
        .top(px(f32::from(rect.top)))
        .w(px(f32::from(rect.width)))
        .h(px(f32::from(rect.height)))
}

/// The colour of a card's edge for `state`.
fn state_colour(state: &State) -> u32 {
    let colour = match state {
        State::Done => 0x002F_7D4F,
        State::Claimed(_) => 0x00B7_791F,
        State::Ready => 0x002B_6CB0,
        State::Blocked(_) => 0x004A_5568,
    };
    assert!(colour <= 0x00FF_FFFF, "a colour is 0xRRGGBB");
    colour
}
