// UI test for `nami_unbounded_for`: every `for` over an endless iterator the lint must catch,
// and the bounded loops it must leave alone.

use std::iter::{from_fn, once, repeat, repeat_n, repeat_with, successors};

// Fires: the two examples of issue #33, an iterator bound to a variable first.
fn repeat_in_a_variable() -> f64 {
    let mut total = 0.0;
    let values = core::iter::repeat(1.0);
    for value in values {
        total = value;
    }
    total
}

fn step_by_in_a_variable() -> u32 {
    let mut last = 0;
    let steps = (0_u32..).step_by(2);
    for step in steps {
        last = step;
    }
    last
}

// Fires: an endless iterator returned by a function, by name and as `impl Iterator`.
fn counter() -> std::ops::RangeFrom<u32> {
    0..
}

fn ones() -> impl Iterator<Item = u32> {
    repeat(1)
}

// The caller sees only `<impl IntoIterator as IntoIterator>::IntoIter`.
fn counted() -> impl IntoIterator<Item = u32> {
    0..
}

// Silent where it is used: an `impl IntoIterator` that ends.
fn few() -> impl IntoIterator<Item = u32> {
    [1, 2]
}

// The hidden type of this `impl Iterator` is a projection of `T` until `T` is known.
fn wrap<T: IntoIterator<Item = u32>>(values: T) -> impl Iterator<Item = u32> {
    values.into_iter().map(|value| value + 1)
}

fn from_returns() -> u32 {
    let mut last = 0;
    for count in counter() {
        last = count;
    }
    for one in ones() {
        last = one;
    }
    for count in wrap(0_u32..) {
        last = count;
    }
    for count in counted() {
        last = count;
    }
    last
}

// Fires: an endless iterator passed in as an argument of a concrete type, or by `&mut`.
fn from_an_argument(values: std::iter::Cycle<std::slice::Iter<'_, u32>>) -> u32 {
    let mut last = 0;
    for &value in values {
        last = value;
    }
    last
}

fn by_mutable_reference(values: &mut std::iter::Repeat<u32>) -> u32 {
    let mut last = 0;
    for value in values {
        last = value;
    }
    last
}

// Fires: an endless iterator held in a field.
struct Stream {
    values: std::iter::Successors<u32, fn(&u32) -> Option<u32>>,
}

fn from_a_field(stream: &mut Stream) -> u32 {
    let mut last = 0;
    for value in &mut stream.values {
        last = value;
    }
    last
}

// Fires: every source, bare or under adaptors that do not bound it. Each is bound to a variable
// first, which the syntax rule does not follow.
fn every_source(numbers: &[u32]) -> u32 {
    let mut last = 0;
    let mapped = repeat_with(|| 1).map(|value| value + 1);
    for value in mapped {
        last = value;
    }
    let generated = from_fn(|| Some(1));
    for value in generated {
        last = value;
    }
    let followed = successors(Some(1_u32), |&value| Some(value));
    for value in followed {
        last = value;
    }
    let cycled = numbers.iter().cycle().enumerate();
    for (_, &value) in cycled {
        last = value;
    }
    let predicated = (1_u32..).take_while(|&value| value < 10);
    for value in predicated {
        last = value;
    }
    let chained = numbers.iter().copied().chain(repeat(1));
    for value in chained {
        last = value;
    }
    let boxed = Box::new(repeat(1));
    for value in boxed {
        last = value;
    }
    last
}

// Fires: a `zip` whose sides are both endless.
fn zip_of_endless() -> u32 {
    let mut last = 0;
    let both = (0_u32..).zip(repeat(1));
    for (left, right) in both {
        last = left + right;
    }
    last
}

