//! The contract of a run in a box as the shared checks drive it: [`SteppedBox`] wraps a
//! [`BoxScheme`], which the check steps one step at a time, as `crate::checks::contracts` wraps the
//! 1D schemes.

use base::index::CellCount;

use super::systems::{Laws, Signal};
use super::{BoxProblem, BoxScheme, BoxSystem, Grid, Setting};
use crate::checks::contracts::{Contract, Reading, Total, Variable};
use crate::checks::invariants::conservation_per_step;
use crate::checks::steps::{Course, STEP_LIMIT, Stepwise, Stride, drive_through};
use crate::checks::{Check, Failure};
use crate::contract::{Axis, Boundary, Method, System};

/// The extent of a state along one axis, for the system of the scheme `S`.
type ExtentOf<S> = <<S as BoxScheme>::System as Laws>::Extent;

/// A scheme in a run with several active axes, which the check steps one step at a time.
#[derive(Debug)]
pub(crate) struct SteppedBox<S>
where
    S: BoxScheme,
    S::System: Laws,
{
    /// The scheme.
    scheme: S,
    /// The cells along each axis.
    grid: Grid,
    /// The system's constant, the boundary and the Courant number.
    setting: Setting,
    /// The current averages, the variables one after another in the global frame.
    averages: Box<[f64]>,
    /// The extent of the current averages along each of the system's axes.
    current: Box<[ExtentOf<S>]>,
    /// The extents of all the states the run has passed through, the initial one included.
    largest: Box<[ExtentOf<S>]>,
    /// Whether each total stays as it is ([`Laws::kept`]).
    kept: Box<[bool]>,
    /// The steps the check has driven: the calls of [`BoxScheme::step_toward`].
    driven: u32,
}

/// The extents of `averages` along each axis of the system `E`.
fn extents_of<E: Laws>(averages: &[f64], constant: f64) -> Box<[E::Extent]> {
    let extents: Box<[E::Extent]> =
        E::AXES.iter().map(|axis| E::extent(averages, *axis, constant)).collect();
    assert_eq!(extents.len(), E::AXES.len(), "each axis has its extent");
    assert!(extents.len() >= 2, "a box has several axes");
    extents
}

/// The averages of `scheme` on `grid`, one variable after another.
fn averages_of<S: BoxScheme>(scheme: &S, grid: Grid) -> Box<[f64]> {
    let averages: Box<[f64]> = S::System::VARIABLES
        .iter()
        .flat_map(|variable| {
            let row = scheme.cell_averages(*variable);
            assert_eq!(CellCount::from_usize(row.len()), grid.cells(), "a run keeps its cells");
            row.iter().copied()
        })
        .collect();
    assert!(!averages.is_empty(), "a run has at least one cell");
    averages
}

/// The scheme's wave-speed bound of a step ([`BoxScheme::wave_speed_max`]) along the axis where it
/// is the least above the speed that it must reach, with that speed.
#[derive(Clone, Copy, Debug)]
struct Tightest {
    /// The largest signal speed along the axis.
    signal: Signal,
    /// The scheme's wave-speed bound along it.
    bound: f64,
}

impl<S> SteppedBox<S>
where
    S: BoxScheme,
    S::System: Laws,
{
    /// The active axes, each with the largest signal speed of the current averages along it.
    fn signals(&self) -> Box<[(Axis, Signal)]> {
        let signals: Box<[(Axis, Signal)]> = S::System::AXES
            .iter()
            .zip(&self.current)
            .filter(|(axis, _)| self.grid.along(**axis) > 1)
            .map(|(axis, extent)| (*axis, S::System::signal(extent)))
            .collect();
        assert!(!signals.is_empty(), "a box has an active axis");
        assert!(signals.iter().all(|(_, signal)| signal.speed > 0.0), "sound moves along each");
        signals
    }

    /// The full step that the reference computes for `signals`, the least over the active axes a of
    /// ν / (Nₐ sₐ), and how far a correct scheme's may lie from it because its speeds differ by
    /// round-off: by the largest share that any axis' does, since a minimum of numbers that each
    /// move by at most a share moves by at most that share.
    fn full_step(&self, signals: &[(Axis, Signal)]) -> [f64; 2] {
        let (full, share) =
            signals.iter().fold((f64::INFINITY, 0.0), |(least, most), (axis, signal)| {
                let cells = f64::from(self.grid.along(*axis));
                let step = self.setting.courant / (cells * signal.speed);
                let share = signal.slack / signal.speed;
                (if step < least { step } else { least }, if share > most { share } else { most })
            });
        assert!(full > 0.0, "a full step moves time forward");
        assert!(share < 1.0, "round-off is a small share of a speed, not {share}");
        assert!(full.is_finite(), "every state has a signal speed, so its step is finite");
        [full, full * share]
    }

    /// Of the scheme's wave-speed bounds of the last step along each axis of `signals`, the one
    /// that is the least above its speed, less the speed's round-off. All are finite.
    fn tightest(&self, signals: &[(Axis, Signal)]) -> Tightest {
        let above = |found: &Tightest| found.bound - (found.signal.speed - found.signal.slack);
        let tightest = signals
            .iter()
            .map(|(axis, signal)| Tightest {
                signal: *signal,
                bound: self.scheme.wave_speed_max(*axis),
            })
            .reduce(|least, found| if above(&found) < above(&least) { found } else { least })
            .expect("a box has an active axis");
        assert!(tightest.bound.is_finite(), "the bounds were judged finite");
        assert!(tightest.signal.speed > 0.0, "sound moves along each axis");
        assert!(tightest.signal.slack >= 0.0, "round-off is a magnitude");
        tightest
    }
}

