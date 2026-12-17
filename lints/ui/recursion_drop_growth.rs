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
    Layer0, Layer1, Layer2, Layer3, Layer4, Layer5, Layer6, Layer7, Layer8, Layer9, Layer10,
    Layer11, Layer12, Layer13, Layer14, Layer15, Layer16, Layer17, Layer18, Layer19, Layer20,
    Layer21, Layer22, Layer23, Layer24, Layer25, Layer26, Layer27
);

fn widen<T>(depth: u32, value: T) {
    if depth > 0 {
        widen(depth - 1, fan(value));
    }
}

fn start_widen() {
    widen(3, String::new());
}

// Recursive: every call nests the value one `Option` deeper. The value needs dropping, so the
// walk meets types nested deeper than the compiler's recursion limit.
fn deeper<T>(value: T, depth: u32) {
    if depth > 0 {
        deeper(Some(value), depth - 1);
    }
}

fn start_deeper() {
    deeper(String::new(), 3);
}

// Recursive: every call deepens a projection, until the compiler gives up normalizing the type
// of the value that `climb` drops. The walk then fails closed: the drops of that value are not
// known, so the caller is reported, not passed.
trait Grow {
    type Out;
}

impl Grow for u8 {
    type Out = u8;
}

impl<T: Grow> Grow for Option<T> {
    type Out = Option<T::Out>;
}

fn climb<T: Grow>(depth: u32, value: T) {
    let _held: Option<T::Out> = None;
    if depth > 0 {
        climb(depth - 1, Some(value));
    }
}

fn start_climb() {
    climb(3, 0_u8);
}

fn main() {
    start_widen();
    start_deeper();
    start_climb();
}
