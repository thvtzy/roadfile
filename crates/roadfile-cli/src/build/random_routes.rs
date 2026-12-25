//! Random routes with their costs, computed without the road file, to check the reader with.

use super::Plan;
use fast_paths::{FastGraph, PathCalculator};
use roadfile::fmt::{metres, nearest};

/// Every third route is a short one. Random points alone would hardly give any.
const SHORT_ROUTE_METRES: f64 = 15_000.;
const TRIES_FOR_SHORT_ROUTE: usize = 1_000_000;

/// Latitude and longitude in degrees.
type Point = (f64, f64);

/// Numbers that look random but are the same in every build (xorshift).
struct Random(u64);

impl Random {
    fn pick(&mut self, list: &[u32]) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        list[self.0 as usize % list.len()]
    }
}

/// One line per route: from longitude, from latitude, to longitude, to latitude, cost.
pub fn compute(plan: &Plan, engine: &FastGraph, count: usize) -> String {
    let graph = &plan.network.graph;
    let streets = plan.layout.streets();
    let mut calculator = fast_paths::create_calculator(engine);
    let mut random = Random(88172645463325252);
    let mut lines = String::new();
    let mut found = 0;
    while found < count {
        let from = random.pick(streets);
        let mut to = random.pick(streets);
        if found % 3 == 0 {
            let start = |street: u32| graph.position(graph.tail(street * 2));
            let mut tries = 0;
            while (metres(start(from), start(to)) > SHORT_ROUTE_METRES || from == to)
                && tries < TRIES_FOR_SHORT_ROUTE
            {
                to = random.pick(streets);
                tries += 1
            }
        }
        let can_snap = |street: u32| graph.streets[street as usize].can_snap;
        if !can_snap(from) || !can_snap(to) || from == to {
            continue;
        }
        let points = [from, to].map(|street| point_on(plan, street));
        if let Some(cost) = cheapest(plan, engine, &mut calculator, [from, to], points) {
            let [a, b] = points;
            lines += &format!("{:.7}\t{:.7}\t{:.7}\t{:.7}\t{cost}\n", a.1, a.0, b.1, b.0);
            found += 1
        }
    }
    lines
}

/// The middle of the longest straight piece, away from junctions, so that it is clear which
/// street is meant.
fn point_on(plan: &Plan, street: u32) -> Point {
    let [a, b] = plan.network.graph.longest_piece(street);
    ((a.0 + b.0) as f64 / 2e5, (a.1 + b.1) as f64 / 2e5)
}

/// The cost of the cheapest route between points on two different streets.
fn cheapest(
    plan: &Plan,
    engine: &FastGraph,
    calculator: &mut PathCalculator,
    [from, to]: [u32; 2],
    points: [Point; 2],
) -> Option<u64> {
    let network = &plan.network;
    let graph = &network.graph;
    // The share of a street that lies behind a point, when driving along an arc.
    let share_behind = |arc: u32, point: Point| {
        let line = graph.drawn_line(arc >> 1);
        let (_, share, _) = nearest(&line, (point.0 * 1e5, point.1 * 1e5));
        if arc & 1 == 0 {
            share
        } else {
            1. - share
        }
    };
    let cost = |arc: u32, share: f64, turn: f32| {
        let whole = graph.street(arc).cost[(arc & 1) as usize];
        (share * whole as f64 + turn as f64).round() as u64
    };
    let mut best = None;
    for first in network.used_arcs(from) {
        // What lies ahead of a driver lies behind one who comes the other way.
        let share = share_behind(first ^ 1, points[0]);
        let first_cost = cost(first, share, graph.leaving_cost[first as usize]);
        let Some(start) = network.node(graph.state_after(first)) else {
            continue;
        };
        for last in network.used_arcs(to) {
            let share = share_behind(last, points[1]);
            let last_cost = cost(last, share, graph.entering_cost[last as usize]);
            for state in std::iter::once(graph.tail(last)).chain(network.copies_before(last)) {
                let Some(end) = network.node(state) else {
                    continue;
                };
                let between = if start == end {
                    0
                } else {
                    match calculator.calc_path(engine, start as usize, end as usize) {
                        Some(path) => path.get_weight() as u64,
                        None => continue,
                    }
                };
                let entry_cost = graph.entry_cost(state, last) as u64;
                let total = first_cost + between + last_cost + entry_cost;
                best = Some(best.map_or(total, |best: u64| best.min(total)))
            }
        }
    }
    best
}
