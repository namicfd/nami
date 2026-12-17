// UI test for `nami_recursion`: closures that capture a field, not the whole variable (#185).
// Since edition 2021, a closure captures only the places it uses. A `move` closure that reads a
// `Copy` field of a value copies that field, and the value stays in the function, which drops it
// there. The UI cases are compiled in edition 2024, as nami is; in edition 2015 the closure
// would capture the whole value, and the function would drop nothing.

// Recursive: `stub` drops the `Stub` whose field its closure copied, and `Stub::drop` calls
// `stub` again.
struct Stub(u32);

impl Drop for Stub {
    fn drop(&mut self) {
        if self.0 > 0 {
            let held = stub(self.0 - 1);
        }
    }
}

fn stub(depth: u32) -> impl Fn() -> u32 {
    let stub = Stub(depth);
    move || stub.0
}

fn main() {
    let _stub = Stub(1);
}
