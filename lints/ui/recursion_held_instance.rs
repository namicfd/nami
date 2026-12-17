// UI test for `nami_recursion`: types that hold themselves only with some generic arguments,
// through an associated type of a parameter. Checked with its own parameters, such a type holds
// an opaque projection, so it is checked again with the arguments it is held or dropped with.

trait Family {
    type Next;
}

// Reported as `Node<Boxed>`: `Boxed`'s `Next` holds a `Node<Boxed>`, which a function drops.
struct Node<F: Family> {
    next: F::Next,
}

struct Boxed;

impl Family for Boxed {
    type Next = Option<Box<Node<Boxed>>>;
}

// Not reported: `Flat`'s `Next` holds no `Node`, so `Node<Flat>` does not hold itself.
struct Flat;

impl Family for Flat {
    type Next = u32;
}

// Reported as `Link<Chained>`, which only a field of `Holder` names: no function builds or drops
// a `Link<Chained>` or a `Holder`.
struct Link<F: Family> {
    next: F::Next,
}

struct Chained;

impl Family for Chained {
    type Next = Vec<Link<Chained>>;
}

// Not reported: `Holder` holds a `Link<Chained>`, which holds itself, but no `Holder`.
struct Holder {
    link: Link<Chained>,
}

// Not reported: a `Wrapper<Wrapper<u32>>` holds a `Wrapper<u32>`, an instance of the same
// struct with other arguments, but no `Wrapper<Wrapper<u32>>`.
struct Wrapper<T>(T);

struct Wrapped {
    inner: Wrapper<Wrapper<u32>>,
}

// Not reported: `Capped<CappedLinks>` holds itself, and the doc line names the constant that
// caps how deep the values nest, which is not reported as misplaced either.
const DEPTH_MAX: u32 = 8;

/// Nesting depth capped by `DEPTH_MAX`.
struct Capped<F: Family> {
    next: F::Next,
}

struct CappedLinks;

impl Family for CappedLinks {
    type Next = Option<Box<Capped<CappedLinks>>>;
}

struct CappedHolder {
    capped: Capped<CappedLinks>,
}

// Reported as `Uncapped<UncappedLinks>`: the doc line names no constant of the module.
/// Nesting depth capped by `MISSING_MAX`.
struct Uncapped<F: Family> {
    next: F::Next,
}

struct UncappedLinks;

impl Family for UncappedLinks {
    type Next = Option<Box<Uncapped<UncappedLinks>>>;
}

struct UncappedHolder {
    uncapped: Uncapped<UncappedLinks>,
}

fn build() -> u32 {
    let linked = Node::<Boxed> { next: None };
    let flat = Node::<Flat> { next: 3 };
    if linked.next.is_none() { flat.next } else { 0 }
}

fn main() {
    let _value = build();
}
