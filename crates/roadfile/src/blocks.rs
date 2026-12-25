//! Decodes the blocks of a road file.
//!
//! Layout: header | regions | lines and street lists | main streets | tiles.
//!
//! The road network is stored as a contraction hierarchy. A *state* is a junction in that
//! hierarchy; a junction with turn restrictions has several. A *link* leads from a state to a
//! more important one and stands for a whole piece of road. Costs and times are in tenths of
//! a second.

use crate::fmt::{inflate, split, Rd, MAGIC, P, VERSION};
use std::collections::HashMap;
use std::fmt as text;

pub const NONE: u32 = u32::MAX;
/// Extra cost of entering a road that is for local access only, as in OSRM. Not extra time.
const LOCAL_ACCESS_COST: u32 = 32_766;

/// Start and length in bytes.
pub type Range = (u64, u64);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Block {
    /// Links between states, for all trips that start or end in one group of tiles.
    Region(u32),
    /// Drawable lines for a group of links. The number is the first state of the group.
    Lines(u32),
    /// Which streets each link of that group is made of.
    StreetLists(u32),
    /// Shapes and names of streets that long routes use.
    MainStreets(u32),
    /// All other streets of a small area, and everything needed to find the nearest road.
    Tile(u32),
}

#[derive(Debug, PartialEq, Eq)]
pub enum BadFile {
    NotARoadFile,
    /// Made for another version of the reader.
    Version(u32),
    /// The header is this many bytes long, but fewer were given.
    HeaderNeeds(usize),
}

impl text::Display for BadFile {
    fn fmt(&self, f: &mut text::Formatter) -> text::Result {
        match self {
            BadFile::NotARoadFile => write!(f, "this is not a road file"),
            BadFile::Version(found) => write!(
                f,
                "this road file has format {found}, but this reader needs format {VERSION}"
            ),
            BadFile::HeaderNeeds(n) => write!(f, "the header needs {n} bytes"),
        }
    }
}

impl std::error::Error for BadFile {}

pub struct Header {
    pub tiles_per_region: u32,
    pub streets_per_main_block: u32,
    pub main_streets: u32,
    pub lines_start: u64,
    /// South, west, north, east of each tile, in thousandths of a degree.
    pub tile_boxes: Vec<[i32; 4]>,
    /// Number of the first street of each tile, not counting main streets.
    pub first_street: Vec<u32>,
    pub places: HashMap<Block, Range>,
}

impl Header {
    pub fn parse(bytes: &[u8]) -> Result<Header, BadFile> {
        if bytes.len() < 16 || &bytes[..8] != MAGIC {
            return Err(BadFile::NotARoadFile);
        }
        let number = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        if number(12) != VERSION {
            return Err(BadFile::Version(number(12)));
        }
        let length = number(8) as usize;
        if bytes.len() < length {
            return Err(BadFile::HeaderNeeds(length));
        }
        let raw = inflate(&bytes[16..length]);
        let columns = split(&raw, 5);
        let [mut numbers, mut regions, mut main, mut tiles, mut boxes] =
            [0, 1, 2, 3, 4].map(|i| Rd::new(columns[i]));
        let [tiles_per_region, region_count, main_count, tile_count, streets_per_main_block, main_streets, lines_length] =
            [(); 7].map(|_| numbers.v());

        let mut places = HashMap::new();
        let mut position = length as u64;
        for i in 0..region_count as u32 {
            let length = regions.v();
            places.insert(Block::Region(i), (position, length));
            position += length;
        }
        // Region blocks say where their lines are, so the header only skips over them.
        let lines_start = position;
        position += lines_length;
        for i in 0..main_count as u32 {
            let length = main.v();
            places.insert(Block::MainStreets(i), (position, length));
            position += length;
        }
        let mut tile_boxes = Vec::with_capacity(tile_count as usize);
        let mut first_street = vec![0u32];
        let (mut south, mut west) = (0i32, 0i32);
        for i in 0..tile_count as u32 {
            first_street.push(first_street[i as usize] + tiles.v() as u32);
            let length = tiles.v();
            places.insert(Block::Tile(i), (position, length));
            position += length;
            south += boxes.z() as i32;
            west += boxes.z() as i32;
            let (height, width) = (boxes.v() as i32, boxes.v() as i32);
            tile_boxes.push([south, west, south + height, west + width]);
        }
        Ok(Header {
            tiles_per_region: tiles_per_region as u32,
            streets_per_main_block: streets_per_main_block as u32,
            main_streets: main_streets as u32,
            lines_start,
            tile_boxes,
            first_street,
            places,
        })
    }
}

