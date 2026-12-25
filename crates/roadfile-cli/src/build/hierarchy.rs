//! The contraction hierarchy, and the road that each of its links stands for.
//!
//! States have a *rank* here: 0 is the least important one. A link leads from a state to one of
//! higher rank. On side 0 it is driven that way, away from the start of a trip. On side 1 it is
//! driven the other way round, towards the end of a trip.

use super::graph::{Graph, NONE};
use super::network::{Network, Step};
use fast_paths::{FastGraph, InputGraph};
use roadfile::fmt::{dp, P};
use std::ops::Range;

/// What a link is made of, in the order of driving.
pub enum Parts {
    Arc(u32),
    /// Two other links that meet at a state of lower rank.
    Shortcut {
        first: u32,
        second: u32,
        via: u32,
    },
}

pub struct Link {
    /// The rank of the more important state.
    pub to: u32,
    /// In tenths of a second.
    pub cost: u32,
    pub parts: Parts,
}

pub struct Hierarchy {
    /// All links of side 0, sorted by the state they belong to, and then those of side 1.
    pub links: Vec<Link>,
    /// Links of rank r on side s are `links[first_link[s][r]..first_link[s][r + 1]]`.
    first_link: [Vec<u32>; 2],
    /// The state with each rank.
    states: Vec<u32>,
    /// The rank of each node.
    ranks: Vec<u32>,
}

pub fn contract(steps: &[Step]) -> FastGraph {
    let mut input = InputGraph::new();
    for step in steps {
        input.add_edge(step.from as usize, step.to as usize, step.cost as usize);
    }
    input.freeze();
    fast_paths::prepare(&input)
}

/// The insides of a [`FastGraph`]. fast_paths keeps them private, but it can store a graph with
/// serde, so this reads them from there. bincode does not store names, so only the order of the
/// fields matters.
#[derive(serde::Deserialize)]
pub struct Insides {
    _node_count: usize,
    ranks: Vec<usize>,
    links_away: Vec<InnerLink>,
    first_away: Vec<usize>,
    links_towards: Vec<InnerLink>,
    first_towards: Vec<usize>,
}

/// One of `fast_paths::FastGraphEdge`.
#[derive(serde::Deserialize)]
struct InnerLink {
    /// The less important node.
    base: usize,
    /// The more important node.
    to: usize,
    cost: usize,
    /// The links that a shortcut replaces: one of `links_towards`, then one of `links_away`.
    first: usize,
    second: usize,
}

impl Insides {
    pub fn of(graph: &FastGraph) -> Insides {
        let bytes = bincode::serialize(graph).expect("it only holds numbers");
        bincode::deserialize(&bytes).expect("the fields are those of fast_paths 1.0")
    }
}

impl Hierarchy {
    pub fn new(insides: Insides, network: &Network, steps: &[Step]) -> Hierarchy {
        let ranks: Vec<u32> = insides.ranks.iter().map(|rank| *rank as u32).collect();
        let mut states = vec![0; ranks.len()];
        for (rank, state) in ranks.iter().zip(&network.states) {
            states[*rank as usize] = *state
        }
        let away_count = insides.links_away.len();
        let convert = |link: &InnerLink, from: usize, to: usize| {
            let parts = if link.first == fast_paths::INVALID_EDGE {
                let key = (from as u32, to as u32);
                let step = steps.binary_search_by_key(&key, |step| (step.from, step.to));
                Parts::Arc(steps[step.expect("the link comes from a step")].arc)
            } else {
                Parts::Shortcut {
                    first: (away_count + link.first) as u32,
                    second: link.second as u32,
                    via: ranks[insides.links_away[link.second].base],
                }
            };
            Link {
                to: ranks[link.to],
                cost: link.cost as u32,
                parts,
            }
        };
        let away = insides.links_away.iter();
        let towards = insides.links_towards.iter();
        let mut links = Vec::with_capacity(away_count + towards.len());
        links.extend(away.map(|link| convert(link, link.base, link.to)));
        links.extend(towards.map(|link| convert(link, link.to, link.base)));
        let shift = |list: &[usize], by: usize| list.iter().map(|i| (i + by) as u32).collect();
        Hierarchy {
            links,
            first_link: [
                shift(&insides.first_away, 0),
                shift(&insides.first_towards, away_count),
            ],
            states,
            ranks,
        }
    }

    pub fn state_count(&self) -> usize {
        self.states.len()
    }

    /// The state with this rank.
    pub fn state(&self, rank: u32) -> u32 {
        self.states[rank as usize]
    }

