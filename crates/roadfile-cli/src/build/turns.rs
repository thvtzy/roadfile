//! Everything about turns: what they cost, and which ones are forbidden.

use super::graph::{Graph, NONE};
use super::osm::Extract;
use super::stats::Stats;
use super::streets::Cut;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

/// How many times all shares of turn costs at a junction are fitted to each other.
const SHARING_ROUNDS: usize = 12;
/// How much more the turns that cost nearly nothing count while fitting. Most trips go straight
/// on, so an error there would add up.
const STRAIGHT_WEIGHT: f32 = 3.;
/// Turns that cost less than this, in tenths of a second, go straight on.
const STRAIGHT_COST: f32 = 10.;
/// States to look at before giving up on finding a way around a forbidden turn.
const DETOUR_STATES: usize = 3000;
/// Junction copies to make for one forbidden turn before giving up.
const DETOUR_COPIES: usize = 400;

/// Completes the graph with everything about turns.
pub fn add_turns(cut: Cut, extract: &Extract, stats: &mut Stats) -> Graph {
    let mut graph = cut.graph;
    graph.index_arcs();
    add_arrival_delays(&mut graph, extract, &cut.end_nodes);
    mark_local_access(&mut graph);
    share_turn_costs(&mut graph, stats);
    let rules = find_rules(extract, &cut.junction_at, stats);
    let forbidden = add_restrictions(&mut graph, &rules, stats);
    forbid_turning_round(&mut graph, &forbidden, stats);
    graph
}

/// Traffic lights and the like at the end of a street. Those along a street are part of its time.
fn add_arrival_delays(graph: &mut Graph, extract: &Extract, end_nodes: &[[u32; 2]]) {
    for arc in graph.arcs() {
        if !graph.is_open(arc) {
            continue;
        }
        let direction = (arc & 1) as usize;
        let node = end_nodes[(arc >> 1) as usize][1 - direction];
        for delay in extract.delays_at(node) {
            // A minor stop sign is only for those who meet a faster road.
            let waits = || {
                let mut others = graph.leaving(graph.head(arc)).iter();
                !delay.minor_road_only
                    || others.any(|&other| {
                        let speed = graph.speed(other).max(graph.speed(other ^ 1));
                        other >> 1 != arc >> 1 && speed > graph.speed(arc)
                    })
            };
            if delay.applies_to(direction) && waits() {
                graph.arrival_delay[arc as usize] += delay.time as f32
            }
        }
    }
}

/// The open arcs that arrive at a junction and those that leave it.
fn open_arcs(graph: &Graph, junction: u32) -> [Vec<u32>; 2] {
    let leaving = graph.leaving(junction).iter().copied();
    [
        leaving
            .clone()
            .map(|arc| arc ^ 1)
            .filter(|&arc| graph.is_open(arc))
            .collect(),
        leaving.filter(|&arc| graph.is_open(arc)).collect(),
    ]
}

/// Entering a local-access road only costs extra where a driver can come from another road.
fn mark_local_access(graph: &mut Graph) {
    for junction in 0..graph.junctions.len() as u32 {
        let [arriving, leaving] = open_arcs(graph, junction);
        if arriving.iter().all(|&arc| graph.is_local_access(arc)) {
            continue;
        }
        for exit in leaving {
            if graph.is_local_access(exit) {
                graph.enters_local_access[exit as usize] = true
            }
        }
    }
}

