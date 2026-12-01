// UI test for `nami_recursion`: boxed closures called through `FnOnce` (#164). A `Box<F>` is
// called by moving the `F` out of the box and calling it, so the call drops what calling the
// `F` itself drops. `Bell` below is recursive; `Leaf` and `Seed` are not.

// Not recursive: a boxed closure of kind `FnOnce` that moves its capture out drops nothing when
// it is called, so calling it is not a drop of the `Leaf` it captured.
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
    give(Box::new(move || leaf))
}

fn give<T, F: FnOnce() -> T>(f: Box<F>) -> T {
    f()
}

// Not recursive: the same in two boxes.
struct Seed(u32);

impl Drop for Seed {
    fn drop(&mut self) {
        if self.0 == 0 {
            std::mem::forget(plant());
        }
    }
}

fn plant() -> Seed {
    let seed = Seed(1);
    give_twice(Box::new(Box::new(move || seed)))
}

fn give_twice<T, F: FnOnce() -> T>(f: Box<Box<F>>) -> T {
    f()
}

// Recursive: a boxed closure of kind `Fn` called as `FnOnce` runs in a compiler shim that drops
// its captures after the call. So `take` drops the `Bell` that `ring` moved into the closure,
// and `Bell::drop` calls `ring` again.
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
    take(Box::new(closure))
}

fn take<F: FnOnce() -> u32>(f: Box<F>) -> u32 {
    f()
}

fn main() {
    let _leaf = Leaf(1);
    let _seed = Seed(1);
    let _ = ring();
}
