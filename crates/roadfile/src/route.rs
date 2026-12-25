//! Finds the fastest route, asking for as little of the file as possible.
//!
//! A route needs at most four rounds of reading after the header:
//! 1. the tiles around both ends, to find the nearest roads, and the regions they belong to;
//! 2. more of those, if the nearest road is far away or just across a border;
//! 3. lines and street lists of the links the route uses;
//! 4. the streets themselves, for names and directions.

use crate::blocks::{
    find_roads, BadFile, Block, Entry, Fork, Header, LinkRoad, MainStreets, Range, Region, Run,
    Street, Tile, NONE,
};
use crate::directions::{directions, Leg, Piece};
use crate::fmt::{inflate, metres, nearest, P};
use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeSet, BinaryHeap, HashMap};

/// Read this many bytes first and give them to [`Road::open`]. Normal headers fit.
pub const FIRST_READ: u64 = 26_000;
/// The most reads for one route, including the header.
pub const MOST_READS: usize = 40;
const MOST_READS_PER_ROUND: usize = 14;
/// Blocks closer together than this are read in one go, with the bytes in between.
const JOIN_GAP: u64 = 6_000;
/// Look at least this far for the nearest road, in metres.
const NEAR: f64 = 60.0;
/// Do not look further than this, in metres.
const FAR: f64 = 50_000.0;
/// Forget old blocks between trips once they take more memory than this.
const MEMORY_LIMIT: usize = 64 << 20;

/// Longitude and latitude in degrees.
type Point = (f64, f64);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Detail {
    /// Time, distance and a line that is good enough to draw.
    Line,
    /// Also the exact line and directions.
    Full,
}

/// Where a trip really starts or ends: the nearest point on a road.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Snap {
    pub point: Point,
    /// Distance from the point that was asked for.
    pub metres: f64,
    /// There is a closer road, but it has no connection to the main road network.
    pub isolated: bool,
}

#[derive(Clone, Debug)]
pub struct Route {
    pub seconds: f64,
    pub metres: f64,
    /// What the search minimised: tenths of a second, plus penalties.
    pub cost: u64,
    /// Latitude and longitude in 1/100,000 degree. Exact if there are legs, else simplified.
    pub line: Vec<P>,
    pub ends: [Snap; 2],
    /// Empty unless [`Detail::Full`] was asked for.
    pub legs: Vec<Leg>,
    /// Streets driven, for tests.
    pub streets: usize,
    /// How often the route turns round in the middle of the road, for tests.
    pub turns_round: usize,
}

#[derive(Clone, Debug)]
pub enum Outcome {
    /// Fetch these ranges, call [`Road::supply`], then ask again.
    Need {
        ranges: Vec<Range>,
        /// The simplified route, if it is known already.
        so_far: Option<Box<Route>>,
    },
    Found(Box<Route>),
    /// There is no road near the start (0) or the end (1).
    NoRoadNear(usize),
    NoRoute,
}

struct Fetch {
    ranges: Vec<Range>,
    /// Block, which range it is in, where it starts there, and its length.
    blocks: Vec<(Block, usize, usize, usize)>,
}

/// Stops a computation that needs more data.
struct Wait {
    fetch: Fetch,
    so_far: Option<Box<Route>>,
}

/// The nearest road to one end of the trip.
struct Hit {
    tile: u32,
    street: usize,
    /// Share of the street's line that lies before the nearest point.
    share: f64,
    snap: Snap,
}

/// Best known way to a state: cost, previous position, and the link used. NONE: a first state.
#[derive(Clone, Copy)]
struct Reached {
    cost: u64,
    from: u32,
    link: u32,
}

pub struct Road {
    header: Header,
    regions: HashMap<u32, Region>,
    tiles: HashMap<u32, Tile>,
    main: HashMap<u32, MainStreets>,
    /// Lines and street lists, unpacked.
    links: HashMap<Block, Vec<u8>>,
    memory: usize,
    pending: Option<Fetch>,
    trip: Option<(Point, Point)>,
    reads: usize,
}

fn length(line: &[P]) -> f64 {
    line.windows(2).map(|w| metres(w[0], w[1])).sum()
}

