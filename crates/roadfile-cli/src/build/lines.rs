//! Writes the roads of links, in groups of neighbouring states. A group has two blocks: lines to
//! draw, with lengths and times, and lists of the streets that each road is made of.

use super::Plan;
use roadfile::fmt::{pack, par, vi, zz, P};

/// Estimated bytes of lines in one group, before compression.
const GROUP_BYTES: usize = 12_000;

/// The blocks of consecutive states.
pub struct LineGroup {
    pub first_state: u32,
    pub state_count: u32,
    pub lines: Vec<u8>,
    pub street_lists: Vec<u8>,
}

/// Links to the same more important state.
pub struct Neighbour {
    /// The rank of that state.
    pub to: u32,
    /// The link on each side.
    pub links: [Option<u32>; 2],
}

impl Neighbour {
    /// One road is enough for two links that use the same streets in opposite directions.
    fn shares_road(&self, plan: &Plan) -> bool {
        match self.links {
            [Some(away), Some(towards)] => {
                let [away, towards] = [away, towards].map(|link| &plan.roads[link as usize]);
                towards.is_way_back_of(away)
            }
            _ => false,
        }
    }

    /// The sides on which a road is stored, with the link.
    fn stored(&self, plan: &Plan) -> impl Iterator<Item = (usize, u32)> {
        let [away, towards] = self.links;
        let towards = towards.filter(|_| !self.shares_road(plan));
        let sides = [away, towards].into_iter().enumerate();
        sides.filter_map(|(side, link)| Some((side, link?)))
    }
}

impl Plan {
    /// The links of a state in the order of the file: the highest number first, which usually is
    /// the least important state.
    pub fn neighbours(&self, rank: u32) -> Vec<Neighbour> {
        let links = &self.hierarchy.links;
        let mut neighbours: Vec<Neighbour> = self
            .hierarchy
            .links_on(0, rank)
            .map(|link| Neighbour {
                to: links[link].to,
                links: [Some(link as u32), None],
            })
            .collect();
        for link in self.hierarchy.links_on(1, rank) {
            let to = links[link].to;
            match neighbours.iter_mut().find(|known| known.to == to) {
                Some(known) => known.links[1] = Some(link as u32),
                None => neighbours.push(Neighbour {
                    to,
                    links: [None, Some(link as u32)],
                }),
            }
        }
        neighbours.sort_by_key(|neighbour| self.numbering.number(neighbour.to));
        neighbours.reverse();
        neighbours
    }

    /// The time of a link minus its cost, in tenths of a second. The search only knows costs.
    fn extra_time(&self, link: u32) -> i64 {
        let road = &self.roads[link as usize];
        let graph = &self.network.graph;
        let time = road.time
            + graph.entering_cost[road.first_arc as usize]
            + graph.leaving_cost[road.last_arc as usize];
        time.round() as i64 - self.hierarchy.links[link as usize].cost as i64
    }
}

pub fn write_groups(plan: &Plan, threads: usize) -> Vec<LineGroup> {
    let groups = cut_into_groups(plan);
    let blocks = par(&groups, threads, |_, ranks| write_group(plan, ranks));
    let mut first_state = 0;
    let mut line_groups = vec![];
    for (ranks, [lines, street_lists]) in groups.iter().zip(blocks) {
        let state_count = ranks.len() as u32;
        line_groups.push(LineGroup {
            first_state,
            state_count,
            lines,
            street_lists,
        });
        first_state += state_count
    }
    line_groups
}

/// Lists of ranks, in the order of their numbers.
fn cut_into_groups(plan: &Plan) -> Vec<Vec<u32>> {
    let estimate = |rank: u32| -> usize {
        let neighbours = plan.neighbours(rank);
        let stored = neighbours.iter().flat_map(|n| n.stored(plan));
        let bytes = stored.map(|(_, link)| 4 + 3 * plan.roads[link as usize].line.len());
        6 + bytes.sum::<usize>()
    };
    let mut groups = vec![];
    for area in &plan.numbering.areas {
        let (mut group, mut group_bytes) = (vec![], 0);
        for &rank in area {
            let bytes = estimate(rank);
            if group_bytes + bytes > GROUP_BYTES && !group.is_empty() {
                groups.push(std::mem::take(&mut group));
                group_bytes = 0
            }
            group.push(rank);
            group_bytes += bytes
        }
        if !group.is_empty() {
            groups.push(group)
        }
    }
    groups
}

