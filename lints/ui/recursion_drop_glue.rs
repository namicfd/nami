// UI test for `nami_recursion`: types that hold themselves. Dropping a value of such a
// type runs drop glue that the compiler generates, which drops the values of the same type that
// it holds, so the drop recurses as deep as the values are linked. A type is reported where it
// is defined, whether or not a `Drop` impl of its own unlinks the values.

use std::marker::PhantomData;
use std::mem::ManuallyDrop;
use std::rc::{Rc, Weak};

// Reported: a linked list through `Box`.
struct Node {
    next: Option<Box<Node>>,
}

// Reported: a tree through `Vec`, generic.
struct Tree<T> {
    value: T,
    children: Vec<Tree<T>>,
}

// Reported: an enum through `Box`.
enum Expression {
    Number(f64),
    Sum(Box<Expression>, Box<Expression>),
}

// Reported: a link through `Rc`.
struct Shared {
    next: Option<Rc<Shared>>,
}

// Reported: `Item`, though `Queue`, which owns the first one, unlinks them in a loop when it is
// dropped. An `Item` dropped anywhere else still recurses. `Queue` holds no `Queue` and is not
// reported, and neither is its `Drop` impl, which drops only `Item`s.
struct Item {
    next: Option<Box<Item>>,
}

struct Queue {
    head: Option<Box<Item>>,
}

impl Drop for Queue {
    fn drop(&mut self) {
        let mut next = self.head.take();
        for _ in 0..1_000_u32 {
            let Some(mut item) = next else {
                break;
            };
            next = item.next.take();
        }
    }
}

// Reported, both: two types that hold each other.
struct Even {
    odd: Option<Box<Odd>>,
}

struct Odd {
    even: Box<Even>,
}

// Not reported: a `Weak` holds no value, and neither does a reference.
struct Parent {
    owner: Weak<Parent>,
    peer: Option<&'static Parent>,
}

// Not reported: a `ManuallyDrop` never drops what it holds, and a `PhantomData` of a type of
// this crate holds nothing.
struct Kept {
    kept: ManuallyDrop<Option<Box<Kept>>>,
    marker: PhantomData<Kept>,
}

// Not reported: values linked by index into one slice, as nami stores them.
struct Arena {
    slots: Box<[Slot]>,
}

struct Slot {
    value: f64,
    next: u32,
}

// Not reported: a generic type whose argument here is another type, which does not hold it.
struct Wrapper<T> {
    inner: T,
}

struct Pair {
    first: Wrapper<Box<Arena>>,
}

// Reported, as a type the walk cannot finish: it holds ever larger versions of itself, so its
// fields hold more types than the walk follows, and a depth-cap line does not exempt it.
/// Nesting depth capped by `LEVELS_MAX`.
struct Grow<T> {
    value: T,
    next: Option<Box<Grow<(T, T)>>>,
}

// The constants that the depth-cap lines below name.
const LEVELS_MAX: u32 = 8;
const SCALE: f64 = 2.0;

// Not reported: the doc names the integer constant that caps how deep the values nest.
/// A tree that the code building it keeps at most `LEVELS_MAX` levels deep.
///
/// Nesting depth capped by `LEVELS_MAX`, checked where a child is added.
struct Capped {
    children: Vec<Capped>,
}

// Reported: the depth-cap line names no constant.
/// Nesting depth capped by the code that makes it.
struct Unnamed {
    children: Vec<Unnamed>,
}

// Reported: the depth-cap line names a constant that is not an integer.
/// Nesting depth capped by `SCALE`.
struct Fractional {
    children: Vec<Fractional>,
}

// Reported: a type that does not hold itself has a depth-cap line.
/// Nesting depth capped by `LEVELS_MAX`.
struct Flat {
    values: Vec<f64>,
}

// Reported: the line names an integer constant of another module, not of the type's own.
mod caps {
    pub const ROUNDS_MAX: u32 = 4;
}

/// Nesting depth capped by `ROUNDS_MAX`.
struct Elsewhere {
    children: Vec<Elsewhere>,
}

// Reported: the line names an integer constant declared inside a function of the type's module,
// not directly in the module.
fn local_cap() -> u32 {
    const STEPS_MAX: u32 = 2;
    STEPS_MAX
}

/// Nesting depth capped by `STEPS_MAX`.
struct Hidden {
    children: Vec<Hidden>,
}

// Reported, the `Drop` impl: the depth cap exempts the drop glue of the type, not a `Drop::drop`
// that reaches itself. The type itself is not reported.
/// Nesting depth capped by `LEVELS_MAX`.
struct CappedLink {
    next: Option<Rc<CappedLink>>,
}

impl Drop for CappedLink {
    fn drop(&mut self) {
        self.next = None;
    }
}

fn main() {
    let _levels = LEVELS_MAX;
    let _scale = SCALE;
    let _rounds = caps::ROUNDS_MAX;
    let _elsewhere = Elsewhere { children: Vec::new() };
    let _steps = local_cap();
    let _hidden = Hidden { children: Vec::new() };
    let _capped_link = CappedLink { next: None };
    let _capped = Capped { children: Vec::new() };
    let _unnamed = Unnamed { children: Vec::new() };
    let _fractional = Fractional { children: Vec::new() };
    let _flat = Flat { values: Vec::new() };
    let _node = Node { next: None };
    let _tree = Tree { value: 1_u32, children: Vec::new() };
    let _sum =
        Expression::Sum(Box::new(Expression::Number(1.0)), Box::new(Expression::Number(2.0)));
    let _shared = Shared { next: None };
    let _queue = Queue { head: Some(Box::new(Item { next: None })) };
    let _even = Even { odd: None };
    let _parent = Parent { owner: Weak::new(), peer: None };
    let _kept = Kept { kept: ManuallyDrop::new(None), marker: PhantomData };
    let _arena = Arena { slots: Box::new([Slot { value: 0.0, next: 0 }]) };
    let _pair = Pair { first: Wrapper { inner: Box::new(Arena { slots: Box::new([]) }) } };
}