impl<S> Stepwise for SteppedBox<S>
where
    S: BoxScheme,
    S::System: Laws,
{
    const SPEED: &'static str = "max(|ū| + c)";

    fn step(&mut self, time: f64, check: Check, context: &str) -> Result<Stride, Failure> {
        assert!(self.driven < STEP_LIMIT, "a run takes at most STEP_LIMIT steps");
        let start = self.scheme.time();
        assert!(start < time, "a step is driven only toward a later time, {start} < {time}");
        let signals = self.signals();
        let [full, full_slack] = self.full_step(&signals);
        self.scheme.step_toward(time);
        self.driven += 1;
        let (end, bound, driven) = (self.scheme.time(), self.wave_speed(), self.driven);
        let averages = averages_of(&self.scheme, self.grid);
        let fail = |found: Check, phrase: &str| {
            let message = format!("{context}, in {check} after step {driven}: {phrase}");
            Err(Failure { check: found, message })
        };
        if let Some(phrase) = Self::non_finite(&Reading { averages: &averages, end, bound }) {
            return fail(Check::Finite, &phrase);
        }
        let constant = self.setting.constant;
        if let Some(phrase) = S::System::inadmissible_cell(&averages, constant) {
            return fail(Check::Admissible, &phrase);
        }
        self.averages = averages;
        self.current = extents_of::<S::System>(&self.averages, constant);
        self.largest = self
            .largest
            .iter()
            .zip(&self.current)
            .map(|(own, new)| S::System::joined([own, new]))
            .collect();
        let steps = self.scheme.steps();
        let Tightest { signal: Signal { speed, slack: speed_slack }, bound: least } =
            self.tightest(&signals);
        Ok(Stride { speed, speed_slack, full, full_slack, start, end, bound: least, steps, driven })
    }

    fn time(&self) -> f64 {
        let time = self.scheme.time();
        assert!(time.is_finite(), "a run's time is finite, as each step checks");
        assert!(time >= 0.0, "a run starts at time 0");
        time
    }
}