    pub fn rank(&self, node: u32) -> u32 {
        self.ranks[node as usize]
    }

    /// The links of a state on one side.
    pub fn links_on(&self, side: usize, rank: u32) -> Range<usize> {
        let first = &self.first_link[side];
        first[rank as usize] as usize..first[rank as usize + 1] as usize
    }

    /// The links of a state on both sides.
    pub fn links_of(&self, rank: u32) -> impl Iterator<Item = usize> {
        self.links_on(0, rank).chain(self.links_on(1, rank))
    }

    /// The arcs that a link stands for, in the order of driving.
    pub fn arcs(&self, link: u32) -> Vec<u32> {
        let mut arcs = vec![];
        let mut todo = vec![link];
        while let Some(link) = todo.pop() {
            match self.links[link as usize].parts {
                Parts::Arc(arc) => arcs.push(arc),
                Parts::Shortcut { first, second, .. } => todo.extend([second, first]),
            }
        }
        arcs
    }
}

/// The lines of links are simplified, as long as they stay within one part in 1000 of their
/// length, or within 6 m for short ones.
const LINE_PRECISION: f64 = 1000.;
const LEAST_LINE_TOLERANCE: f64 = 6.;

/// The road that a link stands for, in the direction of driving.
pub struct Road {
    /// In tenths of a second, with the turns on the way but not those at its ends.
    pub time: f32,
    pub metres: f32,
    pub line: Box<[P]>,
    pub first_arc: u32,
    pub last_arc: u32,
    fingerprint: Fingerprint,
}

impl Road {
    pub fn is_way_back_of(&self, other: &Road) -> bool {
        self.fingerprint.back == other.fingerprint.along
    }
}

/// Hashes of the list of streets, in both directions. They can be put together for a longer road
/// without going through its streets again.
struct Fingerprint {
    along: u64,
    back: u64,
    /// What a hash is multiplied by when the hash of this road follows.
    shift: u64,
}

impl Fingerprint {
    fn of(street: u32) -> Fingerprint {
        let hash = (street as u64 + 1).wrapping_mul(0xD6E8FEB86659FD93);
        Fingerprint {
            along: hash,
            back: hash,
            shift: 0x9E3779B97F4A7C15,
        }
    }

    fn join(&self, next: &Fingerprint) -> Fingerprint {
        let hash =
            |first: u64, shift: u64, second: u64| first.wrapping_mul(shift).wrapping_add(second);
        Fingerprint {
            along: hash(self.along, next.shift, next.along),
            back: hash(next.back, self.shift, self.back),
            shift: self.shift.wrapping_mul(next.shift),
        }
    }
}

/// The road of every link.
pub fn roads(hierarchy: &Hierarchy, graph: &Graph) -> Vec<Road> {
    let tolerance = |metres: f32| (metres as f64 / LINE_PRECISION).max(LEAST_LINE_TOLERANCE);
    let mut roads: Vec<Road> = Vec::with_capacity(hierarchy.links.len());
    roads.resize_with(hierarchy.links.len(), || Road {
        time: 0.,
        metres: 0.,
        line: Box::new([]),
        first_arc: NONE,
        last_arc: NONE,
        fingerprint: Fingerprint::of(0),
    });
    // The parts of a shortcut belong to a state of lower rank, so they are always ready.
    for link in (0..hierarchy.state_count() as u32).flat_map(|rank| hierarchy.links_of(rank)) {
        roads[link] = match hierarchy.links[link].parts {
            Parts::Arc(arc) => {
                let metres = graph.street(arc).metres;
                Road {
                    time: graph.time(arc) as f32,
                    metres,
                    line: graph.line_along(arc, tolerance(metres)).into(),
                    first_arc: arc,
                    last_arc: arc,
                    fingerprint: Fingerprint::of(arc >> 1),
                }
            }
            Parts::Shortcut { first, second, .. } => {
                let (first, second) = (&roads[first as usize], &roads[second as usize]);
                let turn = graph.arrival_delay[first.last_arc as usize]
                    + graph.turn_cost(first.last_arc, second.first_arc);
                let metres = first.metres + second.metres;
                let line = [&first.line[..], &second.line[1..]].concat();
                Road {
                    time: first.time + second.time + turn,
                    metres,
                    line: dp(&line, tolerance(metres)).into(),
                    first_arc: first.first_arc,
                    last_arc: second.last_arc,
                    fingerprint: first.fingerprint.join(&second.fingerprint),
                }
            }
        }
    }
    roads
}
