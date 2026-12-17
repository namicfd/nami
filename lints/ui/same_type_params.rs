// UI test for `nami_same_type_params`: neighbouring parameters of the same scalar type, newtype
// or struct of scalars fire, in free functions, inherent methods and trait definitions; distinct
// types, references, slices, generics, non-neighbours, trait impls and documented symmetric
// functions with one pair do not.

use std::ops::Sub;

#[derive(Clone, Copy)]
struct Count(u32);

#[derive(Clone, Copy)]
struct Length {
    metres: f64,
}

#[derive(Clone, Copy)]
struct Pair(u32, u32);

struct View<'a>(&'a [f64]);

type Seconds = f64;

// Each signature here has neighbours that a caller can swap.
fn floats(width: f64, height: f64) -> f64 {
    width / height
}

fn integers(first: u32, last: u32) -> u32 {
    last - first
}

fn signed(offset: i64, shift: i64) -> i64 {
    offset - shift
}

fn flags(verbose: bool, strict: bool) -> bool {
    verbose && !strict
}

fn three(along_x: u8, along_y: u8, along_z: u8) -> u8 {
    along_x - along_y - along_z
}

fn newtypes(interior: Count, ghosts: Count) -> u32 {
    interior.0 - ghosts.0
}

fn named_newtypes(start: Length, end: Length) -> f64 {
    end.metres - start.metres
}

fn wide(low: Pair, high: Pair) -> u32 {
    high.0 - low.1
}

fn aliased(elapsed: Seconds, step: f64) -> f64 {
    elapsed / step
}

fn single(_: f32, scale: f32) -> f32 {
    scale
}

impl Count {
    fn take(self, other: Self) -> u32 {
        self.0 - other.0
    }

    fn between(&self, low: u32, high: u32) -> bool {
        low <= self.0 && self.0 < high
    }
}

trait Window {
    fn shift(&self, origin: u32, target: u32) -> u32;

    fn scaled(&self, numerator: u64, denominator: u64) -> u64 {
        numerator / denominator
    }
}

/// `# Symmetric` heading without a line under it opts nothing out.
///
/// # Symmetric
fn unexplained(left: f64, right: f64) -> f64 {
    left.min(right)
}

// Lifetimes are erased before the types are compared.
fn elided(head: View<'_>, tail: View<'_>) -> usize {
    head.0.len() + tail.0.len()
}

fn lifetimes<'a, 'b>(head: View<'a>, tail: View<'b>) -> usize {
    head.0.len() - tail.0.len()
}

// Early-bound lifetimes, here bound by the `where` clause, are erased too.
fn early<'a, 'b>(head: View<'a>, tail: View<'b>) -> usize
where
    'a: 'b,
{
    head.0.len() * tail.0.len()
}

/// A `# Symmetric` section covers a function with one pair only: both pairs here fire.
///
/// # Symmetric
///
/// The sum of `first` and `second` does not depend on their order.
fn mixed(first: u32, second: u32, low: f64, high: f64) -> f64 {
    f64::from(first + second) * (high - low)
}

// Nothing here has two swappable neighbours.
fn distinct(count: u32, width: f64, flag: bool) -> f64 {
    if flag { width } else { f64::from(count) }
}

fn apart(low: f64, count: u32, high: f64) -> f64 {
    (high - low) / f64::from(count)
}

fn references(first: &u32, last: &u32) -> u32 {
    *last - *first
}

fn slices(values: &[f64], weights: &[f64]) -> usize {
    values.len() + weights.len()
}

fn arrays(low: [u32; 2], high: [u32; 2]) -> u32 {
    high[0] - low[0]
}

fn tuples(low: (u32, u32), high: (u32, u32)) -> u32 {
    high.0 - low.0
}

fn generic<T: Sub<Output = T>>(minuend: T, subtrahend: T) -> T {
    minuend - subtrahend
}

fn one(value: u32) -> u32 {
    value
}

impl Sub for Count {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self {
        Self(self.0 - rhs.0)
    }
}

impl Window for Count {
    fn shift(&self, origin: u32, target: u32) -> u32 {
        self.0 + target - origin
    }
}

/// The larger of `left` and `right`.
///
/// # Symmetric
///
/// The larger of two values does not depend on their order.
fn larger(left: f64, right: f64) -> f64 {
    left.max(right)
}

fn main() {
    let count = Count(3);
    let length = Length { metres: 1.0 };
    let _ = floats(1.0, 2.0) + named_newtypes(length, length) + aliased(1.0, 2.0);
    let _ = integers(1, 2) + newtypes(count, count) + count.take(count) + count.shift(1, 2);
    let _ = signed(1, 2) + i64::from(three(3, 1, 1)) + i64::from(flags(true, false));
    let _ = single(1.0, 2.0) + 1.0;
    let _ = count.between(1, 4) && count.scaled(4, 2) == 2;
    let _ = unexplained(1.0, 2.0) + larger(1.0, 2.0) + distinct(1, 2.0, true) + apart(0.0, 2, 1.0);
    let _ = references(&1, &2) + slices(&[1.0], &[2.0]) as u32 + arrays([1, 2], [3, 4]);
    let _ = tuples((1, 2), (3, 4)) + wide(Pair(1, 2), Pair(3, 4)) + generic(4, 1) + one(1);
    let values = [1.0, 2.0];
    let _ = elided(View(&values), View(&values)) + lifetimes(View(&values), View(&values));
    let _ = early(View(&values), View(&values));
    let _ = mixed(1, 2, 0.0, 1.0);
    let _ = (count - count).0;
}
