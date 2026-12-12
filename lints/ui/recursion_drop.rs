// UI test for `nami_recursion`: calls that the compiler makes on the code's behalf. Dropping a
// value runs the `Drop` impls of the types it holds. Most cases build the dropped value in a
// helper, so that the shortest cycle, which the message prints, runs through the part of the
// drop walk that the case is about. A helper that only builds and returns a value drops
// nothing, and is not reported, unless it passes the value by value to a function of another
// crate that it cannot show keeps it, as `slabs` does.

use std::marker::PhantomData;
use std::mem::ManuallyDrop;
use std::rc::{Rc, Weak};

// Recursive: dropping the old value of an assigned place drops what an `Rc` owns.
struct Link {
    next: Option<Rc<Link>>,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.next = None;
    }
}

// Not recursive: a `Weak` does not drop what it points to.
struct Child {
    parent: Option<Weak<Child>>,
}

impl Drop for Child {
    fn drop(&mut self) {
        self.parent = None;
    }
}

// Not recursive: a `ManuallyDrop<Keep>` local has no drop glue, so its MIR drops nothing.
struct Keep(u32);

impl Drop for Keep {
    fn drop(&mut self) {
        let kept = ManuallyDrop::new(Keep(self.0));
    }
}

// Not recursive: `Slot`'s `Drop` impl is of this crate and drops no `Note` it holds.
struct Slot {
    _held: ManuallyDrop<Note>,
}

impl Drop for Slot {
    fn drop(&mut self) {}
}

struct Note(u32);

impl Drop for Note {
    fn drop(&mut self) {
        let _slot = Slot { _held: ManuallyDrop::new(Note(self.0)) };
    }
}

// Not recursive, and must not crash the lint: a generic function whose closure owns a `T` and
// drops it, so that the closure's MIR drops a value of a generic type.
fn deferred<T>(value: T) -> u32 {
    let finish = move || {
        let _owned = value;
        0
    };
    finish()
}

// Recursive: a `Drop` impl that makes a temporary of its own type and drops it.
struct Guard(u32);

impl Drop for Guard {
    fn drop(&mut self) {
        if self.0 > 0 {
            let _ = Guard(self.0 - 1);
        }
    }
}

// Recursive: a parameter is dropped at the end of the function that takes it.
struct Spark(u32);

impl Drop for Spark {
    fn drop(&mut self) {
        if self.0 > 0 {
            relay(Spark(self.0 - 1));
        }
    }
}

fn relay(spark: Spark) -> u32 {
    spark.0
}

// Recursive: the same with a `_` pattern, which binds nothing but still drops the argument.
struct Ember(u32);

impl Drop for Ember {
    fn drop(&mut self) {
        if self.0 > 0 {
            sink(Ember(self.0 - 1));
        }
    }
}

fn sink(_: Ember) {}

// Recursive: dropping a `Vec<Log>` drops its `Log`s.
struct Log(u32);

impl Drop for Log {
    fn drop(&mut self) {
        flush(self.0);
    }
}

fn flush(n: u32) {
    if n > 0 {
        let _pending = logs(n - 1);
    }
}

fn logs(n: u32) -> Vec<Log> {
    vec![Log(n)]
}

// Recursive: dropping an `Outer` drops its field, an `Inner`.
struct Outer {
    _inner: Inner,
}

struct Inner(u32);

impl Drop for Inner {
    fn drop(&mut self) {
        if self.0 > 0 {
            let _next = outer(self.0 - 1);
        }
    }
}

fn outer(n: u32) -> Outer {
    Outer { _inner: Inner(n) }
}

// Recursive: dropping a tuple drops its elements.
struct Knot(u32);

impl Drop for Knot {
    fn drop(&mut self) {
        if self.0 > 0 {
            let _pair = pair(self.0 - 1);
        }
    }
}

fn pair(n: u32) -> (u32, Knot) {
    (n, Knot(n))
}

// Recursive: dropping an array drops its elements.
struct Brick(u32);

