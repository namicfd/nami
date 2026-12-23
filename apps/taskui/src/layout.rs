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
        let fullest = counts.max().unwrap_or(0).max(1);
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
        place(&mut places, cell, names, lanes);
    }
    let mut best = places.clone();
    let mut fewest = crossings(edges, &best);
    for _ in 0..SWEEPS {
        for (route, neighbours) in [(&forth, &dependencies), (&back, &dependents)] {
            for &cell in route {
                let names = cells.get_mut(&cell).expect("the route goes through the cells");
                names.sort_by_cached_key(|name| Mean::near(name, neighbours, &places));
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
        .zip(1_usize..)
        .flat_map(|(&line, next)| lines.iter().skip(next).map(move |&other| (line, other)));
    pairs.filter(|&(line, other)| cross(line, other)).count()
}

/// True if `line` and `other`, each from an earlier layer to a later one, change sides between
/// the first and the last layer that both reach.
fn cross(line: (Place, Place), other: (Place, Place)) -> bool {
    let first = line.0.layer.max(other.0.layer);
    let last = line.1.layer.min(other.1.layer);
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

    use super::{Lane, Layout, Place, cross, crossings, edges_of, lay_out};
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
}
