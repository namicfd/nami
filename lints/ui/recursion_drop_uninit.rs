// UI test for `nami_recursion`: values that a `Drop` impl of another crate holds in a
// `ManuallyDrop` or a `MaybeUninit` (#158). `core::array::IntoIter<T, N>` holds
// `[MaybeUninit<T>; N]` and drops the elements left in it, so dropping one drops `T`s. A
// `ManuallyDrop` or a `MaybeUninit` that no such impl holds drops nothing.

use std::mem::{ManuallyDrop, MaybeUninit};

// Recursive: `Guard::drop` drops an iterator that still holds a `Guard`, whose `drop` runs
// again. The iterator is the only owner: `guards` moves the array into it.
struct Guard(u32);

impl Drop for Guard {
    fn drop(&mut self) {
        if self.0 > 0 {
            let rest = guards(self.0 - 1);
        }
    }
}

fn guards(n: u32) -> std::array::IntoIter<Guard, 1> {
    [Guard(n)].into_iter()
}

// Not recursive: a `ManuallyDrop` of a `Lone` never drops it, and neither does a
// `MaybeUninit`, when no `Drop` impl of another crate holds them. Each sits beside a `String`,
// so that the value has drop glue and its drop is walked. A `Vec` has a `Drop` impl of another
// crate, but holds its elements through a `PhantomData` of them, so a `ManuallyDrop` element
// still drops nothing.
struct Lone(u32);

impl Drop for Lone {
    fn drop(&mut self) {
        if self.0 > 0 {
            let kept = Some((ManuallyDrop::new(Lone(self.0 - 1)), String::new()));
            let slot = (MaybeUninit::new(Lone(self.0 - 1)), String::new());
            let listed = vec![ManuallyDrop::new(Lone(self.0 - 1))];
        }
    }
}

fn main() {
    let _guard = Guard(1);
    let _lone = Lone(1);
}
