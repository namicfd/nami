// UI test for `nami_same_type_params` on structs of two or more fields: two neighbours of one
// struct whose fields are all scalars fire, with its generic arguments put in, so `Range<u32>`
// does; distinct structs, a struct with a field that is not a scalar, a struct of newtypes and a
// struct with no field do not.

use std::ops::Range;

#[derive(Clone, Copy)]
struct Interval {
    start: f64,
    end: f64,
}

#[derive(Clone, Copy)]
struct Span<T> {
    start: T,
    end: T,
}

#[derive(Clone, Copy)]
struct Index(u32);

#[derive(Clone, Copy)]
struct CellEdges {
    left: f64,
    right: f64,
}

#[derive(Clone, Copy)]
struct PulseEdges {
    start: f64,
    end: f64,
}

#[derive(Clone, Copy)]
struct Weighted {
    weight: f64,
    values: [f64; 2],
}

#[derive(Clone, Copy)]
struct Marker;

// Each signature here has neighbours that a caller can swap: a struct passed twice is no fix.
fn overlap(cell: Interval, pulse: Interval) -> f64 {
    cell.end.min(pulse.end) - cell.start.max(pulse.start)
}

fn rows_of(along_y: Range<u32>, along_z: Range<u32>) -> u32 {
    along_y.end * along_z.end
}

fn spans(first: Span<i32>, second: Span<i32>) -> i32 {
    second.end - first.start
}

// Nothing here has two swappable neighbours.
fn distinct(cell: CellEdges, pulse: PulseEdges) -> f64 {
    cell.right.min(pulse.end) - cell.left.max(pulse.start)
}

fn mixed_fields(low: Weighted, high: Weighted) -> f64 {
    high.weight * high.values[0] - low.weight * low.values[1]
}

fn newtype_fields(low: Span<Index>, high: Span<Index>) -> u32 {
    high.end.0 - low.start.0
}

fn no_fields(first: Marker, second: Marker) -> usize {
    size_of_val(&first) + size_of_val(&second)
}

fn main() {
    let interval = Interval { start: 0.0, end: 1.0 };
    let _ = overlap(interval, interval) + f64::from(rows_of(0..2, 0..3));
    let _ = spans(Span { start: 1, end: 2 }, Span { start: 0, end: 4 });
    let cell = CellEdges { left: 0.0, right: 1.0 };
    let _ = distinct(cell, PulseEdges { start: 0.5, end: 2.0 });
    let weighted = Weighted { weight: 1.0, values: [1.0, 2.0] };
    let _ = mixed_fields(weighted, weighted);
    let index = Span { start: Index(0), end: Index(2) };
    let _ = newtype_fields(index, index) as usize + no_fields(Marker, Marker);
}