fn round(point: (f64, f64)) -> P {
    (point.0.round() as i32, point.1.round() as i32)
}

/// The part of a line between two shares of its length, with exact end points.
fn cut(line: &[P], from: f64, to: f64, first: P, last: P) -> Vec<P> {
    let total = length(line);
    let mut done = 0.0;
    let mut part = vec![first];
    for (i, w) in line.windows(2).enumerate() {
        if i > 0 && done > from * total && done < to * total {
            part.push(w[0]);
        }
        done += metres(w[0], w[1]);
    }
    part.push(last);
    part
}

/// Share of a street that is driven before reaching a point on it.
fn before(direction: usize, share: f64) -> f64 {
    if direction == 0 {
        share
    } else {
        1.0 - share
    }
}

impl Road {
    pub fn open(first_bytes: &[u8]) -> Result<Road, BadFile> {
        Ok(Road {
            header: Header::parse(first_bytes)?,
            regions: HashMap::new(),
            tiles: HashMap::new(),
            main: HashMap::new(),
            links: HashMap::new(),
            memory: 0,
            pending: None,
            trip: None,
            reads: 1,
        })
    }

    /// Drops everything but the header.
    pub fn forget(&mut self) {
        self.regions.clear();
        self.tiles.clear();
        self.main.clear();
        self.links.clear();
        self.memory = 0;
        self.pending = None;
        self.trip = None;
    }

