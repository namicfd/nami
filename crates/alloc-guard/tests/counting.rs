//! The counting allocator sees allocations, and the guard rejects them.

use std::hint::black_box;
use std::thread;

use alloc_guard::{
    CountingAllocator, allocations_on_this_thread, assert_no_allocations,
    take_deallocations_on_this_thread,
};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

// Goal: a heap allocation on this thread increases the count by exactly one.
#[test]
fn allocations_are_counted() {
    let before = allocations_on_this_thread();
    let buffer: Vec<f64> = black_box(Vec::with_capacity(16));
    let after = allocations_on_this_thread();
    assert_eq!(after - before, 1);
    drop(buffer);
}

// Goal: a zeroed allocation, as `vec![0; n]` makes, increases the count by exactly one and
// hands out zeroed memory. Method: count around a `vec![0_u8; 16]` and read its bytes.
#[test]
fn zeroed_allocations_are_counted() {
    let before = allocations_on_this_thread();
    let buffer = black_box(vec![0_u8; 16]);
    let after = allocations_on_this_thread();
    assert_eq!(after - before, 1, "one zeroed allocation, counted once");
    assert!(buffer.iter().all(|byte| *byte == 0), "the memory is zeroed");
}

// Goal: freeing a block counts exactly one deallocation, and taking the count resets it.
// Method: take the count, drop a buffer, then take it twice.
#[test]
fn deallocations_are_counted() {
    let buffer: Vec<f64> = black_box(Vec::with_capacity(16));
    let _: u64 = take_deallocations_on_this_thread();
    drop(buffer);
    assert_eq!(take_deallocations_on_this_thread(), 1, "one deallocation, counted once");
    assert_eq!(take_deallocations_on_this_thread(), 0, "taking the count resets it");
}

// Goal: the count is the number of allocations since the thread started, so a thread that has
// not allocated yet reads zero. Method: read the count first thing on a new thread.
#[test]
fn a_new_thread_has_made_no_allocations() {
    let first = thread::scope(|scope| scope.spawn(allocations_on_this_thread).join())
        .expect("the new thread must not panic");
    assert_eq!(first, 0, "a new thread starts its count at zero");
}

// Goal: growing a buffer past its capacity, a reallocation, counts as one allocation and keeps
// the bytes. Under Miri, which the nightly runs, the reallocation goes through the counting
// allocator, and Miri checks the memory accesses of the copy that the default `realloc` makes.
#[test]
fn reallocations_are_counted() {
    let mut buffer: Vec<u8> = black_box(Vec::with_capacity(1));
    buffer.push(1);
    assert!(buffer.capacity() < 8, "eight bytes must not fit before the reallocation");
    let before = allocations_on_this_thread();
    buffer.extend_from_slice(black_box(&[2, 3, 4, 5, 6, 7, 8]));
    let after = allocations_on_this_thread();
    assert_eq!(after - before, 1, "one reallocation, counted once");
    assert_eq!(black_box(buffer), [1, 2, 3, 4, 5, 6, 7, 8], "the reallocation kept the bytes");
}

// Goal: allocation-free work passes the guard and returns its result.
#[test]
fn allocation_free_work_passes() {
    let values = [1.0_f64, 2.0, 3.0];
    let total = assert_no_allocations(|| black_box(values).iter().sum::<f64>());
    assert_eq!(total.to_bits(), 6.0_f64.to_bits());
}

// Goal: any allocation inside the guard fails the test with the ADR reference.
#[test]
#[should_panic(expected = "allocated after init")]
fn allocation_inside_the_guard_fails() {
    let capacity = assert_no_allocations(|| black_box(Vec::<f64>::with_capacity(16)).capacity());
    assert_eq!(capacity, 16, "unreachable: the guard panics first");
}