/// Gives every arc a share of the turns before and after it, such that the two shares of each
/// turn add up to its cost as well as possible. Exact costs would need one state for every
/// arrival at every junction, and a file almost three times as large.
fn share_turn_costs(graph: &mut Graph, stats: &mut Stats) {
    struct Turn {
        arrival: usize,
        exit: usize,
        cost: f32,
        weight: f32,
    }
    /// The weighted mean of what the other shares leave over.
    fn share(rest_and_weight: impl Iterator<Item = (f32, f32)>) -> f32 {
        let (mut sum, mut weights) = (0., 0.);
        for (rest, weight) in rest_and_weight {
            sum += weight * rest;
            weights += weight
        }
        if weights > 0. {
            (sum / weights).max(0.)
        } else {
            0.
        }
    }

    graph.leaving_cost = graph.arrival_delay.clone();
    let (mut error, mut turn_count) = (0f64, 0f64);
    for junction in 0..graph.junctions.len() as u32 {
        let [arriving, leaving] = open_arcs(graph, junction);
        if let ([arrival], [exit]) = (&arriving[..], &leaving[..]) {
            if arrival ^ 1 == *exit {
                // A dead end, so everybody turns round.
                graph.entering_cost[*exit as usize] = graph.turn_cost(*arrival, *exit);
                continue;
            }
        }
        if !graph.with_turn_costs || graph.leaving(junction).len() <= 2 {
            continue;
        }
        let mut turns = vec![];
        for (i, &arrival) in arriving.iter().enumerate() {
            for (j, &exit) in leaving.iter().enumerate() {
                if arrival ^ 1 == exit {
                    continue;
                }
                let cost = graph.turn_cost(arrival, exit);
                let straightness = if cost < STRAIGHT_COST {
                    STRAIGHT_WEIGHT
                } else {
                    1.
                };
                turns.push(Turn {
                    arrival: i,
                    exit: j,
                    cost,
                    // Fast roads carry most of the traffic.
                    weight: graph.speed(arrival) * graph.speed(exit) * straightness,
                })
            }
        }
        let mut before = vec![0f32; arriving.len()];
        let mut after = vec![0f32; leaving.len()];
        for _ in 0..SHARING_ROUNDS {
            for (i, before) in before.iter_mut().enumerate() {
                let turns = turns.iter().filter(|turn| turn.arrival == i);
                *before = share(turns.map(|turn| (turn.cost - after[turn.exit], turn.weight)))
            }
            for (j, after) in after.iter_mut().enumerate() {
                let turns = turns.iter().filter(|turn| turn.exit == j);
                *after = share(turns.map(|turn| (turn.cost - before[turn.arrival], turn.weight)))
            }
        }
        for turn in &turns {
            error += (turn.cost - before[turn.arrival] - after[turn.exit]).abs() as f64;
            turn_count += 1.
        }
        for (arc, share) in arriving.iter().zip(before) {
            graph.leaving_cost[*arc as usize] += share
        }
        for (arc, share) in leaving.iter().zip(after) {
            graph.entering_cost[*arc as usize] += share
        }
    }
    if turn_count > 0. {
        stats.report(
            "mean error of the shared turn cost, seconds",
            (error / turn_count).round() / 10.,
        )
    }
}

/// A turn restriction at a junction, from one OSM way to another.
struct Rule {
    from_way: u32,
    to_way: u32,
    is_only: bool,
}

/// By junction.
type Rules = HashMap<u32, Vec<Rule>>;

fn find_rules(extract: &Extract, junction_at: &[u32], stats: &mut Stats) -> Rules {
    let ways: HashMap<i64, u32> = (0..)
        .zip(&extract.ways)
        .map(|(i, way)| (way.id, i))
        .collect();
    let mut rules = Rules::new();
    let mut used = 0;
    for restriction in &extract.restrictions {
        let junction = extract
            .node(restriction.via)
            .map_or(NONE, |node| junction_at[node as usize]);
        let from_and_to = (ways.get(&restriction.from), ways.get(&restriction.to));
        if let (true, (Some(&from_way), Some(&to_way))) = (junction != NONE, from_and_to) {
            rules.entry(junction).or_default().push(Rule {
                from_way,
                to_way,
                is_only: restriction.is_only,
            });
            used += 1
        }
    }
    stats.report("restrictions used", used);
    rules
}