    /// South, west, north and east of the area with roads, in degrees.
    pub fn bounds(&self) -> [f64; 4] {
        let boxes = self.header.tile_boxes.iter().filter(|b| **b != [0; 4]);
        let mut all = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];
        for b in boxes {
            all = [
                all[0].min(b[0]),
                all[1].min(b[1]),
                all[2].max(b[2]),
                all[3].max(b[3]),
            ];
        }
        all.map(|x| x as f64 / 1000.0)
    }

    /// Hands over the bytes of the ranges that were asked for last, in the same order.
    pub fn supply(&mut self, bytes: &[impl AsRef<[u8]>]) -> Result<(), &'static str> {
        let fetch = self.pending.take().ok_or("nothing was asked for")?;
        let fits = |(range, bytes): (&Range, &_)| {
            let bytes: &[u8] = AsRef::as_ref(bytes);
            bytes.len() as u64 == range.1
        };
        if bytes.len() != fetch.ranges.len() || !fetch.ranges.iter().zip(bytes).all(fits) {
            self.pending = Some(fetch);
            return Err("the bytes do not match the ranges");
        }
        for (block, range, start, length) in fetch.blocks {
            let raw = inflate(&bytes[range].as_ref()[start..start + length]);
            self.memory += raw.len();
            match block {
                Block::Region(i) => {
                    let Header {
                        lines_start,
                        places,
                        ..
                    } = &mut self.header;
                    self.regions
                        .insert(i, Region::parse(&raw, *lines_start, places));
                }
                Block::Tile(i) => {
                    self.tiles.insert(i, Tile::parse(&raw));
                }
                Block::MainStreets(i) => {
                    self.main.insert(i, MainStreets::parse(&raw));
                }
                Block::Lines(_) | Block::StreetLists(_) => {
                    self.links.insert(block, raw);
                }
            }
        }
        Ok(())
    }

    /// The fastest route between two points, given as longitude and latitude.
    pub fn route(&mut self, from: Point, to: Point, detail: Detail) -> Outcome {
        if let Some(unanswered) = self.pending.take() {
            self.reads -= unanswered.ranges.len();
        }
        if self.trip != Some((from, to)) {
            if self.memory > MEMORY_LIMIT {
                self.forget();
            }
            self.trip = Some((from, to));
            self.reads = 1;
        }
        match self.compute(from, to, detail) {
            Ok(outcome) => outcome,
            Err(wait) => {
                self.reads += wait.fetch.ranges.len();
                let ranges = wait.fetch.ranges.clone();
                self.pending = Some(wait.fetch);
                Outcome::Need {
                    ranges,
                    so_far: wait.so_far,
                }
            }
        }
    }

    fn has(&self, block: &Block) -> bool {
        match block {
            Block::Region(i) => self.regions.contains_key(i),
            Block::Tile(i) => self.tiles.contains_key(i),
            Block::MainStreets(i) => self.main.contains_key(i),
            Block::Lines(_) | Block::StreetLists(_) => self.links.contains_key(block),
        }
    }

    /// Continues if all blocks are here. Otherwise plans how to read the missing ones, keeping
    /// some reads in reserve for later rounds.
    fn need(&self, want: &BTreeSet<Block>, reserve: usize) -> Result<(), Wait> {
        let mut missing: Vec<(Range, Block)> = want
            .iter()
            .filter(|b| !self.has(b))
            .map(|b| (self.header.places[b], *b))
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        missing.sort();
        let left = MOST_READS.saturating_sub(self.reads + reserve);
        let most = left.clamp(1, MOST_READS_PER_ROUND);
        let mut gaps: Vec<u64> = missing
            .windows(2)
            .map(|w| w[1].0 .0 - (w[0].0 .0 + w[0].0 .1))
            .collect();
        let mut join = JOIN_GAP;
        if gaps.iter().filter(|gap| **gap > join).count() + 1 > most {
            // Too many reads: also close the smallest of the larger gaps.
            gaps.sort_unstable();
            join = gaps[gaps.len() - most];
        }
        let mut fetch = Fetch {
            ranges: vec![],
            blocks: vec![],
        };
        for ((start, length), block) in missing {
            match fetch.ranges.last_mut() {
                Some(last) if start <= last.0 + last.1 + join => last.1 = start + length - last.0,
                _ => fetch.ranges.push((start, length)),
            }
            let range = fetch.ranges.len() - 1;
            let offset = (start - fetch.ranges[range].0) as usize;
            fetch.blocks.push((block, range, offset, length as usize));
        }
        Err(Wait {
            fetch,
            so_far: None,
        })
    }

    fn compute(&self, from: Point, to: Point, detail: Detail) -> Result<Outcome, Wait> {
        let ends = [from, to];
        let hits = match self.nearest_roads(ends, false)? {
            Ok(hits) => hits,
            Err(end) => return Ok(Outcome::NoRoadNear(end)),
        };
        let islands = [&hits[0], &hits[1]].map(|hit| self.street(hit).hints.is_island());
        if islands == [false, false] {
            return self.between(hits, detail);
        }
        if islands == [true, true] {
            // Perhaps both are on the same one.
            match self.between(hits, detail)? {
                Outcome::NoRoute => {}
                outcome => return Ok(outcome),
            }
        }
        match self.nearest_roads(ends, true)? {
            Ok(mut hits) => {
                for (hit, island) in hits.iter_mut().zip(islands) {
                    hit.snap.isolated = island;
                }
                self.between(hits, detail)
            }
            Err(_) => Ok(Outcome::NoRoute),
        }
    }

    fn street(&self, hit: &Hit) -> &Street {
        &self.tiles[&hit.tile].streets[hit.street]
    }

    fn between(&self, hits: [Hit; 2], detail: Detail) -> Result<Outcome, Wait> {
        let region = [0, 1].map(|i: usize| hits[i].tile / self.header.tiles_per_region);
        self.need(&region.iter().map(|r| Block::Region(*r)).collect(), 20)?;
        let street = [0, 1].map(|i: usize| self.street(&hits[i]));

        // Climb from both ends to ever more important states. The best route goes through one
        // that both sides reach.
        let mut starts: [Vec<(u32, u64)>; 2] = [vec![], vec![]];
        for direction in 0..2 {
            if let Some(state) = street[0].leads_to[direction] {
                if street[0].is_open(direction) {
                    starts[0].push((state, cost_to_leave(street[0], direction, hits[0].share)));
                }
            }
        }
        for entry in 0..street[1].entries.len() {
            let cost = cost_to_arrive(street[1], entry, hits[1].share);
            starts[1].push((street[1].entries[entry].state, cost));
        }
        let regions = region.map(|r| &self.regions[&r]);
        let reached = [0, 1].map(|side: usize| climb(regions[side], &starts[side], side));
        let (cost, meeting) = meet(regions, &reached);

        if let Some(route) = self.along_one_street(&hits, cost) {
            return Ok(Outcome::Found(Box::new(route)));
        }
        if cost == u64::MAX {
            return Ok(Outcome::NoRoute);
        }

        // Walk back from the meeting point to list the links, in driving order.
        let mut links: Vec<(u32, u32, usize)> = vec![];
        let mut link_costs: Vec<u32> = vec![];
        let mut first_states = [0u32; 2];
        for side in 0..2 {
            let mut at = meeting[side] as usize;
            while reached[side][at].from != NONE {
                let Reached { from, link, .. } = reached[side][at];
                let link = &regions[side].links[link as usize];
                links.push((regions[side].states[from as usize], link.place, side));
                link_costs.push(link.cost[side]);
                at = from as usize;
            }
            first_states[side] = regions[side].states[at];
            if side == 0 {
                links.reverse();
                link_costs.reverse();
            }
        }

        let group = |link: &(u32, u32, usize)| regions[link.2].group_of(link.0);
        let mut want = BTreeSet::new();
        for link in &links {
            want.insert(Block::Lines(group(link)));
            if detail == Detail::Full {
                want.insert(Block::StreetLists(group(link)));
            }
        }
        self.need(&want, if detail == Detail::Full { 11 } else { 0 })?;

        let mut by_group: HashMap<u32, Vec<usize>> = HashMap::new();
        for (i, link) in links.iter().enumerate() {
            by_group.entry(group(link)).or_default().push(i);
        }
        let mut roads: Vec<Option<LinkRoad>> = vec![None; links.len()];
        for (group, members) in by_group {
            let wanted: Vec<_> = members.iter().map(|i| links[*i]).collect();
            let lists = self.links.get(&Block::StreetLists(group));
            let lists = lists.filter(|_| detail == Detail::Full);
            let lines = &self.links[&Block::Lines(group)];
            let found = find_roads(group, lines, lists.map(|l| l.as_slice()), &wanted);
            for (i, road) in members.into_iter().zip(found) {
                roads[i] = Some(road);
            }
        }

        let first = Part::leaving(street[0], &hits[0], first_states[0]);
        let last = Part::arriving(street[1], &hits[1], first_states[1]);
        let mut time = first.time + last.time;
        let mut distance = first.metres + last.metres;
        let mut line = first.line.clone();
        let mut runs: Vec<Run> = vec![];
        for (i, road) in roads.into_iter().enumerate() {
            let mut road = road.expect("all links were looked up");
            let side = links[i].2;
            time += link_costs[i] as f64 + road.extra_time[side];
            distance += road.metres;
            if side == 1 {
                // Links lead upwards, but the second half of the route is driven downwards.
                road.line.reverse();
                road.runs = road.runs.iter().rev().map(|run| run.reversed()).collect();
            }
            let repeated = usize::from(line.last() == road.line.first());
            line.extend(&road.line[repeated..]);
            runs.extend(road.runs);
        }
        line.extend(&last.line[1..]);
        let mut route = Route {
            seconds: time / 10.0,
            metres: distance,
            cost,
            line,
            ends: [hits[0].snap, hits[1].snap],
            legs: vec![],
            streets: 0,
            turns_round: 0,
        };
        if detail == Detail::Full {
            self.add_directions(&mut route, &hits, first, last, &runs)
                .map_err(|wait| Wait {
                    so_far: Some(Box::new(route.clone())),
                    ..wait
                })?;
        }
        Ok(Outcome::Found(Box::new(route)))
    }

    /// Finds the nearest road to both ends, or tells which end has none. With `main_only`, small
    /// networks without a connection to the main one do not count.
    fn nearest_roads(
        &self,
        ends: [Point; 2],
        main_only: bool,
    ) -> Result<Result<[Hit; 2], usize>, Wait> {
        let points = ends.map(|(lon, lat)| (lat * 1e5, lon * 1e5));
        let mut nearby: [Vec<(f64, u32)>; 2] = [vec![], vec![]];
        let mut limit = [0.0; 2];
        for end in 0..2 {
            nearby[end] = (0..self.header.tile_boxes.len())
                .map(|tile| {
                    (
                        distance_to_box(self.header.tile_boxes[tile], points[end]),
                        tile as u32,
                    )
                })
                .filter(|(distance, _)| *distance < FAR)
                .collect();
            nearby[end].sort_by(|a, b| a.0.total_cmp(&b.0));
            match nearby[end].first() {
                Some(closest) => limit[end] = closest.0.max(NEAR),
                None => return Ok(Err(end)),
            }
        }
        let mut first_round = true;
        loop {
            let mut want = BTreeSet::new();
            for end in 0..2 {
                for (distance, tile) in nearby[end].iter().take_while(|t| t.0 <= limit[end]) {
                    want.insert(Block::Tile(*tile));
                    if first_round && *distance == 0.0 {
                        // Very likely the region we need, so read it along with the tiles.
                        want.insert(Block::Region(*tile / self.header.tiles_per_region));
                    }
                }
            }
            self.need(&want, 20)?;
            first_round = false;

            let mut hits: [Option<Hit>; 2] = [None, None];
            let mut done = true;
            for end in 0..2 {
                let mut best = f64::MAX;
                for (_, tile) in nearby[end].iter().take_while(|t| t.0 <= limit[end]) {
                    for (i, street) in self.tiles[tile].streets.iter().enumerate() {
                        if !street.can_snap() || (main_only && street.hints.is_island()) {
                            continue;
                        }
                        let (distance, share, at) = nearest(&street.line, points[end]);
                        if distance < best {
                            best = distance;
                            hits[end] = Some(Hit {
                                tile: *tile,
                                street: i,
                                share,
                                snap: Snap {
                                    point: (at.1 / 1e5, at.0 / 1e5),
                                    metres: distance,
                                    isolated: false,
                                },
                            });
                        }
                    }
                }
                // A tile that was not read yet could hold a closer road.
                if nearby[end]
                    .iter()
                    .any(|(distance, _)| *distance > limit[end] && *distance < best)
                {
                    limit[end] = if best == f64::MAX {
                        limit[end] * 3.0 + 500.0
                    } else {
                        best
                    };
                    done = false;
                }
            }
            if done {
                // Tiles can be large, for example around a ferry line, so check the distance too.
                let near = |hit: Option<Hit>| hit.filter(|h| h.snap.metres < FAR);
                return Ok(match hits.map(near) {
                    [Some(a), Some(b)] => Ok([a, b]),
                    [None, _] => Err(0),
                    _ => Err(1),
                });
            }
        }
    }

    /// A trip that starts and ends on the same street and never leaves it.
    fn along_one_street(&self, hits: &[Hit; 2], other_cost: u64) -> Option<Route> {
        if (hits[0].tile, hits[0].street) != (hits[1].tile, hits[1].street) {
            return None;
        }
        let tile = &self.tiles[&hits[0].tile];
        let street = &tile.streets[hits[0].street];
        let shares = [hits[0].share, hits[1].share];
        for direction in 0..2 {
            let share = before(direction, shares[1]) - before(direction, shares[0]);
            let cost = (share * street.cost[direction] as f64).round();
            if !street.is_open(direction) || share < 0.0 || cost as u64 > other_cost {
                continue;
            }
            let mut ends = [snapped(&hits[0]), snapped(&hits[1])];
            if direction == 1 {
                ends.reverse();
            }
            let mut line = cut(
                &street.line,
                shares[0].min(shares[1]),
                shares[0].max(shares[1]),
                ends[0],
                ends[1],
            );
            if direction == 1 {
                line.reverse();
            }
            let seconds = share * street.time[direction] as f64 / 10.0;
            let metres = share * length(&street.line);
            let piece = Piece {
                label: &tile.names[street.name as usize],
                metres,
                seconds,
                hints: street.hints,
                fork: Fork::None,
                start: 0,
            };
            return Some(Route {
                seconds,
                metres,
                cost: cost as u64,
                legs: directions(&line, &[piece]),
                line,
                ends: [hits[0].snap, hits[1].snap],
                streets: 1,
                turns_round: 0,
            });
        }
        None
    }

    /// Replaces the simplified line by the exact one and adds directions.
    fn add_directions(
        &self,
        route: &mut Route,
        hits: &[Hit; 2],
        first: Part,
        last: Part,
        runs: &[Run],
    ) -> Result<(), Wait> {
        let mut driven: Vec<(u32, bool)> = vec![];
        for run in runs {
            for i in 0..run.count {
                let street = if run.backwards {
                    run.first - i
                } else {
                    run.first + i
                };
                driven.push((street, run.backwards));
            }
        }
        let places: Vec<(Block, usize)> = driven.iter().map(|d| self.place_of(d.0)).collect();
        self.need(&places.iter().map(|p| p.0).collect(), 0)?;

        let name = |hit: &Hit| {
            let tile = &self.tiles[&hit.tile];
            let street = &tile.streets[hit.street];
            (tile.names[street.name as usize].as_str(), street.hints)
        };
        let mut line = first.line;
        let (label, hints) = name(&hits[0]);
        let mut pieces = vec![Piece {
            label,
            metres: first.metres,
            seconds: first.road_time / 10.0,
            hints,
            fork: Fork::None,
            start: 0,
        }];
        for ((block, index), (_, backwards)) in places.iter().zip(&driven) {
            let (street_line, time, label, hints) = match block {
                Block::MainStreets(i) => {
                    let main = &self.main[i];
                    let street = &main.streets[*index];
                    (
                        &street.line,
                        street.time,
                        &main.names[street.name as usize],
                        street.hints,
                    )
                }
                Block::Tile(i) => {
                    let tile = &self.tiles[i];
                    let street = &tile.streets[*index];
                    let time = street.time[if street.is_open(0) { 0 } else { 1 }];
                    (
                        &street.line,
                        time as f64,
                        &tile.names[street.name as usize],
                        street.hints,
                    )
                }
                _ => unreachable!("streets are in main blocks or tiles"),
            };
            pieces.push(Piece {
                label,
                metres: length(street_line),
                seconds: time / 10.0,
                hints,
                fork: hints.fork(*backwards),
                start: line.len() - 1,
            });
            if *backwards {
                line.extend(street_line.iter().rev().skip(1));
            } else {
                line.extend(&street_line[1..]);
            }
        }
        let (label, hints) = name(&hits[1]);
        pieces.push(Piece {
            label,
            metres: last.metres,
            seconds: last.road_time / 10.0,
            hints,
            fork: hints.fork(last.direction == 1),
            start: line.len() - 1,
        });
        line.extend(&last.line[1..]);
        route.legs = directions(&line, &pieces);
        route.line = line;
        route.streets = driven.len() + 2;
        route.turns_round = driven
            .windows(2)
            .filter(|w| w[0].0 == w[1].0 && w[0].1 != w[1].1)
            .count();
        Ok(())
    }

    /// Which block holds a street, and its position there.
    fn place_of(&self, street: u32) -> (Block, usize) {
        let per_block = self.header.streets_per_main_block;
        match street.checked_sub(self.header.main_streets) {
            None => (
                Block::MainStreets(street / per_block),
                (street % per_block) as usize,
            ),
            Some(rest) => {
                let first = &self.header.first_street;
                let tile = first.partition_point(|f| *f <= rest) - 1;
                (Block::Tile(tile as u32), (rest - first[tile]) as usize)
            }
        }
    }
}

