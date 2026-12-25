//! Numbers the states such that those that are used together are close to each other in the
//! file.

use super::graph::NONE;
use super::hierarchy::Hierarchy;
use super::layout::{hilbert, Layout};
use super::network::Network;
use roadfile::fmt::par;
use std::collections::BinaryHeap;

/// Nearly every long trip uses the most important states, so these come first, whatever region
/// they are in. In a small network it is a quarter of the states.
const TOP_STATES: usize = 20_000;
/// Estimated bytes of links in a cluster of states that are climbed through together.
const CLUSTER_BYTES: u64 = 5000;

/// The ranks of the states at which trips in one region can start, and at which they can end.
pub type TripEnds = [Vec<u32>; 2];

pub fn find_trip_ends(network: &Network, hierarchy: &Hierarchy, streets: &[u32]) -> TripEnds {
    let rank = |state: u32| network.node(state).map(|node| hierarchy.rank(node));
    let mut ends = [vec![], vec![]];
    for arc in streets.iter().flat_map(|&street| network.used_arcs(street)) {
        ends[0].extend(rank(network.graph.state_after(arc)));
        ends[1].extend(rank(network.graph.tail(arc)));
        ends[1].extend(network.copies_before(arc).filter_map(rank))
    }
    for ranks in &mut ends {
        ranks.sort_unstable();
        ranks.dedup()
    }
    ends
}

pub struct Numbering {
    /// Ranks in the order of their numbers: first the most important states, then one list for
    /// each region.
    pub areas: Vec<Vec<u32>>,
    /// The number of each rank.
    numbers: Vec<u32>,
}

impl Numbering {
    pub fn new(
        network: &Network,
        hierarchy: &Hierarchy,
        layout: &Layout,
        trip_ends: &[TripEnds],
        threads: usize,
    ) -> Numbering {
        let area_of = assign_areas(hierarchy, trip_ends);
        let tree = Tree::new(hierarchy, &area_of, layout.region_count() + 1);
        let place = |rank: u32| hilbert(network.graph.position(hierarchy.state(rank)));
        let areas = par(&tree.roots, threads, |_, roots| tree.cut(roots, &place));
        let mut numbers = vec![0; hierarchy.state_count()];
        for (number, &rank) in (0..).zip(areas.iter().flatten()) {
            numbers[rank as usize] = number
        }
        Numbering { areas, numbers }
    }

    pub fn number(&self, rank: u32) -> u32 {
        self.numbers[rank as usize]
    }
}

/// Area 0 is for the most important states. Others belong to the first region where a trip can
/// start or end at them, plus one.
fn assign_areas(hierarchy: &Hierarchy, trip_ends: &[TripEnds]) -> Vec<u32> {
    let count = hierarchy.state_count();
    let mut area_of = vec![NONE; count];
    area_of[count - TOP_STATES.min(count / 4)..].fill(0);
    for (area, ends) in (1..).zip(trip_ends) {
        for &rank in ends.iter().flatten() {
            if area_of[rank as usize] == NONE {
                area_of[rank as usize] = area
            }
        }
    }
    for area in &mut area_of {
        if *area == NONE {
            *area = 1
        }
    }
    area_of
}

/// Every state hangs below the least important of the states that its links lead to, if that is
/// in the same area. A search climbs through this tree.
struct Tree {
    children: Vec<Vec<u32>>,
    /// The states of each area that do not hang below another one.
    roots: Vec<Vec<u32>>,
    /// Estimated bytes for the links of each state, and for those of all states below it too.
    bytes: Vec<u64>,
    bytes_below: Vec<u64>,
}

impl Tree {
    fn new(hierarchy: &Hierarchy, area_of: &[u32], area_count: usize) -> Tree {
        let count = hierarchy.state_count();
        let bytes: Vec<u64> = (0..count as u32)
            .map(|rank| 2 + 5 * hierarchy.links_of(rank).count() as u64)
            .collect();
        let mut tree = Tree {
            children: vec![vec![]; count],
            roots: vec![vec![]; area_count],
            bytes_below: bytes.clone(),
            bytes,
        };
        for rank in 0..count {
            let above = hierarchy.links_of(rank as u32);
            let parent = above.map(|link| hierarchy.links[link].to as usize).min();
            match parent.filter(|&parent| area_of[parent] == area_of[rank]) {
                Some(parent) => {
                    tree.bytes_below[parent] += tree.bytes_below[rank];
                    tree.children[parent].push(rank as u32)
                }
                None => tree.roots[area_of[rank] as usize].push(rank as u32),
            }
        }
        tree
    }

    /// Puts the trees below these roots into an order. Each cluster is the top of a tree, where
    /// the branches with the most bytes come first. What hangs below a full cluster is cut in
    /// the same way.
    fn cut(&self, roots: &[u32], place: &dyn Fn(u32) -> u64) -> Vec<u32> {
        let mut order = vec![];
        let mut todo = vec![roots.to_vec()];
        while let Some(mut roots) = todo.pop() {
            roots.sort_by_cached_key(|&rank| place(rank));
            for root in roots {
                let entry = |rank: u32| (self.bytes_below[rank as usize], rank);
                let mut next = BinaryHeap::from([entry(root)]);
                let mut cluster_bytes = 0;
                while let Some(&(_, rank)) = next.peek() {
                    let bytes = self.bytes[rank as usize];
                    if cluster_bytes + bytes > CLUSTER_BYTES && cluster_bytes > 0 {
                        break;
                    }
                    next.pop();
                    order.push(rank);
                    cluster_bytes += bytes;
                    // One by one, because equal places keep the order of the heap.
                    for &child in &self.children[rank as usize] {
                        next.push(entry(child))
                    }
                }
                if !next.is_empty() {
                    todo.push(next.into_iter().map(|(_, rank)| rank).collect())
                }
            }
        }
        order
    }
}
