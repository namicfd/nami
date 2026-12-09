// UI test for `nami_float_reduction`: the cap on the nodes that the selection exemption walks.
// Each closure is an argmin whose body block, its `if`, the `if`'s two blocks, the `match` and
// the `else` value are six nodes, and each arm of the `match` one more.

// Not reported: an argmin whose walk visits 63 nodes, one fewer than the cap.
fn fold_argmin_just_within_the_cap(values: &[f64], step: u32) -> f64 {
    values.iter().fold(f64::INFINITY, |best, &value| {
        if value - best < 0.0 {
            match step {
                0 => value,
                1 => value,
                2 => value,
                3 => value,
                4 => value,
                5 => value,
                6 => value,
                7 => value,
                8 => value,
                9 => value,
                10 => value,
                11 => value,
                12 => value,
                13 => value,
                14 => value,
                15 => value,
                16 => value,
                17 => value,
                18 => value,
                19 => value,
                20 => value,
                21 => value,
                22 => value,
                23 => value,
                24 => value,
                25 => value,
                26 => value,
                27 => value,
                28 => value,
                29 => value,
                30 => value,
                31 => value,
                32 => value,
                33 => value,
                34 => value,
                35 => value,
                36 => value,
                37 => value,
                38 => value,
                39 => value,
                40 => value,
                41 => value,
                42 => value,
                43 => value,
                44 => value,
                45 => value,
                46 => value,
                47 => value,
                48 => value,
                49 => value,
                50 => value,
                51 => value,
                52 => value,
                53 => value,
                54 => value,
                55 => value,
                _ => value,
            }
        } else {
            best
        }
    })
}

// Reported: an argmin whose walk visits 64 nodes, as many as the cap.
fn fold_argmin_at_the_cap(values: &[f64], step: u32) -> f64 {
    values.iter().fold(f64::INFINITY, |best, &value| {
        if value - best < 0.0 {
            match step {
                0 => value,
                1 => value,
                2 => value,
                3 => value,
                4 => value,
                5 => value,
                6 => value,
                7 => value,
                8 => value,
                9 => value,
                10 => value,
                11 => value,
                12 => value,
                13 => value,
                14 => value,
                15 => value,
                16 => value,
                17 => value,
                18 => value,
                19 => value,
                20 => value,
                21 => value,
                22 => value,
                23 => value,
                24 => value,
                25 => value,
                26 => value,
                27 => value,
                28 => value,
                29 => value,
                30 => value,
                31 => value,
                32 => value,
                33 => value,
                34 => value,
                35 => value,
                36 => value,
                37 => value,
                38 => value,
                39 => value,
                40 => value,
                41 => value,
                42 => value,
                43 => value,
                44 => value,
                45 => value,
                46 => value,
                47 => value,
                48 => value,
                49 => value,
                50 => value,
                51 => value,
                52 => value,
                53 => value,
                54 => value,
                55 => value,
                56 => value,
                _ => value,
            }
        } else {
            best
        }
    })
}

fn main() {}