/// Makes a copy of the junction for each arrival that may not use every exit, or that already is
/// inside a local-access area. Returns the forbidden turns as pairs of arcs.
fn add_restrictions(graph: &mut Graph, rules: &Rules, stats: &mut Stats) -> Vec<(u32, u32)> {
    let mut forbidden = vec![];
    let mut inside = 0;
    for junction in 0..graph.junctions.len() as u32 {
        let [arriving, leaving] = open_arcs(graph, junction);
        let junction_rules = rules.get(&junction).map_or(&[][..], |rules| rules);
        for arrival in arriving {
            let from_way = graph.street(arrival).way;
            let rules = || {
                junction_rules
                    .iter()
                    .filter(|rule| rule.from_way == from_way)
            };
            let goes_on_inside = graph.is_local_access(arrival)
                && leaving
                    .iter()
                    .any(|&exit| exit != arrival ^ 1 && graph.enters_local_access[exit as usize]);
            if rules().next().is_none() {
                if !goes_on_inside {
                    continue;
                }
                inside += 1
            }
            let has_only = rules().any(|rule| rule.is_only);
            let is_allowed = |exit: u32| {
                let to_way = graph.street(exit).way;
                if has_only {
                    rules().any(|rule| rule.is_only && rule.to_way == to_way)
                } else {
                    // From a way to itself means that turning round is forbidden, not going on.
                    to_way == from_way || !rules().any(|rule| rule.to_way == to_way)
                }
            };
            let others = leaving.iter().copied().filter(|&exit| exit != arrival ^ 1);
            let (mut exits, not_allowed): (Vec<u32>, Vec<u32>) =
                others.partition(|&exit| is_allowed(exit));
            forbidden.extend(not_allowed.into_iter().map(|exit| (arrival, exit)));
            if leaving == [arrival ^ 1] {
                exits.push(arrival ^ 1)
            }
            graph.add_copy(arrival, exits)
        }
    }
    stats.report("of these, for driving on inside local-access roads", inside);
    stats.report("junction copies for restrictions", graph.copies.len());
    forbidden
}

/// Without this, routes would get around a forbidden turn by driving on, turning round at the
/// next junction and coming back. So wherever the cheapest way to a forbidden exit turns round,
/// that is forbidden too, until it stops turning round.
fn forbid_turning_round(graph: &mut Graph, forbidden: &[(u32, u32)], stats: &mut Stats) {
    let copies_before = graph.copies.len();
    let (mut unfinished, mut searches) = (0, 0);
    for &(arrival, exit) in forbidden {
        let mut tries = 0;
        loop {
            searches += 1;
            let Some(last) = find_turning_round(graph, arrival, exit) else {
                break;
            };
            tries += 1;
            if tries > DETOUR_COPIES {
                unfinished += 1;
                break;
            }
            let [_, mut exits] = open_arcs(graph, graph.head(last));
            exits.retain(|&exit| exit != last ^ 1);
            graph.add_copy(last, exits)
        }
    }
    stats.report(
        "junction copies against turning round",
        graph.copies.len() - copies_before,
    );
    stats.report("detours not finished", unfinished);
    stats.report("detour searches", searches)
}

/// Follows the cheapest way from an arrival back to the same junction, to a state that may take
/// the exit. Returns the last arc before that way turns round, or None if it does not turn round
/// or if there is no way nearby. Dead ends do not count, as nothing else is possible there.
fn find_turning_round(graph: &Graph, arrival: u32, exit: u32) -> Option<u32> {
    struct Reached {
        cost: u32,
        from: u32,
        arc: u32,
    }
    let start = graph.state_after(arrival);
    let junction = graph.head(arrival);
    let mut reached = HashMap::from([(
        start,
        Reached {
            cost: 0,
            from: NONE,
            arc: NONE,
        },
    )]);
    let mut queue = BinaryHeap::from([Reverse((0u32, start))]);
    let mut settled = 0;
    while let Some(Reverse((cost, state))) = queue.pop() {
        if reached[&state].cost < cost {
            continue;
        }
        settled += 1;
        if settled > DETOUR_STATES {
            return None;
        }
        let is_back = state != start && graph.junction_of(state) == junction;
        if is_back && graph.exits(state).any(|arc| arc == exit) {
            let mut next = NONE;
            let mut at = &reached[&state];
            while at.from != NONE {
                let turns_round = at.arc ^ 1 == next;
                if turns_round && !graph.is_dead_end(at.arc) && !graph.has_copy_after(at.arc) {
                    return Some(at.arc);
                }
                next = at.arc;
                at = &reached[&at.from]
            }
            return None;
        }
        for arc in graph.exits(state) {
            let to = graph.state_after(arc);
            let cost = cost + graph.cost(state, arc);
            if reached.get(&to).is_none_or(|known| cost < known.cost) {
                let from = state;
                reached.insert(to, Reached { cost, from, arc });
                queue.push(Reverse((cost, to)))
            }
        }
    }
    None
}
