//! Cuts OSM ways into streets, which run from one junction to the next.

use super::graph::{Graph, Street, NONE};
use super::osm::{distance, Extract, Position};
use super::stats::Stats;
use roadfile::fmt::P;

/// The graph without anything about turns, and how it relates to OSM nodes.
pub struct Cut {
    pub graph: Graph,
    /// The OSM nodes at the ends of each street.
    pub end_nodes: Vec<[u32; 2]>,
    /// The junction at each OSM node, or NONE. Barriers have none, because they have a separate
    /// dead end for every street.
    pub junction_at: Vec<u32>,
    tiny_streets: usize,
}

/// Adds the streets to an empty graph.
pub fn cut(mut graph: Graph, extract: &mut Extract, stats: &mut Stats) -> Cut {
    graph.names = std::mem::take(&mut extract.names);
    let mut cut = Cut {
        graph,
        end_nodes: vec![],
        junction_at: vec![NONE; extract.node_count()],
        tiny_streets: 0,
    };
    let uses = count_uses(extract);
    let mut loops = 0;
    for (way, osm_way) in extract.ways.iter().enumerate() {
        let nodes: Vec<u32> = extract.way_nodes[osm_way.nodes.clone()]
            .iter()
            .copied()
            .filter(|&node| !extract.is_missing(node))
            .collect();
        if nodes.len() < 2 {
            continue;
        }
        let mut cuts = vec![0];
        for i in 1..nodes.len() {
            if uses[nodes[i] as usize] < 2 && i + 1 < nodes.len() {
                continue;
            }
            // The hierarchy has no links from a state to itself, so a loop back to the same
            // junction gets another junction halfway.
            let start = cuts[cuts.len() - 1];
            if nodes[start] == nodes[i] && i - start >= 2 {
                cuts.push((start + i) / 2);
                loops += 1
            }
            cuts.push(i)
        }
        let way_metres = length(extract, &nodes).max(1.);
        for ends in cuts.windows(2) {
            cut.add_street(extract, way as u32, &nodes[ends[0]..=ends[1]], way_metres)
        }
    }
    stats.report(
        "segments shorter than the 1 m grid (kept)",
        cut.tiny_streets,
    );
    stats.report("closed loops split", loops);
    cut
}

/// How often roads use each node. The end of a way counts double, so that 2 always means that
/// streets end here.
fn count_uses(extract: &Extract) -> Vec<u8> {
    let mut uses = vec![0u8; extract.node_count()];
    for way in &extract.ways {
        let nodes = &extract.way_nodes[way.nodes.clone()];
        for (i, &node) in nodes.iter().enumerate() {
            let is_end = i == 0 || i + 1 == nodes.len();
            let uses = &mut uses[node as usize];
            *uses = uses.saturating_add(if is_end { 2 } else { 1 })
        }
    }
    for &barrier in &extract.barriers {
        uses[barrier as usize] = 2
    }
    uses
}

fn length(extract: &Extract, nodes: &[u32]) -> f64 {
    let pieces = nodes.windows(2);
    pieces
        .map(|w| distance(extract.position(w[0]), extract.position(w[1])))
        .sum()
}

/// To the grid of 1e-5 degree, or about 1 m, that road files use.
fn to_grid(position: Position) -> P {
    let round = |x: i32| (x as f64 / 100.).round() as i32;
    (round(position.0), round(position.1))
}

impl Cut {
    /// `way_metres` is the length of the whole way.
    fn add_street(&mut self, extract: &Extract, way: u32, nodes: &[u32], way_metres: f64) {
        let (first, last) = (nodes[0], nodes[nodes.len() - 1]);
        if nodes.len() == 2 && first == last {
            return;
        }
        let osm_way = &extract.ways[way as usize];
        let profile = &osm_way.profile;
        let ends = [first, last].map(|node| self.junction(extract, node));

        let points = &mut self.graph.points;
        let first_point = points.len();
        for &node in nodes {
            let point = to_grid(extract.position(node));
            if points.len() == first_point || points[points.len() - 1] != point {
                points.push(point)
            }
        }
        // Everything else relies on lines with at least two points.
        if points.len() == first_point + 1 {
            points.push(points[first_point]);
            self.tiny_streets += 1
        }

        let mut metres = 0.;
        let (mut time, mut cost) = ([0u32; 2], [0u32; 2]);
        for piece in nodes.windows(2) {
            let piece_metres = distance(extract.position(piece[0]), extract.position(piece[1]));
            metres += piece_metres;
            for (d, direction) in profile.directions.iter().enumerate() {
                if !direction.open {
                    continue;
                }
                let seconds = if profile.duration > 0. {
                    profile.duration as f64 * piece_metres / way_metres
                } else {
                    piece_metres / (direction.speed as f64 / 3.6)
                };
                // OSRM rounds every piece on its own as well.
                let tenths = |x: f64| x.round().max(1.) as u32;
                time[d] += tenths(seconds * 10.);
                cost[d] += tenths(seconds * 10. / direction.rate.max(0.01) as f64)
            }
        }
        for &node in &nodes[1..nodes.len() - 1] {
            for delay in extract.delays_at(node) {
                for d in 0..2 {
                    // Without a junction there is no more important road to wait for.
                    if delay.applies_to(d) && !delay.minor_road_only {
                        time[d] += delay.time;
                        cost[d] += delay.time
                    }
                }
            }
        }

        self.end_nodes.push([first, last]);
        self.graph.streets.push(Street {
            ends,
            name: osm_way.name,
            way,
            first_point: first_point as u32,
            end_point: self.graph.points.len() as u32,
            metres: metres as f32,
            time,
            cost,
            open: profile.directions.map(|direction| direction.open),
            local_access: profile.directions.map(|direction| direction.local_access),
            speed: profile.directions.map(|direction| direction.speed),
            roundabout: profile.roundabout,
            link_road: profile.link_road,
            can_snap: profile.can_snap,
        })
    }

    fn junction(&mut self, extract: &Extract, node: u32) -> u32 {
        let known = self.junction_at[node as usize];
        if known != NONE {
            return known;
        }
        let junction = self.graph.junctions.len() as u32;
        self.graph.junctions.push(to_grid(extract.position(node)));
        if !extract.barriers.contains(&node) {
            self.junction_at[node as usize] = junction
        }
        junction
    }
}
