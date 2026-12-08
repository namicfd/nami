// UI test for `nami_recursion`: the bound on the instances that the search from one function
// expands. Each `level` function calls the one below it with two longer arguments, so a call of
// `level10` reaches 2,047 instances, the function itself and every `level` below it.

fn level0<T>() {}

fn level1<T>() {
    level0::<(T, u8)>();
    level0::<(T, u16)>();
}

fn level2<T>() {
    level1::<(T, u8)>();
    level1::<(T, u16)>();
}

fn level3<T>() {
    level2::<(T, u8)>();
    level2::<(T, u16)>();
}

fn level4<T>() {
    level3::<(T, u8)>();
    level3::<(T, u16)>();
}

fn level5<T>() {
    level4::<(T, u8)>();
    level4::<(T, u16)>();
}

fn level6<T>() {
    level5::<(T, u8)>();
    level5::<(T, u16)>();
}

fn level7<T>() {
    level6::<(T, u8)>();
    level6::<(T, u16)>();
}

fn level8<T>() {
    level7::<(T, u8)>();
    level7::<(T, u16)>();
}

fn level9<T>() {
    level8::<(T, u8)>();
    level8::<(T, u16)>();
}

fn level10<T>() {
    level9::<(T, u8)>();
    level9::<(T, u16)>();
}

fn leaf() {}

// Not reported: 2,048 instances, `within_the_bound` itself and the tree, as many as the bound.
fn within_the_bound() {
    level10::<u8>();
}

// Reported: 2,049 instances, one more than the bound.
fn past_the_bound() {
    level10::<u8>();
    leaf();
}

fn main() {}
