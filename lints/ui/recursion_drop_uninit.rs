// UI test for `nami_recursion`: values that a `Drop` impl of another crate holds in a
// `ManuallyDrop` or a `MaybeUninit`. `core::array::IntoIter<T, N>` holds
// `[MaybeUninit<T>; N]` and drops the elements left in it, so dropping one drops `T`s. A
// `ManuallyDrop` or a `MaybeUninit` that no such impl holds drops nothing.

use std::mem::{ManuallyDrop, MaybeUninit};

// Recursive: `Guard::drop` drops an iterator that still holds a `Guard`, whose `drop` runs
// again. The iterator is the only owner: `guards` moves the array into it. `guards` is reported
// too, an over-approximation: `into_iter`, a function of another crate, takes the
// `[Guard; 1]` by value, and that type does not occur in the `IntoIter<Guard, 1>` it returns,
// so the lint counts the array as dropped there.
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

// Reported, an over-approximation: a `ManuallyDrop` below a `Drop` impl of another crate holds
// its value inline, in that type's own storage, and the impl may reach into it as into its own
// fields, so the `Gem` in a `MaybeUninit<Gem>` inside the value counts as dropped. The iterator
// holds its elements so, inside a `MaybeUninit` and a `ManuallyDrop` of its own. Here it drops
// each `Option` as a whole, which drops no `Gem`, but the walk cannot tell that apart from an
// impl that reaches in, and fails closed.
struct Gem(u32);

impl Drop for Gem {
    fn drop(&mut self) {
        if self.0 > 0 {
            let rest = gems(self.0 - 1);
        }
    }
}

fn gems(n: u32) -> std::array::IntoIter<Option<MaybeUninit<Gem>>, 1> {
    [Some(MaybeUninit::new(Gem(n)))].into_iter()
}

fn main() {
    let _guard = Guard(1);
    let _lone = Lone(1);
    let _gem = Gem(1);
}