pub struct Link {
    /// Position of the more important state in [`Region::states`].
    pub to: u32,
    /// Which link of its state this is, counting all links in the file.
    pub place: u32,
    /// Cost when driving away from the start, and when driving towards the end. NONE: closed.
    pub cost: [u32; 2],
}

/// All states that a trip starting or ending in this region can climb to.
#[derive(Default)]
pub struct Region {
    pub states: Vec<u32>,
    /// Links of state i are `links[first_link[i]..first_link[i + 1]]`.
    pub first_link: Vec<u32>,
    pub links: Vec<Link>,
    /// First states of the line groups, ascending.
    groups: Vec<u32>,
}

impl Region {
    /// Also reports where the lines and street lists of this region's links are.
    pub fn parse(raw: &[u8], lines_start: u64, places: &mut HashMap<Block, Range>) -> Region {
        let columns = split(raw, 6);
        let [mut ids, mut counts, mut targets, mut numbers, mut costs, mut groups] =
            [0, 1, 2, 3, 4, 5].map(|i| Rd::new(columns[i]));
        let mut region = Region {
            first_link: vec![0],
            ..Region::default()
        };
        let mut state = -1i64;
        while !ids.done() {
            state += ids.v() as i64 + 1;
            region.states.push(state as u32);
        }
        for i in 0..region.states.len() {
            let mut to = i as i64;
            let mut place = -1i64;
            for _ in 0..counts.v() {
                to -= targets.z();
                place += numbers.v() as i64 + 1;
                let x = costs.v();
                let first = (x >> 2) as u32;
                let cost = match x & 3 {
                    3 => [first, first],
                    1 => [first, NONE],
                    2 => [NONE, first],
                    _ => [first, (first as i64 + costs.z()) as u32],
                };
                region.links.push(Link {
                    to: to as u32,
                    place: place as u32,
                    cost,
                });
            }
            region.first_link.push(region.links.len() as u32);
        }
        let (mut first, mut position) = (0u32, lines_start);
        while !groups.done() {
            first += groups.v() as u32;
            position += groups.v();
            let states = groups.v() as u32;
            let (lines, lists) = (groups.v(), groups.v());
            places.insert(Block::Lines(first), (position, lines));
            places.insert(Block::StreetLists(first), (position + lines, lists));
            region.groups.push(first);
            first += states;
            position += lines + lists;
        }
        region
    }

    /// The line group that holds the links of a state.
    pub fn group_of(&self, state: u32) -> u32 {
        self.groups[self.groups.partition_point(|first| *first <= state) - 1]
    }
}

/// A way to get onto a street from a state.
pub struct Entry {
    pub direction: usize,
    pub state: u32,
    pub time: u32,
    pub cost: u32,
}

/// What directions need to know about a street.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Hints(u8);

/// Which branch of a fork a street is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fork {
    None,
    Left,
    Right,
    Middle,
}

impl Hints {
    #[cfg(test)]
    pub const ROUNDABOUT: Hints = Hints(1);
    #[cfg(test)]
    pub const LINK: Hints = Hints(2);

    pub fn is_roundabout(self) -> bool {
        self.0 & 1 != 0
    }
    /// A connection between roads, such as a motorway ramp.
    pub fn is_link(self) -> bool {
        self.0 & 2 != 0
    }
    /// Part of a small network without a connection to the main one.
    pub fn is_island(self) -> bool {
        self.0 & 64 != 0
    }
    pub fn fork(self, backwards: bool) -> Fork {
        let shift = if backwards { 4 } else { 2 };
        [Fork::None, Fork::Left, Fork::Right, Fork::Middle][(self.0 >> shift & 3) as usize]
    }
}

/// Everything about a street that a trip can start or end on. Direction 0 follows the line.
pub struct Street {
    flags: u8,
    /// The state at the far end, per direction.
    pub leads_to: [Option<u32>; 2],
    pub entries: Vec<Entry>,
    pub line: Vec<P>,
    pub cost: [u32; 2],
    pub time: [u32; 2],
    /// Turn cost for leaving and for entering the street, per direction.
    pub leaving: [u32; 2],
    pub entering: [u32; 2],
    pub name: u32,
    pub hints: Hints,
}