/// Streets with consecutive numbers, driven one after the other.
struct Run {
    first: u32,
    count: u32,
    /// Driven against the line, with street numbers counting down.
    backwards: bool,
}

impl Run {
    fn last(&self) -> u32 {
        if self.backwards {
            self.first - (self.count - 1)
        } else {
            self.first + (self.count - 1)
        }
    }

    fn goes_on_with(&self, street: u32, backwards: bool) -> bool {
        self.backwards == backwards
            && if backwards {
                street + 1 == self.last()
            } else {
                street == self.last() + 1
            }
    }
}

/// The streets of a link, from the less to the more important state.
fn runs(plan: &Plan, side: usize, link: u32) -> Vec<Run> {
    let mut arcs = plan.hierarchy.arcs(link);
    if side == 1 {
        arcs.reverse();
        arcs.iter_mut().for_each(|arc| *arc ^= 1)
    }
    let mut runs: Vec<Run> = vec![];
    for arc in arcs {
        let street = plan.layout.number(arc >> 1);
        let backwards = arc & 1 == 1;
        match runs.last_mut() {
            Some(run) if run.goes_on_with(street, backwards) => run.count += 1,
            _ => runs.push(Run {
                first: street,
                count: 1,
                backwards,
            }),
        }
    }
    runs
}

/// `roadfile::blocks::find_roads` reads these blocks.
fn write_group(plan: &Plan, ranks: &[u32]) -> [Vec<u8>; 2] {
    let [mut counts, mut starts, mut flags, mut times, mut lengths, mut points, mut steps] =
        [(); 7].map(|_| vec![]);
    let [mut run_counts, mut runs_column] = [(); 2].map(|_| vec![]);
    let mut last_start: P = (0, 0);
    let mut last_street = 0;
    for &rank in ranks {
        let start = plan.network.graph.position(plan.hierarchy.state(rank));
        zz(&mut starts, (start.0 - last_start.0) as i64);
        zz(&mut starts, (start.1 - last_start.1) as i64);
        last_start = start;
        let neighbours = plan.neighbours(rank);
        vi(&mut counts, neighbours.len() as u64);
        for neighbour in &neighbours {
            let [away, towards] = neighbour.links.map(|link| link.is_some());
            // One road is stored for all sides that are open.
            let has_one_road = !(away && towards) || neighbour.shares_road(plan);
            flags.push(away as u8 | (towards as u8) << 1 | (has_one_road as u8) << 2);
            for link in neighbour.links.into_iter().flatten() {
                zz(&mut times, plan.extra_time(link))
            }
            for (side, link) in neighbour.stored(plan) {
                let road = &plan.roads[link as usize];
                vi(&mut lengths, road.metres.round() as u64);
                let mut line = road.line.to_vec();
                if side == 1 {
                    line.reverse()
                }
                write_line(&mut points, &mut steps, start, &line);
                let runs = runs(plan, side, link);
                vi(&mut run_counts, runs.len() as u64 - 1);
                for run in runs {
                    zz(&mut runs_column, run.first as i64 - last_street);
                    let more = run.count as u64 - 1;
                    vi(&mut runs_column, more << 1 | run.backwards as u64);
                    last_street = run.last() as i64
                }
            }
        }
    }
    let lines = [
        &counts[..],
        &starts,
        &flags,
        &times,
        &lengths,
        &points,
        &steps,
    ];
    [pack(&lines), pack(&[&run_counts, &runs_column])]
}

/// Stores a line whose first point is known to the reader.
pub fn write_line(points: &mut Vec<u8>, steps: &mut Vec<u8>, start: P, line: &[P]) {
    vi(points, line.len() as u64 - 2);
    let mut last = start;
    for &point in &line[1..] {
        zz(steps, (point.0 - last.0) as i64);
        zz(steps, (point.1 - last.1) as i64);
        last = point
    }
}