fn snapped(hit: &Hit) -> P {
    round((hit.snap.point.1 * 1e5, hit.snap.point.0 * 1e5))
}

/// Metres from a point (in 1/100,000 degree) to a tile's box, or MAX for an empty tile.
fn distance_to_box(tile: [i32; 4], point: (f64, f64)) -> f64 {
    if tile == [0; 4] {
        return f64::MAX;
    }
    let [south, west, north, east] = tile.map(|x| x as f64 * 100.0);
    let shrink = (point.0 / 1e5).to_radians().cos();
    let y = (south - point.0).max(point.0 - north).max(0.0) * 1.1132;
    let x = (west - point.1).max(point.1 - east).max(0.0) * (shrink * 1.1132);
    (x * x + y * y).sqrt()
}

fn cost_to_leave(street: &Street, direction: usize, share: f64) -> u64 {
    let cost = street.cost[direction] as f64;
    let left = cost - before(direction, share) * cost;
    (left + street.leaving[direction] as f64).round() as u64
}

fn cost_to_arrive(street: &Street, entry: usize, share: f64) -> u64 {
    let Entry {
        direction, cost, ..
    } = &street.entries[entry];
    let on_street = before(*direction, share) * street.cost[*direction] as f64;
    (on_street + street.entering[*direction] as f64).round() as u64 + *cost as u64
}

