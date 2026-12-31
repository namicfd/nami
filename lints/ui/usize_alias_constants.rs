// UI test for `nami_usize_alias` on constants and statics: `usize` in the type of one that is
// visible outside its module fires, named, behind an alias or inside another type, and so does an
// associated constant of an inherent `impl` or of a trait's definition; private ones, constants of
// a trait's `impl`, array lengths and sized types do not.

#![deny(nami_usize_alias)]

type Idx = usize;
type Width = u32;

pub trait Space {
    type Position;
}

pub struct Cells;

impl Space for Cells {
    type Position = usize;
}

// Each constant or static here is, or holds, a `usize`.
pub const GHOSTS: Idx = 2;

pub const WRITTEN: usize = 2;

pub const OFFSETS: &[Idx] = &[0, 1];

pub const PLACE: Option<<Cells as Space>::Position> = None;

pub static FIRST: Idx = 0;

pub static LAST: [Idx; 2] = [0, 1];

pub mod inner {
    pub(crate) const CRATE_WIDE: super::Idx = 1;

    pub(super) static PARENT_WIDE: super::Idx = 1;

    // Silent: private, so not visible outside its module.
    const PRIVATE: super::Idx = 1;
    static PRIVATE_STATIC: super::Idx = PRIVATE;
}

pub struct Mesh;

impl Mesh {
    pub const GHOSTS: usize = 2;
    // Silent: private, so not visible outside its module.
    const HIDDEN: Idx = 2;
    pub const OFFSET: Option<Idx> = None;
}

pub trait Layout {
    const GHOSTS: usize;

    const PROVIDED: Idx = 2;

    const WIDTH: Width;
}

// Silent: the trait dictates the types of its impls' constants.
impl Layout for Mesh {
    const GHOSTS: usize = 2;
    const WIDTH: Width = 1;
}

// Silent: the trait is private, so not visible outside its module.
trait Hidden {
    const GHOSTS: Idx;
}

impl Hidden for Mesh {
    const GHOSTS: Idx = 2;
}

// Silent: private at the crate's root, where `pub(crate)` says no more.
const ROOT: Idx = 1;
static ROOT_STATIC: Idx = 1;
pub(crate) const ROOT_CRATE_WIDE: Idx = 1;

// Silent: no `usize`, or only an array's length, also through a constant.
pub const WIDTH: Width = 2;
pub const PAIR: [f64; 2] = [0.0; 2];
pub static VALUES: [f64; ROOT] = [0.0; ROOT];

impl Cells {
    pub const COUNT: u32 = 4;
}

fn main() {}
