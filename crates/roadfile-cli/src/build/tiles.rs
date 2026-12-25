//! Writes shapes, names and times of streets: once for tiles, with everything that is needed to
//! start or end a trip there, and once more for main streets, with less detail.

use super::lines::write_line;
use super::network::Network;
use super::Plan;
use roadfile::fmt::{pack, par, vi, zz, P};
use std::collections::HashMap;

/// How many streets are read at once when a route needs a main street.
pub const STREETS_PER_MAIN_BLOCK: usize = 600;

/// What the flags of a street in a tile mean. Those with two values are shifted by the direction.
mod flag {
    pub const OPEN: u8 = 1;
    pub const NO_SNAP: u8 = 4;
    /// Repeats a hint. The reader does not need it.
    pub const ROUNDABOUT: u8 = 8;
    pub const LOCAL_ACCESS: u8 = 16;
    pub const LEADS_TO_COPY: u8 = 32;
    pub const COPIES_BEFORE: u8 = 128;
}

/// Names of the streets in one block. Each name is stored once.
#[derive(Default)]
struct Names {
    ids: HashMap<u32, u64>,
    column: Vec<u8>,
}

impl Names {
    fn id(&mut self, network: &Network, name: u32) -> u64 {
        let next_id = self.ids.len() as u64;
        *self.ids.entry(name).or_insert_with(|| {
            let text = network.graph.names[name as usize].as_bytes();
            vi(&mut self.column, text.len() as u64);
            self.column.extend(text);
            next_id
        })
    }
}

/// `roadfile::blocks::MainStreets` reads these blocks.
pub fn write_main_streets(plan: &Plan, threads: usize) -> Vec<Vec<u8>> {
    let network = &plan.network;
    let blocks: Vec<&[u32]> = plan
        .layout
        .main_streets
        .chunks(STREETS_PER_MAIN_BLOCK)
        .collect();
    par(&blocks, threads, |_, streets| {
        let [mut hints, mut starts, mut points, mut steps, mut times, mut name_ids] =
            [(); 6].map(|_| vec![]);
        let mut names = Names::default();
        let mut last: P = (0, 0);
        for &id in *streets {
            let street = &network.graph.streets[id as usize];
            let line = network.graph.drawn_line(id);
            hints.push(network.hints(id));
            zz(&mut starts, (line[0].0 - last.0) as i64);
            zz(&mut starts, (line[0].1 - last.1) as i64);
            last = line[line.len() - 1];
            write_line(&mut points, &mut steps, line[0], &line);
            let direction = if street.open[0] { 0 } else { 1 };
            vi(&mut times, street.time[direction] as u64);
            vi(&mut name_ids, names.id(network, street.name))
        }
        pack(&[
            &hints,
            &starts,
            &points,
            &steps,
            &times,
            &name_ids,
            &names.column,
        ])
    })
}

pub struct TileBlock {
    pub bytes: Vec<u8>,
    pub street_count: usize,
    /// South, west, north and east of the streets where trips can start or end, in 1e-5 degree.
    /// None if there are no such streets.
    pub bounds: Option<[i32; 4]>,
}

pub fn write_tiles(plan: &Plan, threads: usize) -> Vec<TileBlock> {
    par(&plan.layout.tiles, threads, |_, tile| {
        write_tile(plan, &plan.layout.streets()[tile.clone()])
    })
}

/// `roadfile::blocks::Tile` reads this block.
fn write_tile(plan: &Plan, streets: &[u32]) -> TileBlock {
    let network = &plan.network;
    let graph = &network.graph;
    let [mut all_flags, mut ends, mut starts, mut points, mut steps, mut costs, mut name_ids, mut hints] =
        [(); 8].map(|_| vec![]);
    let mut names = Names::default();
    let mut bounds: Option<[i32; 4]> = None;
    let mut last: P = (0, 0);
    let mut last_from = 0;
    // 0 means that the road network ends there.
    let number = |state: u32| match network.node(state) {
        Some(node) => plan.numbering.number(plan.hierarchy.rank(node)) as i64 + 1,
        None => 0,
    };
    for &id in streets {
        let street = &graph.streets[id as usize];
        let line = graph.drawn_line(id);
        let arcs = || network.used_arcs(id);
        let mut flags = 0;
        if street.can_snap {
            for p in &line {
                let [south, west, north, east] = bounds.unwrap_or([p.0, p.1, p.0, p.1]);
                bounds = Some([south.min(p.0), west.min(p.1), north.max(p.0), east.max(p.1)])
            }
        } else {
            flags |= flag::NO_SNAP
        }
        if street.roundabout {
            flags |= flag::ROUNDABOUT
        }

        let [from, to] = street.ends.map(number);
        zz(&mut ends, from - last_from);
        zz(&mut ends, to - from);
        last_from = from;
        let mut entering_local_access = 0;
        for arc in arcs() {
            let direction = arc & 1;
            flags |= flag::OPEN << direction;
            if graph.enters_local_access[arc as usize] {
                entering_local_access |= 1 << direction
            }
        }
        if entering_local_access != 0 {
            flags |= flag::LOCAL_ACCESS;
            vi(&mut ends, entering_local_access)
        }
        for arc in arcs() {
            let direction = arc & 1;
            let junction = [to, from][direction as usize];
            let state = number(graph.state_after(arc));
            if state != junction {
                flags |= flag::LEADS_TO_COPY << direction;
                zz(&mut ends, state - junction)
            }
        }
        let copies: Vec<(u32, u32)> = arcs()
            .flat_map(|arc| network.copies_before(arc).map(move |copy| (arc, copy)))
            .collect();
        if !copies.is_empty() {
            flags |= flag::COPIES_BEFORE;
            vi(&mut ends, copies.len() as u64);
            for (arc, copy) in copies {
                vi(&mut ends, (number(copy) as u64) << 1 | (arc & 1) as u64);
                // The format has room for extra time in the other bits.
                vi(&mut ends, (graph.entry_cost(copy, arc) > 0) as u64)
            }
        }
        all_flags.push(flags);
        hints.push(network.hints(id));

        zz(&mut starts, (line[0].0 - last.0) as i64);
        zz(&mut starts, (line[0].1 - last.1) as i64);
        last = line[0];
        write_line(&mut points, &mut steps, line[0], &line);
        let mut other_cost = None;
        for arc in arcs() {
            let direction = (arc & 1) as usize;
            let (cost, time) = (street.cost[direction], street.time[direction]);
            match other_cost {
                None => vi(&mut costs, cost as u64),
                Some(other) => zz(&mut costs, cost as i64 - other),
            }
            other_cost = Some(cost as i64);
            zz(&mut costs, time as i64 - cost as i64);
            vi(&mut costs, graph.leaving_cost[arc as usize].round() as u64);
            vi(&mut costs, graph.entering_cost[arc as usize].round() as u64)
        }
        vi(&mut name_ids, names.id(network, street.name))
    }
    let bytes = pack(&[
        &all_flags,
        &ends,
        &starts,
        &points,
        &steps,
        &costs,
        &name_ids,
        &hints,
        &names.column,
    ]);
    TileBlock {
        bytes,
        street_count: streets.len(),
        bounds,
    }
}
