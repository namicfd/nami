//! A layered layout of the board's dependency graph, on a grid of layers and slots.
//!
//! A task's layer is one more than its deepest dependency's, so every dependency edge leads from
//! an earlier layer to a later one. Each plan is a lane: a range of slots that no other plan uses.
//! Within a lane and layer, tasks start in the order of their IDs, and a fixed number of sweeps
//! moves each towards the mean slot of its neighbours. The order with the fewest edge crossings
//! is kept, the first one included, so the sweeps never make it worse.
//!
//! The layout does not depend on the order of the board's plans and tasks. Whether layers run
//! across the window or down it is the drawing's choice.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use crate::model::{Board, Plan};

/// How many times the ordering pass goes through the layers, forth and back.
const SWEEPS: u32 = 8;

/// Where every task and lane of a board sits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// The lanes in slot order: active plans first, each stage's plans by name.
    pub lanes: Vec<Lane>,
    /// Each task's place, by ID.
    pub places: BTreeMap<String, Place>,
}

/// One plan's range of slots, `start..start + slots`, in every layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lane {
    /// The plan's name.
    pub plan: String,
    /// The lane's first slot.
    pub start: u32,
    /// How many slots it has: the tasks of its fullest layer, and at least one.
    pub slots: u32,
}

/// One task's place on the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    /// The lane, as a position in [`Layout::lanes`].
    pub lane: u32,
    /// The layer: zero without dependencies, else one more than the deepest dependency's.
    pub layer: u32,
    /// The slot, counted across all lanes, so that it lies in its lane's range.
    pub slot: u32,
}

/// The layer and the lane of a group of tasks, which the ordering pass orders among themselves.
type Cell = (u32, u32);

/// The tasks of each cell, in slot order.
type Cells<'board> = BTreeMap<Cell, Vec<&'board str>>;

/// Each task's place, by ID.
type Places<'board> = BTreeMap<&'board str, Place>;

/// For each task with neighbours on one side of its layer, those neighbours.
type Neighbours<'board> = BTreeMap<&'board str, Vec<&'board str>>;

/// The layout of `board`.
#[must_use]
pub fn lay_out(board: &Board) -> Layout {
    let mut plans: Vec<&Plan> = board.plans().iter().collect();
    plans.sort_by_key(|plan| (!plan.active, plan.name.as_str()));
    let depths = board.depths();
    let mut cells = Cells::new();
    for (plan, lane) in plans.iter().zip(0_u32..) {
        let mut names: Vec<&str> = plan.tasks.iter().map(|task| task.identifier.as_str()).collect();
        names.sort_unstable();
        for name in names {
            let layer = *depths.get(name).expect("each task of the board has a depth");
            cells.entry((layer, lane)).or_default().push(name);
        }
    }
    let lanes = lanes_of(&plans, &cells);
    let places = order(cells, &lanes, &edges_of(board));
    assert_eq!(places.len(), depths.len(), "each task has one place");
    let named = places.into_iter().map(|(name, place)| (name.to_owned(), place));
    Layout { lanes, places: named.collect() }
}

/// The lanes of `plans`, side by side, each as wide as the fullest of its `cells`.
fn lanes_of(plans: &[&Plan], cells: &Cells<'_>) -> Vec<Lane> {
    let mut lanes = Vec::with_capacity(plans.len());
    let mut start = 0_u32;
    for (plan, lane) in plans.iter().zip(0_u32..) {
        let counts =
            cells.iter().filter(|((_, other), _)| *other == lane).map(|(_, names)| names.len());
        let fullest = counts.max().unwrap_or(1);
        let slots = u32::try_from(fullest).expect("a layer's tasks fit in a u32");
        lanes.push(Lane { plan: plan.name.clone(), start, slots });
        start += slots;
    }
    assert_eq!(lanes.len(), plans.len(), "one lane per plan");
    lanes
}

