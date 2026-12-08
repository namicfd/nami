// UI test for `nami_recursion`: closures of kind `FnOnce`, which the search skips only where they
// are called, and only once every `Box` around them is peeled off.

// Recursive: a closure of kind `FnOnce` that is dropped without being called drops the `Guard`
// it captured, and `Guard::drop` calls `forget_once` again.
struct Guard;

impl Drop for Guard {
    fn drop(&mut self) {
        forget_once();
    }
}

fn forget_once() {
    let guard = Guard;
    let once = move || drop(guard);
}

// Recursive: after calling a closure of kind `FnOnce`, `again` drops a `Latch`, and
// `Latch::drop` calls `again`. The call does not end the walk of the drops that follow it.
struct Latch;

impl Drop for Latch {
    fn drop(&mut self) {
        again();
    }
}

fn again() {
    let token = String::new();
    let once = move || drop(token);
    once();
    let _latch = Latch;
}

// A closure in 64 boxes is called as the closure itself, so calling it drops nothing it
// captured; in 65 boxes, one box is left, and calling it counts as dropping that box.
macro_rules! boxed8 {
    ($value:expr) => {
        Box::new(Box::new(Box::new(Box::new(Box::new(Box::new(Box::new(Box::new($value))))))))
    };
}

macro_rules! boxed64 {
    ($value:expr) => {
        boxed8!(boxed8!(boxed8!(boxed8!(boxed8!(boxed8!(boxed8!(boxed8!($value))))))))
    };
}

type Boxed8<F> = Box<Box<Box<Box<Box<Box<Box<Box<F>>>>>>>>;
type Boxed64<F> = Boxed8<Boxed8<Boxed8<Boxed8<Boxed8<Boxed8<Boxed8<Boxed8<F>>>>>>>>;

// Not recursive: a closure of kind `FnOnce` in 64 boxes that moves its capture out drops nothing
// when it is called, so calling it is not a drop of the `Bud` it captured.
struct Bud(u32);

impl Drop for Bud {
    fn drop(&mut self) {
        if self.0 == 0 {
            std::mem::forget(bloom());
        }
    }
}

fn bloom() -> Bud {
    let bud = Bud(1);
    give_in_64(boxed64!(move || bud))
}

fn give_in_64<T, F: FnOnce() -> T>(f: Boxed64<F>) -> T {
    f()
}

// Recursive: the same in 65 boxes. The box left counts as dropped, with the `Shoot` that the
// closure in it captured.
struct Shoot(u32);

impl Drop for Shoot {
    fn drop(&mut self) {
        if self.0 == 0 {
            std::mem::forget(grow());
        }
    }
}

fn grow() -> Shoot {
    let shoot = Shoot(1);
    give_in_65(Box::new(boxed64!(move || shoot)))
}

fn give_in_65<T, F: FnOnce() -> T>(f: Box<Boxed64<F>>) -> T {
    f()
}

fn main() {
    forget_once();
    again();
    let _bud = Bud(1);
    let _shoot = Shoot(1);
}
