//! Without the counting allocator, the guard fails instead of passing without checking.
//!
//! This test binary deliberately installs no `#[global_allocator]`, so the system allocator
//! serves it and no allocation is counted.

use std::hint::black_box;

use alloc_guard::assert_no_allocations;

// Goal: a binary that forgot the counting allocator fails loudly, with a message that says how to
// fix it, even when the guarded code allocates. Without the guard's probe the count would stay at
// zero and this allocation would pass.
#[test]
#[should_panic(expected = "install `alloc_guard::CountingAllocator`")]
fn the_guard_fails_without_the_counting_allocator() {
    let capacity = assert_no_allocations(|| black_box(Vec::<f64>::with_capacity(16)).capacity());
    unreachable!("the guard must panic, not return the capacity {capacity}");
}
