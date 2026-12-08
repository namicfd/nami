// UI test for `nami_recursion`: what a type holds, for the types that hold themselves and for
// the captures of a closure.

use std::marker::PhantomData;

// Reported: a type that holds itself, declared inside a function, has no module of its own to
// hold its cap, so a constant declared beside it in the function does not count.
fn make_chain() -> u32 {
    const DEPTH_MAX: u32 = 4;

    /// Nesting depth capped by `DEPTH_MAX`.
    struct Chain {
        next: Option<Box<Chain>>,
    }

    let chain = Chain { next: None };
    if chain.next.is_none() { DEPTH_MAX } else { 0 }
}

// Not recursive: a closure that captures a `PhantomData<Cue>` holds no `Cue`, so dropping it
// does not run `Cue::drop`. It captures a `String` too, so that it has drop glue to run.
struct Cue;

impl Drop for Cue {
    fn drop(&mut self) {
        mark();
    }
}

fn mark() {
    let marker = PhantomData::<Cue>;
    let label = String::from("cue");
    let hook = move || {
        let seen = &marker;
        assert!(!label.is_empty(), "the label names the cue");
        seen.clone()
    };
    let _copy: PhantomData<Cue> = hook();
}

fn main() {
    let _depth = make_chain();
    mark();
}