impl<S> Contract for SteppedBox<S>
where
    S: BoxScheme,
    S::System: Laws,
{
    type Initial = BoxProblem<S::System>;
    type Problem<'initial> = &'initial BoxProblem<S::System>;

    const SYSTEM: System = S::System::SYSTEM;
    const VARIABLES: &'static [Variable] = S::System::READ_AS;

    fn problems(initial: &Self::Initial) -> Box<[&Self::Initial]> {
        Box::new([initial])
    }

    fn active_axes(problem: &&Self::Initial) -> Box<[Axis]> {
        problem.grid.active()
    }

    fn mirror_initial(initial: &Self::Initial, axis: Axis) -> Self::Initial {
        let cells = initial.grid.cells().to_usize();
        let reversed = initial.grid.reversed(&initial.averages, axis);
        let frame = S::System::in_frame(axis);
        let normal = frame.get(1).expect("the normal momentum follows the first variable");
        let mirrored: Box<[f64]> = S::System::VARIABLES
            .iter()
            .zip(reversed.chunks_exact(cells))
            .flat_map(|(variable, row)| {
                let negated = variable == normal;
                row.iter().map(move |average| if negated { 0.0 - average } else { *average })
            })
            .collect();
        assert_eq!(mirrored.len(), initial.averages.len(), "the mirror keeps the cells");
        assert_eq!(frame.len(), S::System::VARIABLES.len(), "a face frame holds every variable");
        S::System::problem(initial.grid, initial.setting, mirrored)
    }

    fn mirror<'mirrored>(
        problem: &&Self::Initial,
        mirrored: &'mirrored Self::Initial,
    ) -> &'mirrored Self::Initial {
        assert_eq!(mirrored.grid, problem.grid, "the mirror keeps the cells");
        let courant = [mirrored, *problem].map(|run| run.setting.courant.to_bits());
        assert!(courant.windows(2).all(|pair| pair.first() == pair.last()), "and ν");
        mirrored
    }

    fn reflected(problem: &&Self::Initial, averages: &[f64], axis: Axis) -> Box<[f64]> {
        problem.grid.reversed(averages, axis)
    }

    fn boundary(problem: &&Self::Initial) -> Boundary {
        problem.setting.boundary
    }

    fn initial<'initial>(problem: &Self::Problem<'initial>) -> &'initial Self::Initial {
        problem
    }

    fn describe(problem: &&Self::Initial, label: &str) -> String {
        assert!(!label.is_empty(), "a case has a name");
        let described = format!("{label}, {} cells, ν = {}", problem.grid, problem.setting.courant);
        assert!(!described.contains('\n'), "a run is described on one line");
        described
    }

    fn start(problem: &&Self::Initial) -> Self {
        let scheme = S::new(problem);
        assert_eq!(scheme.steps(), 0, "a new scheme has taken no step");
        assert_eq!(scheme.time().to_bits(), 0.0_f64.to_bits(), "a new scheme is at time 0");
        let averages = problem.averages.clone();
        let current = extents_of::<S::System>(&averages, problem.setting.constant);
        Self {
            scheme,
            grid: problem.grid,
            setting: problem.setting,
            kept: S::System::kept(&averages),
            averages,
            largest: current.clone(),
            current,
            driven: 0,
        }
    }

    fn advance_to(
        &mut self,
        time: f64,
        check: Check,
        context: &str,
    ) -> Result<Box<[Stride]>, Failure> {
        assert!(time >= self.time(), "{context}: a run does not go back in time");
        assert!(time.is_finite(), "{context}: a run ends at a finite time");
        drive_through(self, Course { time, steps_most: STEP_LIMIT, check, context })
    }

    fn averages(&self) -> &[f64] {
        &self.averages
    }

    fn cells_along(&self, axis: Axis) -> CellCount {
        self.scheme.cells_along(axis)
    }

    fn steps(&self) -> u32 {
        self.driven
    }

    /// The first bound along an active axis that is not finite, or else the largest.
    fn wave_speed(&self) -> f64 {
        let bounds: Box<[f64]> =
            self.grid.active().iter().map(|axis| self.scheme.wave_speed_max(*axis)).collect();
        assert!(!bounds.is_empty(), "a box has an active axis");
        assert!(bounds.len() <= S::System::AXES.len(), "and no more than the system has");
        let larger = |most: f64, bound: f64| if bound > most { bound } else { most };
        let not_finite = bounds.iter().copied().find(|bound| !bound.is_finite());
        not_finite.unwrap_or_else(|| bounds.iter().copied().fold(f64::NEG_INFINITY, larger))
    }

    /// The constant of one step with every axis active. PLM's per stage is that of 1D, which covers
    /// the roundings of several axes ([`Laws::CONSERVATION_CONSTANT`]).
    fn conservation_per_step(method: Method) -> f64 {
        let single = conservation_per_step(Self::SYSTEM, method);
        let constant = match method {
            Method::DonorCellForwardEuler => S::System::CONSERVATION_CONSTANT,
            Method::Plm { .. } => single,
        };
        assert!(single > 0.0, "a scheme rounds");
        assert!(constant >= single, "and with more axes no less");
        constant
    }

    /// Nothing flows in on a periodic run. What flows in through the faces of a box with outflow
    /// boundaries is not known, so no total is held there.
    fn totals(&self) -> Box<[Total]> {
        let cells = f64::from(self.grid.cells().value());
        let scales = S::System::scales(&self.largest, self.setting.constant);
        assert!(scales.iter().all(|scale| *scale >= 0.0), "a scale is not negative");
        let periodic = self.setting.boundary == Boundary::Periodic;
        let totals: Box<[Total]> = scales
            .iter()
            .zip(&self.kept)
            .map(|(scale, kept)| Total {
                scale: cells * scale,
                inflow: (periodic && *kept).then_some(0.0),
            })
            .collect();
        assert_eq!(totals.len(), Self::VARIABLES.len(), "each variable has a total");
        totals
    }
}
