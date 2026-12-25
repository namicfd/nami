// UI test for `nami_recursion`: a call of a trait method on a type nested deeper than the
// compiler's recursion limit. Whether the type implements the trait is then not known, so the lint
// reads the headers of the trait's impls. It reports the caller where two of them match, or where
// a match depends on an associated type.

trait Probe {
    fn value(&self, depth: u32) -> u32;
}

// The bound of the impl below. It holds for `Nest<T>` at every depth, but showing it nests as deep
// as the type, so past the recursion limit only the impl's header can be read.
trait Marked {}

impl<T: Marked> Probe for T {
    fn value(&self, depth: u32) -> u32 {
        depth
    }
}

#[derive(Clone, Copy)]
struct Leaf;

impl Marked for Leaf {}

#[derive(Clone, Copy)]
struct Nest<T> {
    inner: T,
}

impl<T: Marked + Copy> Marked for Nest<T> {}

// Recursive: every call nests the value one deeper.
fn deeper<T: Marked + Copy>(value: T, depth: u32) -> u32 {
    if depth == 0 { value.value(0) } else { deeper(Nest { inner: value }, depth - 1) }
}

// The one impl of `Probe` matches at any depth, so the search goes on to the depth bound.
fn calls_deeper() -> u32 {
    deeper(Leaf, 3)
}

trait Tag {
    fn tag(&self) -> u32;
}

impl<T: Marked> Tag for T {
    fn tag(&self) -> u32 {
        1
    }
}

// Not `Marked`, so only the impl below applies to it, but the header above matches it too.
struct Bare<T> {
    inner: T,
}

impl<T: Marked> Tag for Bare<T> {
    fn tag(&self) -> u32 {
        2
    }
}

// Recursive: every call nests the value one deeper.
fn barer<T: Marked + Copy>(value: T, depth: u32) -> u32 {
    if depth == 0 { Bare { inner: value }.tag() } else { barer(Nest { inner: value }, depth - 1) }
}

// The headers of both impls match, so past the compiler's recursion limit the lint cannot tell
// which one runs, and reports the caller.
fn calls_barer() -> u32 {
    barer(Leaf, 3)
}

trait Weigh<Unit> {
    fn weight(&self) -> u32;
}

struct Gram;

// Two impls for the same types, which only the trait's argument tells apart.
impl<T: Marked> Weigh<Gram> for T {
    fn weight(&self) -> u32 {
        1
    }
}

trait Scale {
    type Unit;
}

impl<T: Marked + Scale> Weigh<Vec<T::Unit>> for T {
    fn weight(&self) -> u32 {
        2
    }
}

impl Scale for Leaf {
    type Unit = u8;
}

impl<T> Scale for Nest<T> {
    type Unit = u8;
}

// Recursive: every call nests the value one deeper.
fn heavier<T: Marked + Scale<Unit = u8> + Copy>(value: T, depth: u32) -> u32 {
    if depth == 0 {
        <T as Weigh<Vec<u8>>>::weight(&value)
    } else {
        heavier(Nest { inner: value }, depth - 1)
    }
}

// Whether the second impl's header matches depends on an associated type, so past the compiler's
// recursion limit the lint cannot tell that it does, and reports the caller.
fn calls_heavier() -> u32 {
    heavier(Leaf, 3)
}

fn main() {}