/// The `(dependency, dependent)` of every dependency on `board`.
fn edges_of(board: &Board) -> Vec<(&str, &str)> {
    let tasks = board.plans().iter().flat_map(|plan| &plan.tasks);
    tasks
        .flat_map(|task| {
            let ends = task.depends_on.iter();
            ends.map(|dependency| (dependency.as_str(), task.identifier.as_str()))
        })
        .collect()
}

/// The places of the tasks in `cells`, in the order with the fewest crossings of `edges` that
/// [`SWEEPS`] sweeps find, the order given included.
fn order<'board>(
    mut cells: Cells<'board>,
    lanes: &[Lane],
    edges: &[(&'board str, &'board str)],
) -> Places<'board> {
    let mut dependencies = Neighbours::new();
    let mut dependents = Neighbours::new();
    for &(dependency, dependent) in edges {
        dependencies.entry(dependent).or_default().push(dependency);
        dependents.entry(dependency).or_default().push(dependent);
    }
    let forth: Vec<Cell> = cells.keys().copied().collect();
    let back: Vec<Cell> = forth.iter().rev().copied().collect();
    let mut places = Places::new();
    for (&cell, names) in &cells {
        // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
        place(&mut places, cell, names, lanes);
    }
    let mut best = places.clone();
    let mut fewest = crossings(edges, &best);
    for _ in 0..SWEEPS {
        for (route, neighbours) in [(&forth, &dependencies), (&back, &dependents)] {
            for &cell in route {
                let names = cells.get_mut(&cell).expect("the route goes through the cells");
                names.sort_by_cached_key(|name| Mean::near(name, neighbours, &places));
                // #[gamma::skip(call_result.default, reason = "the call stays, and returns ()")]
                place(&mut places, cell, names, lanes);
            }
            let count = crossings(edges, &places);
            if count < fewest {
                fewest = count;
                best.clone_from(&places);
            }
        }
    }
    assert_eq!(best.len(), places.len(), "the sweeps move tasks, and drop none");
    best
}

/// Puts `names`, the tasks of `cell` in slot order, in their places.
fn place<'board>(
    places: &mut Places<'board>,
    (layer, lane): Cell,
    names: &[&'board str],
    lanes: &[Lane],
) {
    let index = usize::try_from(lane).expect("a u32 fits in a usize");
    let range = lanes.get(index).expect("each cell lies in a lane");
    for (&name, offset) in names.iter().zip(0_u32..) {
        assert!(offset < range.slots, "`{name}` lies in its lane");
        let _: Option<Place> =
            places.insert(name, Place { lane, layer, slot: range.start + offset });
    }
}

/// The mean slot of a task's neighbours, as a fraction, so that comparing two is exact.
#[derive(Debug, Clone, Copy)]
struct Mean {
    /// The sum of the slots.
    sum: u64,
    /// How many there are, at least one.
    count: u64,
}

impl Mean {
    /// The mean slot of the `neighbours` of `name` in `places`, or its own slot if it has none.
    fn near(name: &str, neighbours: &Neighbours<'_>, places: &Places<'_>) -> Self {
        let slot = |task: &str| {
            // #[gamma::skip(expr.increment, reason = "it shifts every mean by one")]
            u64::from(places.get(task).expect("each task has a place from the start").slot)
        };
        let Some(others) = neighbours.get(name) else {
            return Self { sum: slot(name), count: 1 };
        };
        assert!(!others.is_empty(), "a listed task has a neighbour");
        let (sum, count) =
            others.iter().fold((0, 0), |(sum, count), task| (sum + slot(task), count + 1));
        Self { sum, count }
    }
}

impl Ord for Mean {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.sum * other.count).cmp(&(other.sum * self.count))
    }
}