// Fires: a chain of bounded iterators whose type is too large to walk (511 types).
fn too_large(numbers: &[u32]) -> u32 {
    let mut last = 0;
    let one = numbers.iter();
    let two = one.clone().chain(one);
    let four = two.clone().chain(two);
    let eight = four.clone().chain(four);
    let sixteen = eight.clone().chain(eight);
    let thirty_two = sixteen.clone().chain(sixteen);
    let sixty_four = thirty_two.clone().chain(thirty_two);
    let one_twenty_eight = sixty_four.clone().chain(sixty_four);
    // Silent at the cap: 255 types in the chain and one `Copied`, 256 in all.
    let at_the_cap = one_twenty_eight.clone().copied();
    for value in at_the_cap {
        last = value;
    }
    // Fires one past the cap: one `Map` more, 257 in all.
    let past_the_cap = one_twenty_eight.clone().copied().map(|value| value + 1);
    for value in past_the_cap {
        last = value;
    }
    let two_fifty_six = one_twenty_eight.clone().chain(one_twenty_eight);
    for &value in two_fifty_six.clone() {
        last = value;
    }
    // Silent: the same chain, ended with `take`.
    for &value in two_fifty_six.take(4) {
        last = value;
    }
    last
}

// Silent: `take`, also bound to a variable or under more adaptors.
fn taken() -> u32 {
    let mut last = 0;
    let limited = repeat(1).take(4);
    for value in limited {
        last = value;
    }
    for value in (0_u32..).step_by(2).take(4).map(|value| value + 1) {
        last = value;
    }
    for value in repeat(1).take(4).cycle().take(8) {
        last = value;
    }
    last
}

// Silent: a `zip` with a bounded side, on either side.
fn zipped(numbers: &[u32]) -> u32 {
    let mut last = 0;
    for (index, &value) in (0_u32..).zip(numbers) {
        last = index + value;
    }
    let counted = numbers.iter().zip(repeat(1));
    for (&value, one) in counted {
        last = value + one;
    }
    last
}

// Silent: ranges with an end, collections, `repeat_n` and `once`.
fn bounded(numbers: &[u32]) -> u32 {
    let mut last = 0;
    for value in wrap(vec![1, 2]) {
        last = value;
    }
    for value in few() {
        last = value;
    }
    for value in 0_u32..10 {
        last = value;
    }
    for value in 0_u32..=10 {
        last = value;
    }
    let range = 0_u32..10;
    for value in range.step_by(2) {
        last = value;
    }
    for &value in numbers {
        last = value;
    }
    for value in repeat_n(1, 4) {
        last = value;
    }
    for value in once(1).chain(numbers.iter().copied()) {
        last = value;
    }
    last
}

// Silent: a local iterator that ends, at a path that looks like the endless one in `core`.
mod iter {
    pub mod sources {
        pub struct Repeat {
            pub left: u32,
        }

        impl Iterator for Repeat {
            type Item = u32;

            fn next(&mut self) -> Option<u32> {
                self.left = self.left.checked_sub(1)?;
                Some(self.left)
            }
        }
    }
}

fn look_alike() -> u32 {
    let mut last = 0;
    let counted = iter::sources::Repeat { left: 4 };
    for value in counted {
        last = value;
    }
    last
}

// Silent: a `scan` over a bounded iterator, whose state happens to be an endless iterator.
fn scanned(numbers: &[u32]) -> u32 {
    let mut last = 0;
    let running = numbers.iter().scan(repeat(1), |ones, &value| ones.next().map(|one| one + value));
    for value in running {
        last = value;
    }
    last
}

// Silent: a generic iterator, whose type is not known here.
fn generic<I: Iterator<Item = u32>>(values: I) -> u32 {
    let mut last = 0;
    for value in values {
        last = value;
    }
    last
}

fn main() {
    let numbers = [1, 2, 3];
    let _unused = (
        repeat_in_a_variable as fn() -> f64,
        step_by_in_a_variable as fn() -> u32,
        from_returns as fn() -> u32,
        from_an_argument as fn(std::iter::Cycle<std::slice::Iter<'_, u32>>) -> u32,
        by_mutable_reference as fn(&mut std::iter::Repeat<u32>) -> u32,
        every_source as fn(&[u32]) -> u32,
        zip_of_endless as fn() -> u32,
        too_large as fn(&[u32]) -> u32,
        from_a_field as fn(&mut Stream) -> u32,
    );
    let _bounded = scanned(&numbers)
        + look_alike()
        + taken()
        + zipped(&numbers)
        + bounded(&numbers)
        + generic(numbers.iter().copied());
}
