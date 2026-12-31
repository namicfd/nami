//! The exact cell averages of the Riemann problems of the Euler equations, called from outside
//! `reference`, as the viewer calls them.
//!
//! An integration test is a crate of its own, so this file compiles only while the function, its
//! types and their fields are public.

use base::index::CellCount;
use reference::euler::exact::{Riemann, Solution, State, exact_cell_averages};

// Goal: another crate can state a Riemann problem, evaluate its exact cell averages, and learn
// from the waves' speeds until when they hold on [0, 1) (exact-solution tier).
// Method: Sod's problem on 32 cells. At t = 0 the averages are the two states, with E = p/(γ − 1).
// At t = 1/4, by the wave speeds, cell 26 lies between the contact and the shock, where p, u and ρ
// round to the digits of Toro's Table 4.3, 0.30313, 0.92745 and 0.26557, with no tolerance.
#[test]
fn exact_euler_averages_are_callable_from_another_crate() {
    let gas = |density, pressure| State { density, velocity: [0.0; 3], pressure };
    let sod = Riemann { left: gas(1.0, 1.0), right: gas(0.125, 0.1), origin: 0.5 };
    let cells = CellCount::new(32);
    let [density, _, _, _, energy] = exact_cell_averages(sod, cells, 0.0);
    assert_eq!(density.len(), 32, "one average per cell");
    let heat: f64 = 1.4 - 1.0;
    for (cell, (mass, total)) in density.iter().zip(&energy).enumerate() {
        let expected = if cell < 16 { [1.0, 1.0 / heat] } else { [0.125, 0.1 / heat] };
        assert_eq!([*mass, *total].map(f64::to_bits), expected.map(f64::to_bits), "cell {cell}");
    }

    let time = 0.25;
    let [_, _, contact, shock, _] = Solution::new(sod).speeds().map(|speed| 0.5 + time * speed);
    assert!(contact < 26.0 / 32.0, "cell 26 lies behind the contact, at {contact}");
    assert!(27.0 / 32.0 < shock, "cell 26 lies ahead of the shock, at {shock}");
    let [mass, momentum, _, _, total] =
        exact_cell_averages(sod, cells, time).map(|averages| averages[26]);
    let speed = momentum / mass;
    let pressure = 0.4 * (total - 0.5 * momentum * speed);
    assert_eq!(format!("{pressure:.5}"), "0.30313", "p*");
    assert_eq!(format!("{speed:.5}"), "0.92745", "u*");
    assert_eq!(format!("{mass:.5}"), "0.26557", "ρ behind the shock");
}
