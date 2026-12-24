// UI test for `nami_usize_alias`: `usize` in a public signature or in any field fires, behind an
// alias, an associated type or another type, and in an associated type that an `impl` sets; locals,
// array lengths, const generics, private functions, methods of trait impls and others do not.

// rustc knows the lint's name in a lint-level attribute. An unregistered lint would make rustc
// warn here that the name is unknown.
#![deny(nami_usize_alias)]

use std::ops::Index;

type Idx = usize;
type Positions = Vec<Idx>;
type Width = u32;

#[derive(Clone, Copy)]
pub struct CellIndex(u32);

pub trait Space {
    type Position;
}

pub struct Cells;

impl Space for Cells {
    type Position = usize;
}

pub struct Faces;

impl Space for Faces {
    type Position = u32;
}

// Each field here is, or holds, a `usize`.
pub struct Mesh {
    pub cells: Idx,
    ghosts: Idx,
    offsets: Box<[Idx]>,
    last: <Cells as Space>::Position,
}

struct Tuple(Idx, u32);

enum Boundary {
    Periodic,
    Shifted(Idx),
    Named { offset: Option<Idx> },
}

union Bits {
    position: Idx,
    bits: u64,
}

struct Written {
    count: usize,
}

// Each public signature here holds a `usize`.
pub fn parameter(position: Idx) -> u32 {
    u32::try_from(position).unwrap_or(0)
}

pub fn returned() -> Idx {
    0
}

pub fn both(first: Idx, weight: f64, positions: &Positions) -> Option<Idx> {
    (weight > 0.0).then(|| positions[first])
}

pub fn associated(position: <Cells as Space>::Position) -> bool {
    position == 0
}

pub fn pointer(callback: fn(Idx) -> u32) -> u32 {
    callback(0)
}

pub fn array_of(positions: [Idx; 2]) -> bool {
    positions[0] == positions[1]
}

pub mod inner {
    pub(crate) fn crate_wide(position: super::Idx) -> bool {
        position == 0
    }

    pub(super) fn parent_wide(position: super::Idx) -> bool {
        private(position)
    }

    // Silent: private, so not visible outside its module.
    fn private(position: super::Idx) -> bool {
        position == 0
    }
}

impl Mesh {
    pub fn cell_count(&self) -> Idx {
        self.cells
    }

    // Silent: private, so not visible outside its module.
    fn ghost_count(&self) -> Idx {
        self.ghosts
    }
}

pub trait Locate {
    fn locate(&self, position: Idx) -> u32;

    fn provided(&self) -> Idx {
        0
    }
}

// Silent: the trait is private, so not visible outside its module.
trait Hidden {
    fn hidden(&self, position: Idx) -> u32;
}

// Silent: the trait dictates the signatures of its impls.
impl Locate for Mesh {
    fn locate(&self, position: Idx) -> u32 {
        self.hidden(position)
    }
}

impl Hidden for Mesh {
    fn hidden(&self, position: Idx) -> u32 {
        u32::try_from(self.offsets[position]).unwrap_or(0)
    }
}

impl Index<Idx> for Mesh {
    type Output = usize;

    fn index(&self, position: Idx) -> &usize {
        &self.offsets[position]
    }
}

// Silent: no `usize`, or only an array's length or a const generic.
pub struct State<const N: usize> {
    pub values: [f64; N],
    pub pair: [f64; 2],
    pub width: Width,
    pub face: <Faces as Space>::Position,
}

pub fn typed(index: CellIndex, width: Width, face: <Faces as Space>::Position) -> u32 {
    index.0 + width + face
}

pub fn lengths<const N: usize>(state: State<N>, pair: &State<3>) -> [f64; 4] {
    [state.values[0], pair.values[0], state.pair[0], 0.0]
}

pub fn unresolved<S: Space>(position: S::Position) -> S::Position {
    position
}

// Silent: locals, written or inferred. A slice's length and its positions are `usize`.
pub fn locals(values: &[f64]) -> f64 {
    let length = values.len();
    let middle: Idx = length / 2;
    let mut sum = values[middle];
    for (position, value) in values.iter().enumerate() {
        if position < middle {
            sum += value;
        }
    }
    sum
}

// Each iterator here yields a `usize`, which its `impl` chooses as the trait's `Item`.
pub struct Walk(u32);

impl Iterator for Walk {
    type Item = Idx;

    fn next(&mut self) -> Option<Idx> {
        self.0 = self.0.checked_sub(1)?;
        usize::try_from(self.0).ok()
    }
}

pub struct WalkWritten(u32);

impl Iterator for WalkWritten {
    type Item = (usize, f64);

    fn next(&mut self) -> Option<(usize, f64)> {
        self.0 = self.0.checked_sub(1)?;
        usize::try_from(self.0).ok().map(|position| (position, 0.0))
    }
}

// A private type too: generic code hands the associated type on.
struct WalkPrivate(u32);

impl Iterator for WalkPrivate {
    type Item = Idx;

    fn next(&mut self) -> Option<Idx> {
        self.0 = self.0.checked_sub(1)?;
        usize::try_from(self.0).ok()
    }
}

// Silent: a typed iterator, and an element that is no `usize`.
pub struct WalkTyped(u32);

impl Iterator for WalkTyped {
    type Item = CellIndex;

    fn next(&mut self) -> Option<CellIndex> {
        self.0 = self.0.checked_sub(1)?;
        Some(CellIndex(self.0))
    }
}

fn main() {}
