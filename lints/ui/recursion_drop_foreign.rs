// UI test for `nami_recursion`: drops inside functions of another crate, whose bodies the lint
// does not see. A value passed by value to such a function counts as dropped there, and
// so does the place behind a `&mut` passed to one. Only a fixed list of functions keeps what it
// takes: `mem::forget`, `Box::new`, `ManuallyDrop::new` and `MaybeUninit::new`.

use std::mem::ManuallyDrop;

// Recursive: `Vec::clear` drops each `Guard` that `held` holds, inside `Vec::clear`, and
// `Guard::drop` runs again. `Guard` also holds itself, which is reported on its own.
struct Guard {
    held: Vec<Guard>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.held.clear();
    }
}

// Recursive: `drop(value)` drops the `Spark` inside `std::mem::drop`.
struct Spark(u32);

impl Drop for Spark {
    fn drop(&mut self) {
        if self.0 > 0 {
            relight(self.0 - 1);
        }
    }
}

fn relight(depth: u32) {
    drop(Spark(depth));
}

// Recursive: `Vec::truncate` drops the `Token`s past the new length, through a `&mut` to a
// vector that nothing else drops.
struct Token(u32);

impl Drop for Token {
    fn drop(&mut self) {
        if self.0 > 0 {
            let mut tokens = ManuallyDrop::new(vec![Token(self.0 - 1)]);
            tokens.truncate(0);
        }
    }
}

// Recursive: `cmp::max` takes two values and drops the one it does not return, so both count
// as dropped. The rank is computed first, so that no overflow check between the two values
// drops the first one on its unwind path.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Rank(u32);

impl Drop for Rank {
    fn drop(&mut self) {
        if self.0 > 0 {
            let lower = self.0 - 1;
            std::mem::forget(std::cmp::max(Rank(lower), Rank(lower)));
        }
    }
}

// Reported, an over-approximation: `Vec::reserve` drops nothing, but the place behind every
// `&mut` passed to a function of another crate counts as dropped there.
struct Stack(u32);

impl Drop for Stack {
    fn drop(&mut self) {
        if self.0 > 0 {
            let mut stacks: ManuallyDrop<Vec<Stack>> = ManuallyDrop::new(Vec::new());
            stacks.reserve(1);
        }
    }
}

// Reported, an over-approximation: `into_iter` moves the array into the iterator it returns,
// which is forgotten, but it is not on the list of functions that keep what they take, so the
// array counts as dropped there, and `wicks` with it.
struct Wick(u32);

impl Drop for Wick {
    fn drop(&mut self) {
        if self.0 > 0 {
            std::mem::forget(wicks(self.0 - 1));
        }
    }
}

fn wicks(depth: u32) -> std::array::IntoIter<Wick, 1> {
    [Wick(depth)].into_iter()
}

// Recursive: a call through `FnOnce::call_once` takes its arguments by value, and here the
// callee is `drop`, so `apply` drops the `Lamp` it passes on.
struct Lamp(u32);

impl Drop for Lamp {
    fn drop(&mut self) {
        if self.0 > 0 {
            apply(Lamp(self.0 - 1), drop);
        }
    }
}

fn apply<T, F: FnOnce(T)>(value: T, f: F) {
    f(value)
}

// Reported: `convert::identity` takes one value and returns it, but it is not on the list of
// functions that keep what they take, so the value counts as dropped there. A function of
// another crate such as `fn checked<T>(x: T) -> Result<T, Invalid>`, which may drop `x` on its
// error path, has the same shape, and the lint cannot tell the two apart.
struct Passed(u32);

impl Drop for Passed {
    fn drop(&mut self) {
        if self.0 > 0 {
            std::mem::forget(std::convert::identity(Passed(self.0 - 1)));
        }
    }
}

// Not recursive: `mem::forget` never drops what it takes.
struct Kept(u32);

impl Drop for Kept {
    fn drop(&mut self) {
        if self.0 > 0 {
            std::mem::forget(Kept(self.0 - 1));
        }
    }
}

// Not recursive: `Box::new` moves the one value it takes into the box it returns, which is
// forgotten.
struct Boxed(u32);

impl Drop for Boxed {
    fn drop(&mut self) {
        if self.0 > 0 {
            std::mem::forget(Box::new(Boxed(self.0 - 1)));
        }
    }
}

// Not recursive: a function of another crate that takes a shared reference drops nothing
// behind it.
struct Shown(u32);

impl Drop for Shown {
    fn drop(&mut self) {
        if self.0 > 0 {
            let kept = ManuallyDrop::new(Shown(self.0 - 1));
            std::hint::black_box(&*kept);
        }
    }
}

fn main() {
    let _guard = Guard { held: Vec::new() };
    relight(1);
    let _token = Token(1);
    let _rank = Rank(1);
    let _stack = Stack(1);
    let _wick = Wick(1);
    let _lamp = Lamp(1);
    let _passed = Passed(1);
    let _kept = Kept(1);
    let _boxed = Boxed(1);
    let _shown = Shown(1);
}
