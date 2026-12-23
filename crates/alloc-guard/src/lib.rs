//! A counting global allocator for tests (ADR-0003, ADR-0014).
//!
//! nami allocates only during initialisation. This crate proves it: a test binary installs
//! [`CountingAllocator`] as its global allocator, and [`assert_no_allocations`] fails if the
//! code it runs allocates, reallocates or zero-allocates even once. It also fails in a binary
//! without the counting allocator, where no allocation would be seen.
//!
//! ```ignore
//! #[global_allocator]
//! static ALLOCATOR: alloc_guard::CountingAllocator = alloc_guard::CountingAllocator;
//!
//! let solver = Solver::init(&config);              // allocation is allowed here
//! alloc_guard::assert_no_allocations(|| {
//!     solver.step();                                 // and forbidden here
//! });
//! ```
//!
//! Counts are kept per thread, so tests running in parallel threads do not disturb each other.
//! This is the only crate in nami that may contain `unsafe` code (ADR-0014).
#![warn(
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc
)]
#![doc(test(attr(deny(warnings))))]

use core::alloc::{GlobalAlloc, Layout};
use core::cell::Cell;
use core::hint::black_box;
use std::alloc::System;
use std::thread::LocalKey;

thread_local! {
    // Const-initialised and without a destructor, so reading them never allocates.
    static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
    static DEALLOCATIONS: Cell<u64> = const { Cell::new(0) };
}

/// Global allocator that forwards to the system allocator and counts allocations and
/// deallocations per thread.
#[derive(Clone, Copy, Debug)]
pub struct CountingAllocator;

/// Counts one allocation or deallocation, as `counter` says, on this thread, and returns
/// `forwarded` unchanged: the block that `System` allocated, or the one about to be freed.
///
/// With native thread-locals, `try_with` cannot fail for a const-initialised key without a
/// destructor. Its error is handled anyway, for a target where the key lives in OS storage:
/// there it fails only while the thread shuts down, after its last `assert_no_allocations` call
/// has returned, and the event goes uncounted, because an allocator must not panic. Either way,
/// `forwarded` comes back.
fn record<T: Copy>(counter: &'static LocalKey<Cell<u64>>, forwarded: T) -> T {
    counter.try_with(|count| count.set(count.get() + 1)).map_or(forwarded, |()| forwarded)
}

#[expect(
    unsafe_code,
    reason = "a global allocator implements the unsafe GlobalAlloc trait (ADR-0014)"
)]
// SAFETY: every method forwards to `System` with the caller's layout and pointer unchanged, so
// the `GlobalAlloc` contract holds exactly when it holds for `System`. Counting touches only a
// thread-local `Cell` and never allocates. `realloc` is the trait's default, which allocates the
// new block through `alloc`, so a reallocation is counted once, then copies and frees the old
// block through `dealloc`. A forwarding `realloc` could pass `System` a wrong size, which no
// native test sees; the default has no size of ours to get wrong.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: forwarded unchanged; the caller upholds `GlobalAlloc::alloc`'s contract.
        record(&ALLOCATIONS, unsafe { System.alloc(layout) })
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: forwarded unchanged; the caller upholds `GlobalAlloc::alloc_zeroed`'s contract.
        record(&ALLOCATIONS, unsafe { System.alloc_zeroed(layout) })
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: forwarded unchanged; the caller upholds `GlobalAlloc::dealloc`'s contract.
        unsafe { System.dealloc(record(&DEALLOCATIONS, ptr), layout) }
    }
}

/// Number of allocations made on the current thread since it started.
///
/// Meaningful only in a binary whose global allocator is [`CountingAllocator`].
#[must_use]
pub fn allocations_on_this_thread() -> u64 {
    ALLOCATIONS.with(Cell::get)
}

/// Number of deallocations made on the current thread since the last call on it, or since it
/// started; the call resets the count to zero.
///
/// It takes the count rather than reading it because std's start-up code frees memory on a new
/// thread before the thread's own code runs, a number of times that std does not document and
/// that may change from one version to the next. A count since the thread started therefore
/// has no known value, and only a count since a known point, the last call, can be checked
/// exactly. A call made only to reset the count is a use, so the result is not `#[must_use]`.
/// Meaningful only in a binary whose global allocator is [`CountingAllocator`].
pub fn take_deallocations_on_this_thread() -> u64 {
    DEALLOCATIONS.with(Cell::take)
}

/// Runs `operation` and asserts that it did not allocate on this thread.
///
/// Use it around everything that runs after initialisation: a time step, a boundary fill, a
/// diagnostic reduction. It first checks that the binary counts allocations at all, so that a
/// test binary without [`CountingAllocator`] fails instead of passing without checking.
pub fn assert_no_allocations<R, Operation: FnOnce() -> R>(operation: Operation) -> R {
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    assert_counting_allocator_installed();
    let before = allocations_on_this_thread();
    let result = operation();
    let after = allocations_on_this_thread();
    assert!(after >= before, "allocation count never decreases");
    assert_eq!(after - before, 0, "allocated after init; allocate in init only (ADR-0003)");
    result
}

/// Makes one probe allocation and asserts that this thread's count rose by exactly one.
///
/// The count moves only when [`CountingAllocator`] is the binary's global allocator. Without
/// it, every count stays at zero and [`assert_no_allocations`] would pass whatever the code
/// allocates. `black_box` asks the optimiser, as a best effort that std does not guarantee, to
/// keep the allocation; were it removed anyway, the count would not rise and this check would
/// fail loudly rather than pass.
fn assert_counting_allocator_installed() {
    let before = allocations_on_this_thread();
    // #[gamma::skip(literal.int_increment, reason = "the probe's value is never read")]
    let probe = black_box(Box::new(0_u8));
    let after = allocations_on_this_thread();
    drop(probe);
    assert!(after >= before, "allocation count never decreases");
    assert_eq!(
        after - before,
        1,
        "allocations are not counted; install `alloc_guard::CountingAllocator` as this test \
         binary's `#[global_allocator]` (ADR-0003)"
    );
}
