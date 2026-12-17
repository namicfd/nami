// UI test for `nami_recursion`: values that a `Drop` impl of another crate owns through a raw
// pointer or a `NonNull`, with no `PhantomData` of them among its fields. Below such an impl a
// pointer holds what it points to, walked as a value of its own. `rc::Weak`, `sync::Weak` and
// `RwLockReadGuard` are named as holding a pointer that holds nothing. The recursive cases
// `Pour`, `Spill` and `Letter` drop the old value of an assigned place, which holds the type
// through the pointer only, and each of those types also holds itself, which is reported on its
// own. The last case, `Chain`, is about a call instead: a `NonNull` passed to a function of
// another crate reaches what it points to, as a `*const` does, with no `Drop` impl around it
// and no assignment, and `Chain` holds no `Chain`.

use std::collections::hash_map;
use std::ptr::NonNull;
use std::sync::{Weak, mpsc};

// Recursive: a `vec::Drain` owns the vector it drains through a `NonNull<Vec<T>>`.
struct Pour {
    rest: Option<std::vec::Drain<'static, Pour>>,
}

impl Drop for Pour {
    fn drop(&mut self) {
        self.rest = None;
    }
}

// Recursive: a map's `Drain` owns its entries through the `NonNull<T>` of its iterator's
// `Bucket`.
struct Spill {
    rest: Option<hash_map::Drain<'static, u32, Spill>>,
}

impl Drop for Spill {
    fn drop(&mut self) {
        self.rest = None;
    }
}

// Recursive: an `mpsc::Receiver` owns the messages in its channel through a `*mut` to it.
struct Letter {
    inbox: Option<mpsc::Receiver<Letter>>,
}

impl Drop for Letter {
    fn drop(&mut self) {
        self.inbox = None;
    }
}

// Not recursive: a `sync::Weak` does not drop what it points to.
struct Peer {
    other: Option<Weak<Peer>>,
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.other = None;
    }
}

// Not recursive: an `rc::Weak` does not drop what it points to either.
struct Twig {
    parent: Option<std::rc::Weak<Twig>>,
}

impl Drop for Twig {
    fn drop(&mut self) {
        self.parent = None;
    }
}

// Not recursive: an `RwLockReadGuard` points to the lock's data, but never drops it.
struct Reader {
    guard: Option<std::sync::RwLockReadGuard<'static, Reader>>,
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.guard = None;
    }
}

// Not recursive: the walk looks through the pattern type inside every `NonNull`, but passes on
// only whether it is below a `Drop` impl of another crate. A `NonNull` that no such impl holds
// holds nothing, here or inside a `Cell`.
struct Mark {
    next: Option<NonNull<Mark>>,
}

impl Drop for Mark {
    fn drop(&mut self) {
        self.next = None;
    }
}

struct Knot {
    next: std::cell::Cell<Option<NonNull<Knot>>>,
}

impl Drop for Knot {
    fn drop(&mut self) {
        self.next = std::cell::Cell::new(None);
    }
}

// Not recursive: a `vec::Drain` holds the `NonNull`s it points to as values of their own, not
// below that impl, as `Vec`'s `PhantomData` hands them on, so they hold no `Bead`.
struct Bead {
    rest: Option<std::vec::Drain<'static, NonNull<Bead>>>,
}

impl Drop for Bead {
    fn drop(&mut self) {
        self.rest = None;
    }
}

// Not recursive: a `vec::Drain` holds the `Weak`s it points to, but they hold no `Hub`.
struct Hub {
    peers: Option<std::vec::Drain<'static, Weak<Hub>>>,
}

impl Drop for Hub {
    fn drop(&mut self) {
        self.peers = None;
    }
}

// Recursive: a `NonNull` passed to a function of another crate reaches what it points to, as a
// `*const` does, through the pattern type inside it. `black_box` may borrow the `RefCell` behind
// it mutably and clear the vector there, which drops a `Chain`. The pointer dangles, and no
// other call reaches the cell: only the type of the argument counts.
struct Chain(u32);

impl Drop for Chain {
    fn drop(&mut self) {
        std::hint::black_box(NonNull::<std::cell::RefCell<Vec<Chain>>>::dangling());
    }
}

fn main() {}
