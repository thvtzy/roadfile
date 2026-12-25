//! Finds connected parts of the graph, and leaves out what no route can use.

use super::graph::{Graph, NONE};
use super::stats::Stats;
use std::collections::HashMap;

/// Parts with fewer states are left out: nobody can drive from there to anywhere else.
const SMALLEST_PART: u32 = 2;
/// Streets in parts with fewer states are marked as islands. The reader moves a trip from an
/// island to the nearest other street, unless both of its ends are on the same one.
const SMALLEST_MAINLAND: u32 = 1000;
/// Hint that marks a street as part of an island. The graph supplies the other hints.
const ISLAND_HINT: u8 = 1 << 6;

/// A step from one node of the hierarchy to another.
pub struct Step {
    pub from: u32,
    pub to: u32,
    pub cost: u32,
    pub arc: u32,
}

/// The part of the graph that goes into the file.
pub struct Network {
    pub graph: Graph,
    /// The states that are kept. The position in this list is the node in the hierarchy.
    pub states: Vec<u32>,
    /// The node of every state, or NONE.
    nodes: Vec<u32>,
    parts: Parts,
    /// Arcs that lead from one state to another state of the same part.
    is_used: Vec<bool>,
    /// The copies of each junction that are kept.
    copies: HashMap<u32, Vec<u32>>,
}

impl Network {
    pub fn new(graph: Graph, stats: &mut Stats) -> Network {
        let parts = Parts::find(&graph);
        let mut states = vec![];
        let mut nodes = vec![NONE; graph.state_count()];
        let mut copies: HashMap<u32, Vec<u32>> = HashMap::new();
        for state in 0..graph.state_count() as u32 {
            if parts.size_around(state) < SMALLEST_PART {
                continue;
            }
            nodes[state as usize] = states.len() as u32;
            states.push(state);
            let junction = graph.junction_of(state);
            if junction != state {
                copies.entry(junction).or_default().push(state)
            }
        }
        let mut is_used = vec![false; graph.streets.len() * 2];
        for &state in &states {
            for arc in graph.exits(state) {
                is_used[arc as usize] |= parts.are_connected(state, graph.state_after(arc))
            }
        }
        let network = Network {
            graph,
            states,
            nodes,
            parts,
            is_used,
            copies,
        };
        let streets = || network.used_streets();
        let islands = streets().filter(|&street| network.is_island(street));
        stats.report("states kept", network.states.len());
        stats.report("segments kept", streets().count());
        stats.report(
            "parts of the map kept",
            network.parts.count_from(SMALLEST_PART),
        );
        stats.report("segments in small parts", islands.count());
        network
    }

    pub fn node(&self, state: u32) -> Option<u32> {
        Some(self.nodes[state as usize]).filter(|&node| node != NONE)
    }

    pub fn is_used(&self, arc: u32) -> bool {
        self.is_used[arc as usize]
    }

    /// The arcs of a street that are kept.
    pub fn used_arcs(&self, street: u32) -> impl Iterator<Item = u32> + '_ {
        [street * 2, street * 2 + 1]
            .into_iter()
            .filter(|&arc| self.is_used(arc))
    }

    /// Streets with at least one arc that is kept.
    pub fn used_streets(&self) -> impl Iterator<Item = u32> + '_ {
        (0..self.graph.streets.len() as u32)
            .filter(|&street| self.used_arcs(street).next().is_some())
    }

    /// The copies of the junction at the tail of an arc from which the arc may be taken.
    pub fn copies_before(&self, arc: u32) -> impl Iterator<Item = u32> + '_ {
        let copies = self.copies.get(&self.graph.tail(arc));
        let copies = copies.into_iter().flatten().copied();
        copies.filter(move |&copy| self.graph.exits(copy).any(|exit| exit == arc))
    }

    fn is_island(&self, street: u32) -> bool {
        let state = self
            .used_arcs(street)
            .next()
            .map(|arc| self.graph.state_after(arc));
        state.is_some_and(|state| self.parts.size_around(state) < SMALLEST_MAINLAND)
    }

    pub fn hints(&self, street: u32) -> u8 {
        let island = self.is_island(street);
        self.graph.hints(street) | if island { ISLAND_HINT } else { 0 }
    }

    /// The cheapest step between each two states, sorted by the nodes of these.
    pub fn steps(&self) -> Vec<Step> {
        let mut steps = vec![];
        for (from, &state) in (0..).zip(&self.states) {
            for arc in self.graph.exits(state) {
                let next = self.graph.state_after(arc);
                if !self.parts.are_connected(state, next) {
                    continue;
                }
                let to = self.nodes[next as usize];
                steps.push(Step {
                    from,
                    to,
                    cost: self.graph.cost(state, arc),
                    arc,
                })
            }
        }
        steps.sort_unstable_by_key(|step| (step.from, step.to, step.cost));
        steps.dedup_by_key(|step| (step.from, step.to));
        steps
    }
}

/// The strongly connected parts of the graph: between any two states of the same part there is
/// a way, in both directions.
struct Parts {
    part_of: Vec<u32>,
    sizes: Vec<u32>,
}

impl Parts {
    /// Tarjan's algorithm, with a list instead of recursion as paths can be very long.
    fn find(graph: &Graph) -> Parts {
        let count = graph.state_count();
        let mut parts = Parts {
            part_of: vec![NONE; count],
            sizes: vec![],
        };
        // States are numbered from 1 when they are first seen. `lowest` is the lowest number
        // that is known to be reachable, among states that are not in a finished part.
        let mut numbers = vec![0u32; count];
        let mut lowest = vec![0u32; count];
        let mut seen = 0;
        let mut unfinished = vec![];
        let mut path = vec![];
        for root in 0..count as u32 {
            if numbers[root as usize] != 0 {
                continue;
            }
            let mut enter = Some(root);
            loop {
                if let Some(state) = enter.take() {
                    seen += 1;
                    numbers[state as usize] = seen;
                    lowest[state as usize] = seen;
                    unfinished.push(state);
                    path.push((state, graph.exits(state)))
                }
                let Some((state, exits)) = path.last_mut() else {
                    break;
                };
                let state = *state as usize;
                if let Some(arc) = exits.next() {
                    let next = graph.state_after(arc);
                    if numbers[next as usize] == 0 {
                        enter = Some(next)
                    } else if parts.part_of[next as usize] == NONE {
                        lowest[state] = lowest[state].min(numbers[next as usize])
                    }
                    continue;
                }
                path.pop();
                if let Some((before, _)) = path.last() {
                    let before = *before as usize;
                    lowest[before] = lowest[before].min(lowest[state])
                }
                if lowest[state] == numbers[state] {
                    let start = unfinished.iter().rposition(|&s| s as usize == state);
                    let members = unfinished.split_off(start.expect("it is not finished yet"));
                    for &member in &members {
                        parts.part_of[member as usize] = parts.sizes.len() as u32
                    }
                    parts.sizes.push(members.len() as u32)
                }
            }
        }
        parts
    }

    fn are_connected(&self, a: u32, b: u32) -> bool {
        self.part_of[a as usize] == self.part_of[b as usize]
    }

    /// The number of states in the part of this state.
    fn size_around(&self, state: u32) -> u32 {
        self.sizes[self.part_of[state as usize] as usize]
    }

    fn count_from(&self, size: u32) -> usize {
        self.sizes.iter().filter(|x| **x >= size).count()
    }
}