/// Dijkstra's algorithm, but only ever towards more important states.
fn climb(region: &Region, starts: &[(u32, u64)], side: usize) -> Vec<Reached> {
    let unknown = Reached {
        cost: u64::MAX,
        from: NONE,
        link: 0,
    };
    let mut reached = vec![unknown; region.states.len()];
    let mut queue = BinaryHeap::new();
    for &(state, cost) in starts {
        if let Ok(at) = region.states.binary_search(&state) {
            if cost < reached[at].cost {
                reached[at] = Reached { cost, ..unknown };
                queue.push(Reverse((cost, at as u32)));
            }
        }
    }
    while let Some(Reverse((cost, at))) = queue.pop() {
        if reached[at as usize].cost < cost {
            continue;
        }
        for i in region.first_link[at as usize]..region.first_link[at as usize + 1] {
            let link = &region.links[i as usize];
            if link.cost[side] == NONE {
                continue;
            }
            let cost = cost + link.cost[side] as u64;
            if cost < reached[link.to as usize].cost {
                reached[link.to as usize] = Reached {
                    cost,
                    from: at,
                    link: i,
                };
                queue.push(Reverse((cost, link.to)));
            }
        }
    }
    reached
}

/// The cheapest state that both sides reach: total cost, and its position in both regions.
fn meet(regions: [&Region; 2], reached: &[Vec<Reached>; 2]) -> (u64, [u32; 2]) {
    let mut best = (u64::MAX, [0; 2]);
    let (mut i, mut j) = (0, 0);
    while i < regions[0].states.len() && j < regions[1].states.len() {
        match regions[0].states[i].cmp(&regions[1].states[j]) {
            Ordering::Less => i += 1,
            Ordering::Greater => j += 1,
            Ordering::Equal => {
                let cost = reached[0][i].cost.saturating_add(reached[1][j].cost);
                if cost < best.0 {
                    best = (cost, [i as u32, j as u32]);
                }
                i += 1;
                j += 1;
            }
        }
    }
    best
}

