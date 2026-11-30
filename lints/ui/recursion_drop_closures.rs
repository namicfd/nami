// UI test for `nami_recursion`: closures whose MIR drops their whole environment. An `FnOnce`
// closure that captures owned values by move and only borrows them drops its environment at
// the end of its body, so its MIR drops a value of the closure's own type. That type must be
// written in the parameters of the function that defines the closure, also when that function
// is generic and when the closure is nested in another, or the lint's assertion in
// `body_drops` would crash. None of these is recursive, so the expected output is empty.

fn run_once<F: FnOnce() -> usize>(f: F) -> usize {
    f()
}

// A generic `FnOnce` closure that moves in a `T` and a `String`.
fn generic_once<T: AsRef<str>>(value: T, extra: String) -> usize {
    run_once(move || value.as_ref().len() + extra.len())
}

// The same without generics.
fn plain_once() -> usize {
    let owned = String::from("x");
    run_once(move || owned.len())
}

// An `FnOnce` closure nested in another, in a generic function.
fn nested_once<T: Clone>(value: T) -> usize {
    run_once(move || {
        let inner = value.clone();
        run_once(move || {
            let _keep = &inner;
            1
        })
    })
}

fn main() {
    let _ = generic_once("a", String::new());
    let _ = plain_once();
    let _ = nested_once(String::new());
}
