//! The tests of `super` at its edges: the names of the waves and the runs, the checks that a row
//! selects, the ceilings worked out again, errors exactly at a threshold and just past it, and runs
//! that break off. `crate::euler::tests` runs the checks on whole schemes.

use super::{
    Evolved, RESOLUTIONS, SmoothRun, SmoothWave, ceiling, error_ceiling, error_ceiling_on_averages,
    errors_of, order, smooth_checks,
};
use crate::checks::rusanov::{KeepsAverages, NegativePressure, Rusanov};
use crate::contract::{
    Boundary, EulerVariable, Limiter, Method, Properties, SspRungeKutta, System, euler_row,
};
use crate::euler::{EulerCheck, RiemannSolver, run_exact_check};
use crate::thresholds::{
    ERROR_CEILINGS_EULER_PLM, ERROR_RATIO_FIRST_ORDER, ERROR_RATIO_SECOND_ORDER,
    ERROR_RATIO_SECOND_ORDER_MINMOD, EULER_ENTROPY_ERROR_COEFFICIENT_HLLC,
    EULER_ENTROPY_ERROR_COEFFICIENT_HLLE, EULER_ENTROPY_ERROR_COEFFICIENT_LLF,
};

/// The method of a row of order 1.
const DONOR_CELL: Method = Method::DonorCellForwardEuler;

/// PLM with `limiter` and SSP-RK2.
fn plm(limiter: Limiter) -> Method {
    Method::Plm { limiter, integrator: SspRungeKutta::Two }
}

/// The properties of a periodic Euler row.
fn row(formal_order: u8, method: Method) -> Properties {
    assert!(formal_order >= 1, "a formal order is at least 1");
    assert_eq!(formal_order == 1, method == DONOR_CELL, "donor cell alone is of order 1");
    Properties {
        system: System::Euler,
        formal_order,
        monotone: false,
        tvd: false,
        well_balanced: false,
        method,
        boundaries: &[Boundary::Periodic],
    }
}

/// The exact averages of the entropy wave on `cells` cells at the end time, but for ρv = e N in the
/// first cell, with e the `error`. The exact ρv is 0, so they lie at the L1 distance e, with no
/// rounding, as N is a power of two.
fn entropy_averages(cells: u32, error: f64) -> Box<[f64]> {
    let mut rows = SmoothRun::new(SmoothWave::Entropy, cells).exact();
    let [_, _, across, _, _] = &mut rows;
    assert!(across.iter().all(|average| *average == 0.0), "the entropy wave has no ρv");
    across[0] = f64::from(cells) * error;
    let averages: Box<[f64]> = rows.iter().flat_map(|row| row.iter().copied()).collect();
    assert_eq!(averages.len(), 5 * rows[0].len(), "five variables");
    averages
}

/// Runs on the entropy wave that end with the L1 errors `errors`, coarsest first.
fn ended_with(errors: [f64; 3]) -> Evolved {
    let [coarse, middle, fine] = errors;
    assert!(errors.iter().all(|error| *error >= 0.0), "an L1 error is never negative");
    [(64, coarse), (128, middle), (256, fine)]
        .map(|(cells, error)| Ok(entropy_averages(cells, error)))
}

// Goal: an `ERROR` line names the wave and the run (`SmoothWave::label`, `SmoothRun::describe`).
// Method: the names and one whole description, typed out.
#[test]
fn a_run_is_described_by_its_wave_cells_time_and_axis() {
    let names = SmoothWave::ALL.map(SmoothWave::label);
    assert_eq!(names, ["entropy wave", "shear wave", "simple wave"], "the waves' names");
    let line = SmoothRun::new(SmoothWave::Shear, 128).describe();
    assert_eq!(line, "shear wave, N = 128, t = 0.25, along x", "the run");
}

// Goal: a row selects the order on every wave, and the ceiling on the entropy wave alone for order
// 1 and on every wave for order 2 (the M2 plan, Checks). Method: both lists, typed out.
#[test]
fn a_row_selects_the_checks_of_its_order() {
    let solver = RiemannSolver::Hlle;
    let (entropy, shear, simple) = (SmoothWave::Entropy, SmoothWave::Shear, SmoothWave::Simple);
    for (formal_order, method, bounded) in
        [(1, DONOR_CELL, vec![entropy]), (2, plm(Limiter::VanLeer), vec![entropy, shear, simple])]
    {
        let mut expected: Vec<EulerCheck> = vec![entropy, shear, simple]
            .into_iter()
            .map(|wave| EulerCheck::Order { wave, formal_order, method })
            .collect();
        expected.extend(bounded.into_iter().map(|wave| EulerCheck::ErrorCeiling {
            wave,
            formal_order,
            method,
            solver,
        }));
        let selected = smooth_checks(&row(formal_order, method), solver);
        assert_eq!(&*selected, &*expected, "the checks of order {formal_order}");
        let on_waves = selected.iter().all(|check| check.wave().is_some());
        assert!(on_waves, "each check of order {formal_order} reads the runs on a wave");
    }
}

