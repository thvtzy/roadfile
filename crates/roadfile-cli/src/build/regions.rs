//! Writes the regions: for each one, all links that the cheapest trip from there to anywhere, or
//! from anywhere to there, can use, and nothing else.

use super::graph::NONE;
use super::lines::LineGroup;
use super::numbering::TripEnds;
use super::Plan;
use roadfile::fmt::{pack, vi, zz};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

pub fn write_regions(
    plan: &Plan,
    trip_ends: &[TripEnds],
    groups: &[LineGroup],
    threads: usize,
) -> Vec<Vec<u8>> {
    // Some regions take much longer than others, so every thread takes the next one when it is
    // done.
    let next = AtomicUsize::new(0);
    let blocks = Mutex::new(vec![vec![]; trip_ends.len()]);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                let mut search = Search::new(plan);
                loop {
                    let region = next.fetch_add(1, Ordering::Relaxed);
                    let Some(ends) = trip_ends.get(region) else {
                        break;
                    };
                    let states = search.find_links(region as u32, ends);
                    let block = write_region(&search, region as u32, &states, groups);
                    blocks.lock().unwrap()[region] = block
                }
            });
        }
    });
    blocks.into_inner().unwrap()
}

/// Finds the links that regions need, by climbing through the hierarchy from every state where
/// trips can start or end.
struct Search<'a> {
    plan: &'a Plan,
    /// The cost of getting to each state in the current search, or NONE.
    costs: Vec<u32>,
    /// The last region that uses each link.
    used_by: Vec<u32>,
}

impl<'a> Search<'a> {
    fn new(plan: &'a Plan) -> Search<'a> {
        Search {
            plan,
            costs: vec![NONE; plan.hierarchy.state_count()],
            used_by: vec![NONE; plan.hierarchy.links.len()],
        }
    }

    /// Marks the links that a region needs. Returns the ranks of its states, sorted by their
    /// numbers.
    fn find_links(&mut self, region: u32, ends: &TripEnds) -> Vec<u32> {
        let mut states: Vec<u32> = ends.concat();
        for (side, starts) in ends.iter().enumerate() {
            for &start in starts {
                self.climb(region, side, start, &mut states)
            }
        }
        states.sort_unstable_by_key(|&rank| self.plan.numbering.number(rank));
        states.dedup();
        states
    }

    /// Marks all links on the cheapest ways up from one state, and adds their states.
    fn climb(&mut self, region: u32, side: usize, start: u32, states: &mut Vec<u32>) {
        let hierarchy = &self.plan.hierarchy;
        let costs = &mut self.costs;
        // A state is no use when a link from the other side shows a cheaper way to it: the
        // cheapest trip does not climb through it.
        let has_detour = |costs: &[u32], rank: u32, cost: u32| {
            hierarchy.links_on(1 - side, rank).any(|link| {
                let link = &hierarchy.links[link];
                let known = costs[link.to as usize];
                known != NONE && known + link.cost < cost
            })
        };
        let mut queue = BinaryHeap::from([Reverse((0, start))]);
        let mut touched = vec![start];
        let mut settled = vec![];
        costs[start as usize] = 0;
        while let Some(Reverse((cost, rank))) = queue.pop() {
            if costs[rank as usize] < cost || has_detour(costs, rank, cost) {
                continue;
            }
            settled.push(rank);
            for link in hierarchy.links_on(side, rank) {
                let link = &hierarchy.links[link];
                let known = &mut costs[link.to as usize];
                let cost = cost + link.cost;
                if cost < *known {
                    if *known == NONE {
                        touched.push(link.to)
                    }
                    *known = cost;
                    queue.push(Reverse((cost, link.to)))
                }
            }
        }
        // Now all costs are known, so more detours show.
        settled.retain(|&rank| !has_detour(costs, rank, costs[rank as usize]));
        let useful: HashSet<u32> = settled.iter().copied().collect();
        for &rank in &settled {
            for i in hierarchy.links_on(side, rank) {
                let link = &hierarchy.links[i];
                let is_cheapest = costs[rank as usize] + link.cost == costs[link.to as usize];
                if self.used_by[i] != region && is_cheapest && useful.contains(&link.to) {
                    self.used_by[i] = region;
                    states.extend([rank, link.to])
                }
            }
        }
        for rank in touched {
            costs[rank as usize] = NONE
        }
    }
}

/// `roadfile::blocks::Region` reads this block.
fn write_region(search: &Search, region: u32, states: &[u32], groups: &[LineGroup]) -> Vec<u8> {
    let plan = search.plan;
    let [mut ids, mut counts, mut targets, mut places, mut costs, mut groups_column] =
        [(); 6].map(|_| vec![]);
    let numbers: Vec<u32> = states
        .iter()
        .map(|&rank| plan.numbering.number(rank))
        .collect();
    let mut needed_groups: Vec<usize> = vec![];
    let mut next_number = 0;
    for (i, &rank) in states.iter().enumerate() {
        let number = numbers[i];
        vi(&mut ids, (number - next_number) as u64);
        next_number = number + 1;
        let (mut last_target, mut next_place) = (i as i64, 0);
        let mut count = 0;
        for (place, neighbour) in plan.neighbours(rank).iter().enumerate() {
            let link_costs = neighbour.links.map(|link| {
                let link = link.filter(|&link| search.used_by[link as usize] == region)?;
                Some(plan.hierarchy.links[link as usize].cost as u64)
            });
            match link_costs {
                [None, None] => continue,
                [Some(away), None] => vi(&mut costs, away << 2 | 1),
                [None, Some(towards)] => vi(&mut costs, towards << 2 | 2),
                [Some(away), Some(towards)] if away == towards => vi(&mut costs, away << 2 | 3),
                [Some(away), Some(towards)] => {
                    vi(&mut costs, away << 2);
                    zz(&mut costs, towards as i64 - away as i64)
                }
            }
            count += 1;
            let target = numbers.binary_search(&plan.numbering.number(neighbour.to));
            let target = target.expect("both ends of a used link are in the region") as i64;
            zz(&mut targets, last_target - target);
            last_target = target;
            vi(&mut places, (place - next_place) as u64);
            next_place = place + 1
        }
        vi(&mut counts, count);
        if count > 0 {
            let group = groups.partition_point(|group| group.first_state <= number) - 1;
            if needed_groups.last() != Some(&group) {
                needed_groups.push(group)
            }
        }
    }
    let size = |group: &LineGroup| (group.lines.len() + group.street_lists.len()) as u64;
    let mut next_group = 0;
    for i in needed_groups {
        let skipped = &groups[next_group..i];
        let skipped_states = skipped.iter().map(|group| group.state_count as u64);
        vi(&mut groups_column, skipped_states.sum());
        vi(&mut groups_column, skipped.iter().map(size).sum());
        vi(&mut groups_column, groups[i].state_count as u64);
        vi(&mut groups_column, groups[i].lines.len() as u64);
        vi(&mut groups_column, groups[i].street_lists.len() as u64);
        next_group = i + 1
    }
    pack(&[&ids, &counts, &targets, &places, &costs, &groups_column])
}
