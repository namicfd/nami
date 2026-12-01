// UI test for `nami_recursion`: closures whose MIR drops their whole environment. An `FnOnce`
// closure that captures owned values by move and only borrows them drops its environment at
// the end of its body, so its MIR drops a value of the closure's own type. That type must be
// written in the parameters of the function that defines the closure, also when that function
// is generic and when the closure is nested in another, or the lint's assertion in
// `body_drops` would crash. Those cases are not recursive; `Bell` below is, and `Leaf` is not.

fn run_once<F: FnOnce() -> usize>(f: F) -> usize {
    f()
}

// Recursive: a closure of kind `Fn` called as `FnOnce` runs in a compiler shim that drops its
// captures after the call. So `take` drops the `Bell` that `ring` moved into the closure, and
// `Bell::drop` calls `ring` again.
struct Bell;

impl Drop for Bell {
    fn drop(&mut self) {
        let _ = ring();
    }
}

fn ring() -> u32 {
    let bell = Bell;
    let closure = move || {
        let _ = &bell;
        1
    };
    take(closure)
}

fn take<F: FnOnce() -> u32>(f: F) -> u32 {
    f()
}

// Not recursive: a closure of kind `FnOnce` that moves its capture out drops nothing when it is
// called, so calling it is not a drop of the `Leaf` it captured.
struct Leaf(u32);

impl Drop for Leaf {
    fn drop(&mut self) {
        if self.0 == 0 {
            std::mem::forget(sprout());
        }
    }
}

fn sprout() -> Leaf {
    let leaf = Leaf(1);
    give(move || leaf)
}

fn give<T, F: FnOnce() -> T>(f: F) -> T {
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
    let _ = ring();
    let _leaf = Leaf(1);
}