impl PartialOrd for Mean {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Mean {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Mean {}

/// How many pairs of `edges` cross, each drawn as a straight line between its tasks' `places`.
/// Edges that only touch, as two edges of one task do, do not cross.
fn crossings(edges: &[(&str, &str)], places: &Places<'_>) -> usize {
    let end = |name: &str| *places.get(name).expect("an edge joins placed tasks");
    let lines: Vec<(Place, Place)> =
        edges.iter().map(|&(dependency, dependent)| (end(dependency), end(dependent))).collect();
    let pairs = lines
        .iter()
        // #[gamma::skip(literal.int_decrement, reason = "a line does not cross itself")]
        .zip(1_usize..)
        // #[gamma::skip(iter.skip_to_take, reason = "the same pairs, the other way round")]
        .flat_map(|(&line, next)| lines.iter().skip(next).map(move |&other| (line, other)));
    pairs.filter(|&(line, other)| cross(line, other)).count()
}

/// True if `line` and `other`, each from an earlier layer to a later one, change sides between
/// the first and the last layer that both reach.
fn cross(line: (Place, Place), other: (Place, Place)) -> bool {
    let first = line.0.layer.max(other.0.layer);
    let last = line.1.layer.min(other.1.layer);
    // #[gamma::skip(relational.ge_to_gt, reason = "within one layer no line changes sides")]
    if first >= last {
        return false;
    }
    let side = |layer: u32| slot_at(line, layer).cmp(&slot_at(other, layer));
    let (before, after) = (side(first), side(last));
    before.is_ne() && after == before.reverse()
}

/// The slot, as a fraction, where the line from `from` to `into` passes `layer`, which lies
/// between their layers.
fn slot_at((from, into): (Place, Place), layer: u32) -> Mean {
    assert!(from.layer < into.layer, "a dependency lies in an earlier layer");
    assert!(from.layer <= layer, "the line has begun by layer {layer}");
    assert!(layer <= into.layer, "the line has not ended before layer {layer}");
    let (gone, left) = (u64::from(layer - from.layer), u64::from(into.layer - layer));
    Mean { sum: u64::from(from.slot) * left + u64::from(into.slot) * gone, count: gone + left }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::{Lane, Layout, Mean, Place, cross, crossings, edges_of, lay_out, slot_at};
    use crate::model::{Board, Plan, PlanTask, TaskState};

    /// A task given by its ID and dependencies.
    type Entry = (&'static str, &'static [&'static str]);

    /// An active plan of `entries`.
    fn plan(name: &str, entries: &[Entry]) -> Plan {
        let task = |&(task_id, depends_on): &Entry| PlanTask {
            identifier: task_id.to_owned(),
            title: task_id.to_owned(),
            depends_on: depends_on.iter().map(|&other| other.to_owned()).collect(),
            state: TaskState::Ready,
            owner_paths: Vec::new(),
            acceptance: Vec::new(),
            section: String::new(),
        };
        Plan { name: name.to_owned(), active: true, tasks: entries.iter().map(task).collect() }
    }

    /// Three plans whose dependencies cross plans and skip layers, and whose tasks in ID order
    /// have crossing edges.
    fn plans() -> Vec<Plan> {
        vec![
            plan(
                "one",
                &[
                    ("a1", &[]),
                    ("a2", &[]),
                    ("a3", &["old"]),
                    ("b1", &["a2"]),
                    ("b2", &["a1"]),
                    ("c1", &["b2", "a3"]),
                    ("c2", &["b1"]),
                ],
            ),
            plan("two", &[("d1", &["c2", "a1"]), ("d2", &["c1"]), ("d3", &[])]),
            Plan { active: false, ..plan("before", &[("old", &[])]) },
        ]
    }

    /// The layout of `plans`.
    fn layout(plans: Vec<Plan>) -> Layout {
        lay_out(&Board::new(plans).expect("the plans are a board"))
    }

    // Goal: a task's layer is one more than its deepest dependency's, so every dependency sits
    // in an earlier layer. Method: check each edge of a board whose edges cross plans and skip
    // layers, and pin the layers worked out by hand.
    #[test]
    fn every_dependency_sits_in_an_earlier_layer() {
        let board = Board::new(plans()).expect("the plans are a board");
        let laid = lay_out(&board);
        let edges = edges_of(&board);
        assert_eq!(edges.len(), 9, "every dependency is an edge");
        for (dependency, dependent) in edges {
            let (from, into) = (laid.places[dependency].layer, laid.places[dependent].layer);
            assert!(from < into, "{dependency} ({from}) comes before {dependent} ({into})");
        }
        let layers: Vec<(&str, u32)> =
            laid.places.iter().map(|(name, place)| (name.as_str(), place.layer)).collect();
        let expected = [
            ("a1", 0),
            ("a2", 0),
            ("a3", 1),
            ("b1", 1),
            ("b2", 1),
            ("c1", 2),
            ("c2", 2),
            ("d1", 3),
            ("d2", 3),
            ("d3", 0),
            ("old", 0),
        ];
        assert_eq!(layers, expected, "each task's layer");
    }

    // Goal: the layout is a function of the board's content alone. Method: lay the same board
    // out twice, then with its tasks and plans in other orders, and compare every place.
    #[test]
    fn the_layout_is_deterministic() {
        let expected = layout(plans());
        assert_eq!(layout(plans()), expected, "the same board again");
        for turn in 0..3 {
            let mut shuffled = plans();
            shuffled.rotate_left(turn);
            for entry in &mut shuffled {
                entry.tasks.reverse();
                let last = entry.tasks.len() - 1;
                entry.tasks.rotate_left(turn.min(last));
            }
            assert_eq!(layout(shuffled), expected, "shuffle {turn}");
        }
    }

    // Goal: each plan keeps a lane of its own, active plans first and each stage by name, and no
    // two tasks share a place.
    #[test]
    fn plans_keep_their_lanes() {
        let mut given = plans();
        given.push(plan("empty", &[]));
        let laid = layout(given);
        let lane = |name: &str, start, slots| Lane { plan: name.to_owned(), start, slots };
        let expected =
            [lane("empty", 0, 1), lane("one", 1, 3), lane("two", 4, 2), lane("before", 6, 1)];
        assert_eq!(laid.lanes, expected, "the lanes side by side");
        for (name, place) in &laid.places {
            let index = usize::try_from(place.lane).expect("a small number");
            let range = &laid.lanes[index];
            assert!(place.slot >= range.start, "{name} lies in its lane");
            assert!(place.slot < range.start + range.slots, "{name} lies in its lane");
        }
        let taken: BTreeSet<(u32, u32)> =
            laid.places.values().map(|place| (place.layer, place.slot)).collect();
        assert_eq!(taken.len(), laid.places.len(), "one task per place");
    }

    // Goal: the sweeps remove crossings that the order of the IDs has. Method: three chains
    // whose second tasks are named in the reverse order: in ID order each pair crosses, and an
    // order without crossings exists.
    #[test]
    fn the_sweeps_reduce_crossings() {
        let entries: [Entry; 6] = [
            ("a1", &[]),
            ("a2", &[]),
            ("a3", &[]),
            ("b1", &["a3"]),
            ("b2", &["a2"]),
            ("b3", &["a1"]),
        ];
        let board = Board::new(vec![plan("p", &entries)]).expect("a board");
        let by_name: BTreeMap<&str, Place> = ["a1", "a2", "a3", "b1", "b2", "b3"]
            .into_iter()
            .zip([(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2)])
            .map(|(name, (layer, slot))| (name, Place { lane: 0, layer, slot }))
            .collect();
        assert_eq!(crossings(&edges_of(&board), &by_name), 3, "in the order of the IDs");
        let laid = lay_out(&board);
        let places: BTreeMap<&str, Place> =
            laid.places.iter().map(|(name, &place)| (name.as_str(), place)).collect();
        assert_eq!(crossings(&edges_of(&board), &places), 0, "after the sweeps");
    }

    // Goal: lines cross only where they change sides within the layers that both reach: not
    // where they share an end, meet at a point, or cross only if drawn on.
    #[test]
    fn lines_cross_where_they_change_sides() {
        let line = |(from_layer, from_slot), (into_layer, into_slot)| {
            let end = |layer, slot| Place { lane: 0, layer, slot };
            (end(from_layer, from_slot), end(into_layer, into_slot))
        };
        let long = line((0, 0), (4, 4));
        for (other, expected, what) in [
            (line((0, 4), (4, 0)), true, "a plain crossing"),
            (line((1, 2), (2, 1)), true, "a short line across a long one"),
            (line((0, 1), (4, 5)), false, "parallel lines"),
            (line((0, 0), (4, 0)), false, "lines from one task"),
            (line((2, 2), (3, 0)), false, "a line that starts on the other"),
            (line((1, 3), (2, 3)), false, "a line that would cross if it went on"),
            (line((4, 0), (5, 9)), false, "lines with one layer in common"),
        ] {
            assert_eq!(cross(long, other), expected, "{what}");
            assert_eq!(cross(other, long), expected, "{what}, the other way round");
        }
    }

    /// The slot of each of `names` in the layout of `plans`.
    fn slots(plans: Vec<Plan>, names: &[&str]) -> Vec<u32> {
        let laid = layout(plans);
        names.iter().map(|&name| laid.places[name].slot).collect()
    }

    // Goal: each sweep orders tasks both by what they depend on and by what depends on them, and
    // an order that is better than the best so far replaces it. Method: two crossings, worked out
    // by hand. Only `b1` and `b2` can undo the first and only `c1` and `c2` the second, because
    // the other tasks are alone in their lanes.
    #[test]
    fn the_sweeps_go_forth_and_back() {
        let given = vec![
            plan("p1", &[("a1", &[])]),
            plan("p2", &[("a2", &[])]),
            plan("q", &[("b1", &["a2"]), ("b2", &["a1"])]),
            plan("r", &[("c1", &[]), ("c2", &[])]),
            plan("s1", &[("d1", &["c2"])]),
            plan("s2", &[("d2", &["c1"])]),
        ];
        let found = slots(given, &["a1", "a2", "b2", "b1", "c2", "c1", "d1", "d2"]);
        assert_eq!(found, [0, 1, 2, 3, 4, 5, 6, 7], "both pairs change places");
    }

    // Goal: the way back starts at the last layer, so that one sweep carries an order from there
    // to the first. Method: two chains that cross at their ends, which stand alone in their lanes,
    // so that both layers before have to change.
    #[test]
    fn the_way_back_starts_at_the_last_layer() {
        let chains: [Entry; 4] = [("a1", &[]), ("a2", &[]), ("b1", &["a1"]), ("b2", &["a2"])];
        let given =
            vec![plan("p", &chains), plan("q", &[("c1", &["b2"])]), plan("r", &[("c2", &["b1"])])];
        let found = slots(given, &["a2", "a1", "b2", "b1", "c1", "c2"]);
        assert_eq!(found, [0, 1, 0, 1, 2, 3], "both pairs change places");
    }

    // Goal: of several orders with the fewest crossings, the first one found stays. Method: a
    // crossing that the first way forth undoes by exchanging `b1` and `b2`. The way back then
    // exchanges `a3` and `a4`, as `a4` is drawn to slot 1, which changes no crossing.
    #[test]
    fn the_first_of_the_best_orders_stays() {
        let entries: [Entry; 6] =
            [("a1", &[]), ("a2", &[]), ("a3", &[]), ("a4", &[]), ("b1", &["a4"]), ("b2", &["a1"])];
        let found = slots(vec![plan("p", &entries)], &["a1", "a2", "a3", "a4", "b2", "b1"]);
        assert_eq!(found, [0, 1, 2, 3, 0, 1], "only the second layer changes");
    }

    // Goal: a task without neighbours is ordered by its own slot, among tasks that are ordered by
    // their neighbour's. Method: of three tasks that start in slots 4, 5 and 6, the first has no
    // dependent, and the others have one each, fixed in slots 7 and 3, so that their edges cross.
    // The order by 3, 4 and 7 is wanted. The empty plans only take up slots 0 to 2.
    #[test]
    fn a_task_without_neighbours_is_ordered_by_its_own_slot() {
        let given = vec![
            plan("a", &[]),
            plan("b", &[]),
            plan("c", &[]),
            plan("d", &[("low", &["m3"])]),
            plan("m", &[("m1", &[]), ("m2", &[]), ("m3", &[])]),
            plan("z", &[("high", &["m2"])]),
        ];
        let found = slots(given, &["low", "m3", "m1", "m2", "high"]);
        assert_eq!(found, [3, 4, 5, 6, 7], "the free task comes between the others");
    }

    // Goal: there are exactly eight sweeps. Method: two boards of paths, which can be drawn without
    // a crossing. In each path, neighbours in the list share a dependent, and the second path's
    // last task has one more of its own. A separate model of the sweeps, written in Python with
    // exact fractions, says that the first board loses its last crossing in the eighth sweep and
    // the second one in the ninth, which does not come.
    #[test]
    fn eight_sweeps_are_made() {
        type Path = &'static [&'static str];
        let left = |one: Path, other: Path| {
            let tops = ["a0", "a1", "a2", "a3", "a4", "a5", "a6", "a7"];
            let last = other.len() - 1;
            let needs = [&other[last..]].into_iter().chain(one.windows(2)).chain(other.windows(2));
            let mut entries: Vec<Entry> = tops.into_iter().map(|name| (name, &[][..])).collect();
            entries.extend(["b0", "b1", "b2", "b3", "b4", "b5"].into_iter().zip(needs));
            assert_eq!(entries.len(), 14, "eight tasks and six that depend on them");
            let board = Board::new(vec![plan("p", &entries)]).expect("a board");
            let laid = lay_out(&board);
            let places: BTreeMap<&str, Place> =
                laid.places.iter().map(|(name, &place)| (name.as_str(), place)).collect();
            crossings(&edges_of(&board), &places)
        };
        assert_eq!(left(&["a1", "a4", "a5"], &["a6", "a0", "a7", "a3"]), 0, "eight are enough");
        assert_ne!(left(&["a0", "a4", "a5"], &["a7", "a1", "a6", "a3"]), 0, "nine are needed");
    }

    // Goal: means are compared as fractions, whatever their counts.
    #[test]
    fn means_compare_as_fractions() {
        let half = Mean { sum: 1, count: 2 };
        assert_eq!(half, Mean { sum: 2, count: 4 }, "1/2 is 2/4");
        assert_ne!(half, Mean { sum: 2, count: 3 }, "1/2 is not 2/3");
        assert!(half < Mean { sum: 2, count: 3 }, "1/2 is less than 2/3");
    }

    // Goal: a line that does not start in the first layer passes each layer where it should, and
    // one that lies on another does not cross it. Method: a line from slot 1 to slot 9 over four
    // layers, two slots a layer, and a line on its middle.
    #[test]
    fn a_line_passes_the_slots_between_its_ends() {
        let end = |layer, slot| Place { lane: 0, layer, slot };
        let line = (end(2, 1), end(6, 9));
        for (layer, slot) in [(2, 1), (3, 3), (4, 5), (5, 7), (6, 9)] {
            assert_eq!(slot_at(line, layer), Mean { sum: slot, count: 1 }, "at layer {layer}");
        }
        let middle = (end(3, 3), end(5, 7));
        assert!(!cross(line, middle), "a line on another one");
        assert!(!cross(middle, line), "a line under another one");
    }
}
