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

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;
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

/// Counts one allocation or deallocation, as `counter` says, on this thread.
///
/// With native thread-locals, `try_with` cannot fail for a const-initialised key without a
/// destructor. The `else` is defensive, for a target where the key lives in OS storage: there
/// it fails only while the thread shuts down, after its last `assert_no_allocations` call has
/// returned, and the event goes uncounted, because an allocator must not panic.
fn record(counter: &'static LocalKey<Cell<u64>>) {
    let Ok(()) = counter.try_with(|count| count.set(count.get() + 1)) else {
        return;
    };
}

#[expect(unsafe_code, reason = "a global allocator must implement the unsafe GlobalAlloc trait")]
// SAFETY: every method forwards to `System` with the caller's layout and pointer unchanged, so
// the `GlobalAlloc` contract holds exactly when it holds for `System`. Counting touches only a
// thread-local `Cell` and never allocates. `realloc` is the trait's default, which allocates the
// new block through `alloc`, so a reallocation is counted once, then copies and frees the old
// block through `dealloc`. A forwarding `realloc` could pass `System` a wrong size, which no
// native test sees; the default has no size of ours to get wrong.
unsafe impl GlobalAlloc for CountingAllocator {
    // #[gamma::skip(call_result.default, reason = "for record(..): it still runs and returns ()")]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record(&ALLOCATIONS);
        // SAFETY: forwarded unchanged; the caller upholds `GlobalAlloc::alloc`'s contract.
        unsafe { System.alloc(layout) }
    }

    // #[gamma::skip(call_result.default, reason = "for record(..): it still runs and returns ()")]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record(&ALLOCATIONS);
        // SAFETY: forwarded unchanged; the caller upholds `GlobalAlloc::alloc_zeroed`'s contract.
        unsafe { System.alloc_zeroed(layout) }
    }

    // #[gamma::skip(call_result.default, reason = "for record(..): it still runs and returns ()")]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        record(&DEALLOCATIONS);
        // SAFETY: forwarded unchanged; the caller upholds `GlobalAlloc::dealloc`'s contract.
        unsafe { System.dealloc(ptr, layout) }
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
/// It takes the count rather than reading it, so that a test can check its exact value: std's
/// start-up code frees memory on a new thread before the thread's own code runs, as often as
/// std's version does, so a count since the thread started has no known value. A call made only
/// to reset the count is a use, so the result is not `#[must_use]`. Meaningful only in a binary
/// whose global allocator is [`CountingAllocator`].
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