impl Drop for Brick {
    fn drop(&mut self) {
        if self.0 > 0 {
            let _row = row(self.0 - 1);
        }
    }
}

fn row(n: u32) -> [Brick; 1] {
    [Brick(n)]
}

// Recursive: dropping a `Box<[Slab]>` drops the slice, and so its elements. `slabs` is reported
// too, an over-approximation: `into_vec` and `into_boxed_slice`, functions of another crate,
// take a `Box<[Slab]>` and a `Vec<Slab>` by value, and neither type occurs in what they return,
// so the lint counts them as dropped there.
struct Slab(u32);

impl Drop for Slab {
    fn drop(&mut self) {
        if self.0 > 0 {
            let _all = slabs(self.0 - 1);
        }
    }
}

fn slabs(n: u32) -> Box<[Slab]> {
    vec![Slab(n)].into_boxed_slice()
}

// Recursive: dropping a closure drops what it captured by value, here the whole `ticket`.
struct Ticket(u32);

impl Drop for Ticket {
    fn drop(&mut self) {
        if self.0 > 0 {
            let hold = holder(self.0 - 1);
        }
    }
}

fn holder(n: u32) -> impl Fn() -> u32 {
    let ticket = Ticket(n);
    move || (&ticket).0
}

// Not recursive: a `Drop` impl that touches only its own fields, through references.
struct Counter {
    count: u32,
}

impl Drop for Counter {
    fn drop(&mut self) {
        let count = &mut self.count;
        *count = 0;
    }
}

// Not recursive: dropping a `Counter` is not a call to the function that drops it.
fn reset() -> u32 {
    let counter = Counter { count: 3 };
    counter.count
}

// Not recursive: a `Drop` impl that only borrows a value of its own type.
struct Borrowed(u32);

impl Drop for Borrowed {
    fn drop(&mut self) {
        peek(self);
    }
}

fn peek(value: &Borrowed) -> u32 {
    value.0
}

// Not recursive: a `PhantomData<Mark>` holds no `Mark`, so dropping a `Bag<Mark>` drops none.
struct Mark(u32);

impl Drop for Mark {
    fn drop(&mut self) {
        let _bag = Bag::<Mark> { _marker: PhantomData, _name: String::new() };
    }
}

struct Bag<T> {
    _marker: PhantomData<T>,
    _name: String,
}

// Not recursive: an empty array of `Pad` holds no `Pad`, so dropping an `Aligned` drops none.
struct Pad(u32);

impl Drop for Pad {
    fn drop(&mut self) {
        let _aligned = Aligned { _align: [], _name: String::new() };
    }
}

struct Aligned {
    _align: [Pad; 0],
    _name: String,
}

// Not recursive: a `PhantomData<Entity>` in a type of this crate owns no `Entity`, even when
// that type has a `Drop` impl of its own (#159).
struct Handle<T> {
    _id: u32,
    _marker: PhantomData<T>,
}

impl<T> Drop for Handle<T> {
    fn drop(&mut self) {}
}

struct Entity {
    _handle: Handle<Entity>,
}

impl Drop for Entity {
    fn drop(&mut self) {
        let _other = Handle::<Entity> { _id: 0, _marker: PhantomData };
    }
}

fn main() {
    let _guard = Guard(1);
    let _ = relay(Spark(1));
    sink(Ember(1));
    let _log = Log(1);
    let _inner = Inner(1);
    let _knot = Knot(1);
    let _brick = Brick(1);
    let _slab = Slab(1);
    let _ticket = Ticket(1);
    let _ = reset();
    let _borrowed = Borrowed(1);
    let _mark = Mark(1);
    let _link = Link { next: None };
    let _child = Child { parent: None };
    let _keep = Keep(1);
    let _note = Note(1);
    let _pad = Pad(1);
    let _entity = Entity { _handle: Handle { _id: 0, _marker: PhantomData } };
    let _ = deferred(Keep(2));
}
