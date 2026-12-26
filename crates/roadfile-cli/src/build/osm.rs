//! Reads an OpenStreetMap extract and keeps what matters for one vehicle.

use super::profile::{self, Delay, Rules, Vehicle};
use osmpbf::{Element, ElementReader, RelMemberType};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// Latitude and longitude in 1e-7 degree, the precision of OpenStreetMap.
pub type Position = (i32, i32);

/// Extracts cut roads off at the border, so some nodes of a way can be missing.
const MISSING: Position = (i32::MAX, 0);

pub struct Way {
    pub id: i64,
    /// Where its nodes are in [`Extract::way_nodes`].
    pub nodes: Range<usize>,
    /// Position in [`Extract::names`].
    pub name: u32,
    pub profile: profile::Way,
}

/// A turn that is forbidden, or the only one that is allowed, from one way over a node to
/// another way. Holds OSM ids.
pub struct Restriction {
    pub from: i64,
    pub via: i64,
    pub to: i64,
    pub is_only: bool,
}

/// Nodes are numbered in the order of their OSM ids.
#[derive(Default)]
pub struct Extract {
    pub ways: Vec<Way>,
    pub way_nodes: Vec<u32>,
    /// The first one is empty, for streets without a name.
    pub names: Vec<String>,
    pub restrictions: Vec<Restriction>,
    /// Restrictions that lead through a whole way. They are not supported.
    pub ignored_restrictions: usize,
    node_ids: Vec<i64>,
    positions: Vec<Position>,
    /// Nodes that the vehicle cannot pass.
    pub barriers: HashSet<u32>,
    delays: HashMap<u32, Vec<Delay>>,
}

impl Extract {
    /// Without `with_delays`, traffic lights and the like take no time.
    pub fn read(path: &str, rules: Rules, with_delays: bool) -> osmpbf::Result<Extract> {
        let mut extract = Extract {
            names: vec![String::new()],
            ..Extract::default()
        };
        // Nodes come before ways in the file, but only the nodes of roads are of interest. So
        // the first pass reads ways and relations, and the second one reads nodes.
        let mut name_ids = HashMap::new();
        let mut node_ids: Vec<i64> = vec![];
        ElementReader::from_path(path)?.for_each(|element| match element {
            Element::Way(way) => extract.add_way(&way, rules, &mut node_ids, &mut name_ids),
            Element::Relation(relation) => extract.add_restriction(&relation, rules.vehicle),
            _ => {}
        })?;
        drop(name_ids);

        extract.node_ids = node_ids.clone();
        extract.node_ids.sort_unstable();
        extract.node_ids.dedup();
        extract.way_nodes = node_ids
            .iter()
            .map(|id| extract.node(*id).expect("it is in the list"))
            .collect();
        drop(node_ids);

        extract.positions = vec![MISSING; extract.node_ids.len()];
        let mut add_node = |id, latitude, longitude, tags: Vec<(&str, &str)>| {
            let effect = profile::node(&tags, rules.vehicle);
            extract.add_node(id, (latitude, longitude), effect, with_delays)
        };
        ElementReader::from_path(path)?.for_each(|element| match element {
            Element::DenseNode(n) => add_node(n.id(), n.lat(), n.lon(), n.tags().collect()),
            Element::Node(n) => add_node(n.id(), n.lat(), n.lon(), n.tags().collect()),
            _ => {}
        })?;
        Ok(extract)
    }

    fn add_way(
        &mut self,
        way: &osmpbf::Way,
        rules: Rules,
        node_ids: &mut Vec<i64>,
        name_ids: &mut HashMap<String, u32>,
    ) {
        let tags: Vec<_> = way.tags().collect();
        let Some(mut profile) = profile::way(&tags, rules) else {
            return;
        };
        let start = node_ids.len();
        node_ids.extend(way.refs());
        if node_ids.len() - start < 2 {
            node_ids.truncate(start);
            return;
        }
        let name = match std::mem::take(&mut profile.name) {
            name if name.is_empty() => 0,
            name => *name_ids.entry(name).or_insert_with_key(|name| {
                self.names.push(name.clone());
                self.names.len() as u32 - 1
            }),
        };
        self.ways.push(Way {
            id: way.id(),
            nodes: start..node_ids.len(),
            name,
            profile,
        })
    }

    fn add_restriction(&mut self, relation: &osmpbf::Relation, vehicle: Vehicle) {
        let tags: Vec<_> = relation.tags().collect();
        let get = |key: &str| profile::get(&tags, key);
        if get("type") != Some("restriction") {
            return;
        }
        let is_ours = |name: &str| [vehicle.key(), "motor_vehicle", "vehicle"].contains(&name);
        let exceptions = get("except").unwrap_or("");
        if exceptions.split(';').any(|item| is_ours(item.trim())) {
            return;
        }
        let kind = get(&format!("restriction:{}", vehicle.key()))
            .or(get("restriction:motor_vehicle"))
            .or(get("restriction:vehicle"))
            .or(get("restriction"))
            .unwrap_or("");
        let is_only = kind.starts_with("only_");
        if !is_only && !kind.starts_with("no_") {
            return;
        }
        let (mut from, mut via, mut to) = (vec![], vec![], vec![]);
        for member in relation.members() {
            match (member.role().unwrap_or(""), member.member_type) {
                ("from", RelMemberType::Way) => from.push(member.member_id),
                ("to", RelMemberType::Way) => to.push(member.member_id),
                ("via", RelMemberType::Node) => via.push(member.member_id),
                ("via", RelMemberType::Way) => {
                    self.ignored_restrictions += 1;
                    return;
                }
                _ => {}
            }
        }
        let [via] = via[..] else {
            return;
        };
        for &from in &from {
            for &to in &to {
                self.restrictions.push(Restriction {
                    from,
                    via,
                    to,
                    is_only,
                })
            }
        }
    }

    fn add_node(&mut self, id: i64, place: (f64, f64), effect: profile::Node, with_delays: bool) {
        let Some(node) = self.node(id) else {
            return;
        };
        let round = |degrees: f64| (degrees * 1e7).round() as i32;
        self.positions[node as usize] = (round(place.0), round(place.1));
        if effect.is_barrier {
            self.barriers.insert(node);
        }
        if with_delays && !effect.delays.is_empty() {
            self.delays.insert(node, effect.delays);
        }
    }

    /// The number of the node with this OSM id, if it is part of a road.
    pub fn node(&self, id: i64) -> Option<u32> {
        self.node_ids.binary_search(&id).ok().map(|i| i as u32)
    }

    pub fn node_count(&self) -> usize {
        self.node_ids.len()
    }

    pub fn position(&self, node: u32) -> Position {
        self.positions[node as usize]
    }

    pub fn is_missing(&self, node: u32) -> bool {
        self.position(node) == MISSING
    }

    pub fn delays_at(&self, node: u32) -> &[Delay] {
        self.delays.get(&node).map_or(&[], |delays| delays)
    }
}

/// Length in metres of a straight line, computed as OSRM does.
pub fn distance(a: Position, b: Position) -> f64 {
    const EARTH_RADIUS: f64 = 6372797.560856;
    let radians = |x: i32| (x as f64 / 1e7).to_radians();
    let (lat_a, lat_b) = (radians(a.0), radians(b.0));
    let (north, east) = (lat_b - lat_a, radians(b.1) - radians(a.1));
    2. * EARTH_RADIUS
        * ((north / 2.).sin().powi(2) + lat_a.cos() * lat_b.cos() * (east / 2.).sin().powi(2))
            .sqrt()
            .min(1.)
            .asin()
}