/// The driven part of the first or the last street.
struct Part {
    line: Vec<P>,
    metres: f64,
    /// Tenths of a second, with and without turning at the junction.
    time: f64,
    road_time: f64,
    direction: usize,
}

impl Part {
    fn leaving(street: &Street, hit: &Hit, state: u32) -> Part {
        let direction = (0..2)
            .filter(|d| street.is_open(*d) && street.leads_to[*d] == Some(state))
            .min_by_key(|d| cost_to_leave(street, *d, hit.share))
            .expect("the route starts on this street");
        let share = 1.0 - before(direction, hit.share);
        let mut line;
        if direction == 0 {
            let end = street.line[street.line.len() - 1];
            line = cut(&street.line, hit.share, 1.0, snapped(hit), end);
        } else {
            line = cut(&street.line, 0.0, hit.share, street.line[0], snapped(hit));
            line.reverse();
        }
        let road_time = share * street.time[direction] as f64;
        Part {
            line,
            metres: share * length(&street.line),
            time: road_time + street.leaving[direction] as f64,
            road_time,
            direction,
        }
    }

    fn arriving(street: &Street, hit: &Hit, state: u32) -> Part {
        let entry = (0..street.entries.len())
            .filter(|e| street.entries[*e].state == state)
            .min_by_key(|e| cost_to_arrive(street, *e, hit.share))
            .expect("the route ends on this street");
        let Entry {
            direction, time, ..
        } = street.entries[entry];
        let share = before(direction, hit.share);
        let mut line;
        if direction == 0 {
            line = cut(&street.line, 0.0, hit.share, street.line[0], snapped(hit));
        } else {
            let end = street.line[street.line.len() - 1];
            line = cut(&street.line, hit.share, 1.0, snapped(hit), end);
            line.reverse();
        }
        let road_time = share * street.time[direction] as f64;
        Part {
            line,
            metres: share * length(&street.line),
            time: road_time + street.entering[direction] as f64 + time as f64,
            road_time,
            direction,
        }
    }
}
