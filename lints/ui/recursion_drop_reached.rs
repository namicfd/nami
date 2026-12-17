// UI test for `nami_recursion`: drops inside functions of another crate that reach values
// through what an argument holds. Such a function may drop what an `UnsafeCell` holds, through a
// shared reference too, the place behind a `&mut` inside an argument passed by value, the place
// behind a `*mut` even through a shared reference, and the `T` of a `ManuallyDrop<T>` or a
// `MaybeUninit<T>` passed by value or behind a `&mut`.

use std::cell::RefCell;
use std::hint::black_box;
use std::mem::{ManuallyDrop, MaybeUninit};

// Recursive: `black_box` takes a shared reference to a `RefCell`, whose contents it may replace
// by interior mutability, so the `Ember`s in the cell count as dropped there. The cell is reached
// only through the reference that `Ember` holds, so nothing else passes them on or drops them.
struct Ember {
    cell: &'static RefCell<Vec<Ember>>,
}

impl Drop for Ember {
    fn drop(&mut self) {
        black_box(self.cell);
    }
}

// Recursive: `black_box` takes a `Bellows` by value, which holds a `&mut` to the `Coal`s, so they
// count as dropped there: the function may empty the slice behind it.
struct Coal(u32);

struct Bellows<'coals> {
    coals: &'coals mut [Coal],
}

impl Drop for Coal {
    fn drop(&mut self) {
        if self.0 > 0 {
            stoke(&mut []);
        }
    }
}

fn stoke(coals: &mut [Coal]) {
    black_box(Bellows { coals });
}

// Recursive: `black_box` takes a `&mut` to a `ManuallyDrop<Ash>`, and could drop the `Ash` in
// place, as the `unsafe` `ManuallyDrop::drop` does.
struct Ash(u32);

impl Drop for Ash {
    fn drop(&mut self) {
        if self.0 > 0 {
            let mut kept = ManuallyDrop::new(Ash(self.0 - 1));
            black_box(&mut kept);
        }
    }
}

// Recursive: the same for the elements of an array of `MaybeUninit<Cinder>`, which the `unsafe`
// `MaybeUninit::assume_init_drop` drops in place.
struct Cinder(u32);

impl Drop for Cinder {
    fn drop(&mut self) {
        if self.0 > 0 {
            let mut kept = [MaybeUninit::new(Cinder(self.0 - 1))];
            black_box(&mut kept);
        }
    }
}

// Recursive: `black_box` takes a `ManuallyDrop<Soot>` by value, and could take the `Soot` out
// and drop it.
struct Soot(u32);

impl Drop for Soot {
    fn drop(&mut self) {
        if self.0 > 0 {
            black_box(ManuallyDrop::new(Soot(self.0 - 1)));
        }
    }
}

// Recursive: behind a shared reference, a `*mut` still writes, since a copy of it does, so the
// `Flint`s behind the pointer that `Striker` holds count as dropped there.
struct Flint(u32);

struct Striker {
    flints: *mut [Flint; 1],
}

impl Drop for Flint {
    fn drop(&mut self) {
        black_box(&Striker { flints: std::ptr::null_mut() });
    }
}

// Not recursive: a shared reference inside an argument passed by value reaches no `UnsafeCell`,
// so nothing behind it counts as dropped.
struct Lens(u32);

impl Drop for Lens {
    fn drop(&mut self) {
        if self.0 > 0 {
            let kept = ManuallyDrop::new(vec![Lens(self.0 - 1)]);
            black_box((&*kept,));
        }
    }
}

// Not recursive: behind a shared reference, a `&mut` gives shared access only, and the vector
// behind it holds no `UnsafeCell`.
struct Prism(u32);

impl Drop for Prism {
    fn drop(&mut self) {
        if self.0 > 0 {
            let none: &mut [Prism] = &mut [];
            peer(&none);
        }
    }
}

fn peer(prisms: &&mut [Prism]) {
    black_box(prisms);
}

fn main() {
    let _ember = Ember { cell: Box::leak(Box::new(RefCell::new(Vec::new()))) };
    let _coal = Coal(1);
    let _ash = Ash(1);
    let _cinder = Cinder(1);
    let _soot = Soot(1);
    let _flint = Flint(1);
    let _lens = Lens(1);
    let _prism = Prism(1);
}