impl Street {
    pub fn is_open(&self, direction: usize) -> bool {
        self.flags & (1 << direction) != 0
    }
    /// False for roads where no trip should start or end.
    pub fn can_snap(&self) -> bool {
        self.flags & 4 == 0
    }
}

pub struct Tile {
    pub streets: Vec<Street>,
    pub names: Vec<String>,
}

fn read_names(column: &[u8]) -> Vec<String> {
    let mut reader = Rd::new(column);
    let mut names = vec![];
    while !reader.done() {
        names.push(reader.s());
    }
    names
}

fn read_line(counts: &mut Rd, steps: &mut Rd, start: P) -> Vec<P> {
    let mut line = vec![start];
    let mut at = start;
    for _ in 0..counts.v() + 1 {
        at = (at.0 + steps.z() as i32, at.1 + steps.z() as i32);
        line.push(at);
    }
    line
}

impl Tile {
    pub fn parse(raw: &[u8]) -> Tile {
        let columns = split(raw, 9);
        let [mut all_flags, mut ends, mut starts, mut counts, mut steps, mut costs, mut name_ids, mut hints] =
            [0, 1, 2, 3, 4, 5, 6, 7].map(|i| Rd::new(columns[i]));
        // States are stored as number + 1; 0 means that the road network ends there.
        let state = |stored: i64| (stored > 0).then(|| stored as u32 - 1);
        let mut from = 0i64;
        let mut start = (0, 0);
        let mut streets = Vec::with_capacity(columns[0].len());
        while !all_flags.done() {
            let flags = all_flags.u8();
            let has = |bit: u8| flags & bit != 0;
            from += ends.z();
            let to = from + ends.z();
            let local = if has(16) { ends.v() } else { 0 };
            let mut leads_to = [to, from];
            for (direction, target) in leads_to.iter_mut().enumerate() {
                if has(32 << direction) {
                    *target += ends.z();
                }
            }
            let mut entries = vec![];
            for (direction, stored) in [from, to].into_iter().enumerate() {
                if let (true, Some(state)) = (has(1 << direction), state(stored)) {
                    entries.push(Entry {
                        direction,
                        state,
                        time: 0,
                        cost: (local >> direction & 1) as u32 * LOCAL_ACCESS_COST,
                    });
                }
            }
            if has(128) {
                for _ in 0..ends.v() {
                    let (target, extra) = (ends.v(), ends.v() as u32);
                    if let Some(state) = state((target >> 1) as i64) {
                        let time = extra >> 1;
                        entries.push(Entry {
                            direction: (target & 1) as usize,
                            state,
                            time,
                            cost: time + (extra & 1) * LOCAL_ACCESS_COST,
                        });
                    }
                }
            }
            start = (start.0 + starts.z() as i32, start.1 + starts.z() as i32);
            let mut street = Street {
                flags,
                leads_to: leads_to.map(state),
                entries,
                line: read_line(&mut counts, &mut steps, start),
                cost: [0; 2],
                time: [0; 2],
                leaving: [0; 2],
                entering: [0; 2],
                name: 0,
                hints: Hints(hints.u8()),
            };
            let mut previous = None;
            for d in 0..2 {
                if !street.is_open(d) {
                    continue;
                }
                let cost = match previous {
                    None => costs.v() as i64,
                    Some(p) => p + costs.z(),
                };
                previous = Some(cost);
                street.cost[d] = cost as u32;
                street.time[d] = (cost + costs.z()) as u32;
                street.leaving[d] = costs.v() as u32;
                street.entering[d] = costs.v() as u32;
            }
            street.name = name_ids.v() as u32;
            streets.push(street);
        }
        Tile {
            streets,
            names: read_names(columns[8]),
        }
    }
}

/// A street that a route passes through from end to end.
pub struct Passed {
    pub line: Vec<P>,
    pub time: f64,
    pub name: u32,
    pub hints: Hints,
}

pub struct MainStreets {
    pub streets: Vec<Passed>,
    pub names: Vec<String>,
}