// Goal: the error of each run is the L1 distance of its averages to the exact ones. Method: errors
// that are 0 or a power of two, put into the exact averages; and a run that broke off, whose
// message the errors pass on.
#[test]
fn the_errors_are_the_distances_to_the_exact_averages() {
    let expected = [0.5, 0.125, 0.0];
    let errors = errors_of(SmoothWave::Entropy, &ended_with(expected)).expect("finite averages");
    assert_eq!(errors, [(64, 0.5), (128, 0.125), (256, 0.0)], "coarsest first");
    let [coarse, _, fine] = ended_with(expected);
    let broken = errors_of(SmoothWave::Entropy, &[coarse, Err("broke off".into()), fine]);
    assert_eq!(broken, Err("broke off".into()), "the message of the run that failed");
}

// Goal: a pair of errors exactly at the least ratio passes, and one just below it fails, for each
// ratio, which the finest pair alone decides (`super::order`). Method: e on 256 cells is 2⁻¹⁰, so
// the ratio's product with it is exact, and the error on 128 cells is that product or the number
// below it. On 64 cells it is 0, which a ratio of the coarsest pair would fail.
#[test]
fn errors_exactly_at_the_least_ratio_pass() {
    let fine = 1.0 / 1024.0;
    for (formal_order, method, ratio) in [
        (1, DONOR_CELL, ERROR_RATIO_FIRST_ORDER),
        (2, plm(Limiter::Minmod), ERROR_RATIO_SECOND_ORDER_MINMOD),
        (2, plm(Limiter::VanLeer), ERROR_RATIO_SECOND_ORDER),
        (2, plm(Limiter::MonotonizedCentral), ERROR_RATIO_SECOND_ORDER),
    ] {
        let judge = |coarse: f64| {
            let mut ended = Some(ended_with([0.0, coarse, fine]));
            order::<Rusanov<KeepsAverages>>(SmoothWave::Entropy, formal_order, method, &mut ended)
        };
        let least = ratio * fine;
        assert_eq!(judge(least), Ok(()), "{method}: exactly at the ratio");
        let message = judge(least.next_down()).expect_err("just below the ratio");
        let prefix = "entropy wave: L1 errors ";
        assert!(message.starts_with(prefix), "{method}: it names the wave: {message}");
        let end = format!("their ratio is below 2^(p − δ) = {ratio}");
        assert!(message.ends_with(&end), "{method}: and the ratio: {message}");
    }
}

// Goal: the ceiling of order 1 on the entropy wave is 3/2 of the derived leading error, K/N, with
// the K of the flux, and there is none on the other waves, or for a method or an order that the
// table does not hold (ADR-0007). Method: N times the ceiling is 3/2 K, with no rounding of its
// own, as N is a power of two.
#[test]
fn the_order_one_ceiling_is_the_derived_one() {
    for (solver, leading) in [
        (RiemannSolver::Llf, EULER_ENTROPY_ERROR_COEFFICIENT_LLF),
        (RiemannSolver::Hlle, EULER_ENTROPY_ERROR_COEFFICIENT_HLLE),
        (RiemannSolver::Hllc, EULER_ENTROPY_ERROR_COEFFICIENT_HLLC),
    ] {
        for cells in RESOLUTIONS {
            let run = SmoothRun::new(SmoothWave::Entropy, cells);
            let found = error_ceiling(run, 1, DONOR_CELL, solver).map(|most| {
                assert!(most > 0.0, "a ceiling is positive");
                f64::from(cells) * most
            });
            assert_eq!(found, Some(1.5 * leading), "{solver:?}, N = {cells}");
            for wave in [SmoothWave::Shear, SmoothWave::Simple] {
                let other = error_ceiling(SmoothRun::new(wave, cells), 1, DONOR_CELL, solver);
                assert_eq!(other, None, "{solver:?}, {wave:?}: none is derived");
            }
            for (formal_order, method) in
                [(2, DONOR_CELL), (1, plm(Limiter::Minmod)), (3, plm(Limiter::Minmod))]
            {
                let other = error_ceiling(run, formal_order, method, solver);
                assert_eq!(other, None, "{method} of order {formal_order} has none");
            }
        }
    }
}

// Goal: the ceiling of each PLM row on each wave is the row's own measured coefficient over N².
// Method: N² times the ceiling is the coefficient, with no rounding, for every row of the table,
// each of which has another limiter, Riemann solver or integrator.
#[test]
fn the_order_two_ceilings_are_those_of_the_row() {
    for (place, own) in ERROR_CEILINGS_EULER_PLM.iter().enumerate() {
        let (limiter, solver, integrator) = (own.limiter, own.solver, own.integrator);
        let first = ERROR_CEILINGS_EULER_PLM.iter().position(|other| {
            (other.limiter, other.solver, other.integrator) == (limiter, solver, integrator)
        });
        assert_eq!(first, Some(place), "one row for {limiter:?}, {solver:?} and {integrator:?}");
        let method = Method::Plm { limiter, integrator };
        for (wave, coefficient) in [
            (SmoothWave::Entropy, own.entropy),
            (SmoothWave::Shear, own.shear),
            (SmoothWave::Simple, own.simple),
        ] {
            for cells in RESOLUTIONS {
                let found = error_ceiling(SmoothRun::new(wave, cells), 2, method, solver)
                    .map(|most| most * f64::from(cells) * f64::from(cells));
                assert_eq!(found, Some(coefficient), "{method}, {solver:?}, {wave:?}, N = {cells}");
            }
        }
    }
}

