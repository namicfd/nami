// UI test for `nami_unbounded_for`: a long chain of adaptors that hold closures. The walk counts
// only the iterators an adaptor holds, not its closures, so the chain stays within the bound of
// 256 types. The compiler needs a higher recursion limit to check a chain this long.
#![recursion_limit = "256"]

macro_rules! mapped8 {
    ($iterator:expr) => {
        $iterator
            .map(|item| item)
            .map(|item| item)
            .map(|item| item)
            .map(|item| item)
            .map(|item| item)
            .map(|item| item)
            .map(|item| item)
            .map(|item| item)
    };
}

macro_rules! mapped64 {
    ($iterator:expr) => {
        mapped8!(mapped8!(mapped8!(mapped8!(mapped8!(mapped8!(mapped8!(mapped8!($iterator))))))))
    };
}

// Silent: 128 `map`s over a range with an end, 129 iterators to walk. With their closures, the
// chain would hold 257 types.
fn mapped_128_times() -> u32 {
    let mut last = 0;
    for value in mapped64!(mapped64!(0_u32..10)) {
        last = value;
    }
    last
}

fn main() {
    let _last = mapped_128_times();
}