impl MainStreets {
    pub fn parse(raw: &[u8]) -> MainStreets {
        let columns = split(raw, 7);
        let [mut hints, mut starts, mut counts, mut steps, mut times, mut name_ids] =
            [0, 1, 2, 3, 4, 5].map(|i| Rd::new(columns[i]));
        let mut at = (0, 0);
        let mut streets = Vec::with_capacity(columns[0].len());
        while !hints.done() {
            let hints = Hints(hints.u8());
            at = (at.0 + starts.z() as i32, at.1 + starts.z() as i32);
            let line = read_line(&mut counts, &mut steps, at);
            at = line[line.len() - 1];
            streets.push(Passed {
                line,
                time: times.v() as f64,
                name: name_ids.v() as u32,
                hints,
            });
        }
        MainStreets {
            streets,
            names: read_names(columns[6]),
        }
    }
}

/// Streets with consecutive numbers, driven one after the other.
#[derive(Clone, Copy)]
pub struct Run {
    pub first: u32,
    pub count: u32,
    /// Driven against the line, with street numbers counting down.
    pub backwards: bool,
}

impl Run {
    pub fn reversed(self) -> Run {
        let first = if self.backwards {
            self.first - (self.count - 1)
        } else {
            self.first + (self.count - 1)
        };
        Run {
            first,
            count: self.count,
            backwards: !self.backwards,
        }
    }
}

/// The road that a link stands for, from the less to the more important state.
#[derive(Clone)]
pub struct LinkRoad {
    pub metres: f64,
    pub line: Vec<P>,
    pub runs: Vec<Run>,
    /// Time minus cost, per side of the search.
    pub extra_time: [f64; 2],
}

/// Finds the roads of links in one line group. Each wanted link is (state, place, side).
/// Without street lists, the roads have no runs.
pub fn find_roads(
    first_state: u32,
    lines: &[u8],
    street_lists: Option<&[u8]>,
    wanted: &[(u32, u32, usize)],
) -> Vec<LinkRoad> {
    let columns = split(lines, 7);
    let [mut counts, mut starts, mut all_flags, mut times, mut lengths, mut points, mut steps] =
        [0, 1, 2, 3, 4, 5, 6].map(|i| Rd::new(columns[i]));
    let list_columns = street_lists.map(|raw| split(raw, 2));
    let mut lists = list_columns
        .as_ref()
        .map(|c| (Rd::new(c[0]), Rd::new(c[1])));
    let mut found: Vec<Option<LinkRoad>> = vec![None; wanted.len()];
    let mut start = (0, 0);
    let mut street = 0i64;
    let mut state = first_state;
    while !counts.done() {
        start = (start.0 + starts.z() as i32, start.1 + starts.z() as i32);
        for place in 0..counts.v() as u32 {
            let flags = all_flags.u8();
            // Both sides use the same road, so it is stored once.
            let shared = flags & 7 == 7;
            let mut roads: [Option<LinkRoad>; 2] = [None, None];
            let mut extra_time = [0f64; 2];
            for side in 0..2 {
                if flags & (1 << side) == 0 {
                    continue;
                }
                extra_time[side] = times.z() as f64;
                if shared && side == 1 {
                    continue;
                }
                let metres = lengths.v() as f64;
                let line = read_line(&mut points, &mut steps, start);
                let mut runs = vec![];
                if let Some((run_counts, numbers)) = &mut lists {
                    for _ in 0..run_counts.v() + 1 {
                        let first = (street + numbers.z()) as u32;
                        let x = numbers.v();
                        let run = Run {
                            first,
                            count: (x >> 1) as u32 + 1,
                            backwards: x & 1 == 1,
                        };
                        street = run.reversed().first as i64;
                        runs.push(run);
                    }
                }
                roads[side] = Some(LinkRoad {
                    metres,
                    line,
                    runs,
                    extra_time,
                });
            }
            for (slot, &(s, p, side)) in found.iter_mut().zip(wanted) {
                if (s, p) == (state, place) {
                    let road = &roads[if shared { 0 } else { side }];
                    let mut road = road.clone().expect("the link is open on this side");
                    road.extra_time = extra_time;
                    *slot = Some(road);
                }
            }
        }
        state += 1;
    }
    found
        .into_iter()
        .map(|road| road.expect("every link has a road"))
        .collect()
}