// Goal: an error exactly at the ceiling passes and the next number above it fails, at each N alone.
// Method: donor cell with HLLC on the entropy wave, whose ceiling is 3/2 K/N. The runs are exact
// but at one N, where the error is the ceiling or the number above it; the public check judges that
// run as the scheme's check does.
#[test]
fn an_error_exactly_at_the_ceiling_passes() {
    let (wave, solver) = (SmoothWave::Entropy, RiemannSolver::Hllc);
    let check = EulerCheck::ErrorCeiling { wave, formal_order: 1, method: DONOR_CELL, solver };
    for (place, cells) in RESOLUTIONS.into_iter().enumerate() {
        let most = 1.5 * EULER_ENTROPY_ERROR_COEFFICIENT_HLLC / f64::from(cells);
        let judge = |error: f64| {
            let mut errors = [0.0; 3];
            errors[place] = error;
            let outcome = ceiling(check, wave, &ended_with(errors));
            let averages = entropy_averages(cells, error);
            let rows = EulerVariable::ALL.map(|variable| euler_row(&averages, variable));
            let run = SmoothRun::new(wave, cells);
            let public = error_ceiling_on_averages(&row(1, DONOR_CELL), solver, run, rows);
            assert_eq!(public, outcome, "N = {cells}: the two entries agree");
            outcome
        };
        assert_eq!(judge(most), Ok(()), "N = {cells}: exactly at the ceiling");
        let failure = judge(most.next_up()).expect_err("just above the ceiling");
        assert_eq!(failure.check, check, "it fails as itself: {failure}");
        let prefix = format!("entropy wave, N = {cells}, t = 0.25, along x: L1 error ");
        assert!(failure.message.starts_with(&prefix), "it names the run: {failure}");
    }
}

// Goal: averages that are missing or not finite fail with the run, and with their count or the
// cell, not with a panic (`SmoothRun::error`). Method: the exact averages with the last density cut
// off, and with the energy of cell 3 infinite; the second also among the runs of the order and the
// ceiling.
#[test]
fn averages_that_are_missing_or_not_finite_are_failures() {
    let run = SmoothRun::new(SmoothWave::Entropy, 64);
    let mut exact = run.exact();
    let slices = exact.each_ref().map(|row| &**row);
    assert_eq!(run.error(slices), Ok(0.0), "the exact averages");
    let [density, along_x, along_y, along_z, energy] = slices;
    let short = run.error([&density[..63], along_x, along_y, along_z, energy]);
    let described = "entropy wave, N = 64, t = 0.25, along x: ";
    let missing = format!("{described}63 averages of the {}, not 64", EulerVariable::Density);
    assert_eq!(short, Err(missing), "a density is missing");

    exact[4][3] = f64::INFINITY;
    let infinite = format!("{described}the {} of cell 3 is inf", EulerVariable::Energy);
    assert_eq!(run.error(exact.each_ref().map(|row| &**row)), Err(infinite.clone()), "cell 3");
    let [_, middle, fine] = ended_with([0.0; 3]);
    let ended = [Ok(exact.iter().flat_map(|row| row.iter().copied()).collect()), middle, fine];
    let (wave, solver) = (SmoothWave::Entropy, RiemannSolver::Llf);
    let check = EulerCheck::ErrorCeiling { wave, formal_order: 1, method: DONOR_CELL, solver };
    let failure = ceiling(check, wave, &ended).expect_err("the ceiling reads the first run");
    assert_eq!((failure.check, &failure.message), (check, &infinite), "the ceiling");
    let ordered = order::<Rusanov<KeepsAverages>>(wave, 1, DONOR_CELL, &mut Some(ended));
    assert_eq!(ordered, Err(infinite), "the order");
}

// Goal: a run that leaves an inadmissible state ends the order and the ceiling with their failure,
// not with a panic (`super::run_smooth_check`, Errors). Method: the control whose first cell has a
// negative pressure after its first step; the message names the cell.
#[test]
fn a_run_that_breaks_off_is_a_failure_of_its_check() {
    let (wave, formal_order, method) = (SmoothWave::Entropy, 1, DONOR_CELL);
    let solver = RiemannSolver::Llf;
    for check in [
        EulerCheck::Order { wave, formal_order, method },
        EulerCheck::ErrorCeiling { wave, formal_order, method, solver },
    ] {
        let failure = run_exact_check::<Rusanov<NegativePressure>>(check)
            .expect_err("a negative pressure is not admissible");
        assert_eq!(failure.check, check, "it fails as the check that ran");
        let found = failure.message.contains("the pressure of cell 0 is -");
        assert!(found, "the message names the cell: {failure}");
    }
}
