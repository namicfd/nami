// UI test for `nami_recursion`: drops in functions that call themselves with a generic argument
// that grows with every call. The search instantiates them with ever larger types, so the
// values they drop hold ever more types, and the lint must report them, not crash or flood the
// output with the compiler's own overflow errors.

// Recursive: every call wraps the value in 28 more types, so the value that `widen` drops holds
// more types than the drop walk's bound long before the search reaches its depth bound.
macro_rules! wrappers {
    ($($name:ident),*) => {
        $(struct $name<W>(Option<W>);)*

        struct Fan<W>($($name<W>),*);

        fn fan<W>(value: W) -> Fan<W> {
            let mut slot = Some(value);
            Fan($($name(slot.take())),*)
        }
    };
}

wrappers!(
    A0, A1, A2, A3, A4, A5, A6, A7, A8, A9, B0, B1, B2, B3, B4, B5, B6, B7, B8, B9, C0, C1, C2, C3,
    C4, C5, C6, C7
);

fn widen<T>(n: u32, value: T) {
    if n > 0 {
        widen(n - 1, fan(value));
    }
}

fn start_widen() {
    widen(3, String::new());
}

// Recursive: every call nests the value one `Option` deeper. The value needs dropping, so the
// walk meets types nested deeper than the compiler's recursion limit.
fn deeper<T>(value: T, n: u32) {
    if n > 0 {
        deeper(Some(value), n - 1);
    }
}

fn start_deeper() {
    deeper(String::new(), 3);
}

fn main() {
    start_widen();
    start_deeper();
}
