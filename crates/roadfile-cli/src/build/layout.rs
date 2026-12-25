//! Gives every street a place in the file: all of them are in a tile, and those that long routes
//! use are also in a list of main streets, so that such a route needs few reads.

use super::graph::NONE;
use super::hierarchy::{Hierarchy, Parts};
use super::network::Network;
use roadfile::fmt::P;
use std::cmp::Reverse;
use std::ops::Range;

/// Streets that shortcuts over the most important states use are main streets. This is the
/// share of the states that count as important enough.
const MAIN_STREET_SHARE: f64 = 0.08;
/// How many streets a tile has at most. All of them are read to find the nearest one.
const STREETS_PER_TILE: usize = 800;
/// Trips that start in the same group of tiles read the same region.
pub const TILES_PER_REGION: usize = 6;
/// Tiles are cut across their longer side. A degree of longitude counts for this many degrees of
/// latitude, which is about right for southern Europe.
const LONGITUDE_SCALE: f64 = 0.77;

pub struct Layout {
    /// In the order of driving along shortcuts, the most important ones first.
    pub main_streets: Vec<u32>,
    /// The streets of all tiles, one tile after the other.
    tile_streets: Vec<u32>,
    /// Where each tile is in `tile_streets`.
    pub tiles: Vec<Range<usize>>,
    /// The number of each street in the file.
    numbers: Vec<u32>,
}

impl Layout {
    pub fn new(network: &Network, hierarchy: &Hierarchy) -> Layout {
        let main_streets = find_main_streets(network, hierarchy);
        let middle = |street: u32| network.graph.middle(street);
        let mut tile_streets: Vec<u32> = network.used_streets().collect();
        let mut tiles = vec![];
        let tile_count = tile_streets.len().div_ceil(STREETS_PER_TILE);
        cut_tiles(&mut tile_streets, 0, tile_count, &middle, &mut tiles);
        for tile in &tiles {
            tile_streets[tile.clone()].sort_by_cached_key(|&street| hilbert(middle(street)))
        }
        // Numbers of main streets come first. The others are numbered by their place among all
        // streets of tiles, so that the reader can tell from a number which tile it needs.
        let mut numbers = vec![NONE; network.graph.streets.len()];
        for (number, &street) in (main_streets.len() as u32..).zip(&tile_streets) {
            numbers[street as usize] = number
        }
        for (number, &street) in (0..).zip(&main_streets) {
            numbers[street as usize] = number
        }
        Layout {
            main_streets,
            tile_streets,
            tiles,
            numbers,
        }
    }

    pub fn number(&self, street: u32) -> u32 {
        self.numbers[street as usize]
    }

    /// All streets that a trip can use, in the order of the tiles.
    pub fn streets(&self) -> &[u32] {
        &self.tile_streets
    }

    pub fn streets_of_region(&self, region: usize) -> &[u32] {
        let first = region * TILES_PER_REGION;
        let last = (first + TILES_PER_REGION).min(self.tiles.len()) - 1;
        &self.tile_streets[self.tiles[first].start..self.tiles[last].end]
    }

    pub fn region_count(&self) -> usize {
        self.tiles.len().div_ceil(TILES_PER_REGION)
    }
}

fn find_main_streets(network: &Network, hierarchy: &Hierarchy) -> Vec<u32> {
    let links = &hierarchy.links;
    let via = |link: u32| match links[link as usize].parts {
        Parts::Arc(_) => 0,
        Parts::Shortcut { via, .. } => via,
    };
    let is_shortcut = |link: &u32| matches!(links[*link as usize].parts, Parts::Shortcut { .. });
    let mut shortcuts: Vec<u32> = (0..links.len() as u32).filter(is_shortcut).collect();
    shortcuts.sort_unstable_by_key(|&link| (Reverse(via(link)), Reverse(links[link as usize].to)));

    // A link is as important as the most important shortcut that uses it.
    let mut importance: Vec<u32> = (0..links.len() as u32).map(via).collect();
    for &link in &shortcuts {
        if let Parts::Shortcut { first, second, .. } = links[link as usize].parts {
            for part in [first, second] {
                importance[part as usize] = importance[part as usize].max(importance[link as usize])
            }
        }
    }
    let mut street_importance = vec![0u32; network.graph.streets.len()];
    for (link, importance) in links.iter().zip(importance) {
        if let Parts::Arc(arc) = link.parts {
            let street = &mut street_importance[(arc >> 1) as usize];
            *street = importance.max(*street)
        }
    }

    let least = ((1. - MAIN_STREET_SHARE) * hierarchy.state_count() as f64) as u32;
    let mut main_streets = vec![];
    let mut is_listed = vec![false; network.graph.streets.len()];
    let mut is_done = vec![false; links.len()];
    let mut todo = vec![];
    for shortcut in shortcuts {
        todo.push(shortcut);
        while let Some(link) = todo.pop() {
            if std::mem::replace(&mut is_done[link as usize], true) {
                continue;
            }
            match links[link as usize].parts {
                Parts::Shortcut { first, second, .. } => todo.extend([second, first]),
                Parts::Arc(arc) => {
                    let street = (arc >> 1) as usize;
                    if street_importance[street] >= least && !is_listed[street] {
                        is_listed[street] = true;
                        main_streets.push(street as u32)
                    }
                }
            }
        }
    }
    main_streets
}

/// Cuts an area into halves again and again, until every tile has about the same number of
/// streets. `start` is the position of the first street among all streets. The tiles of a region
/// stay together.
fn cut_tiles(
    streets: &mut [u32],
    start: usize,
    tile_count: usize,
    middle: &dyn Fn(u32) -> P,
    tiles: &mut Vec<Range<usize>>,
) {
    if tile_count <= 1 {
        tiles.push(start..start + streets.len());
        return;
    }
    let (mut south, mut west, mut north, mut east) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for &street in streets.iter() {
        let (latitude, longitude) = middle(street);
        south = south.min(latitude);
        north = north.max(latitude);
        west = west.min(longitude);
        east = east.max(longitude)
    }
    let first_half = if tile_count > TILES_PER_REGION {
        (tile_count.div_ceil(TILES_PER_REGION) / 2).max(1) * TILES_PER_REGION
    } else {
        tile_count / 2
    };
    let cut = streets.len() * first_half / tile_count;
    if (north - south) as f64 > (east - west) as f64 * LONGITUDE_SCALE {
        streets.select_nth_unstable_by_key(cut, |&street| (middle(street).0, street));
    } else {
        streets.select_nth_unstable_by_key(cut, |&street| (middle(street).1, street));
    }
    let (first, second) = streets.split_at_mut(cut);
    cut_tiles(first, start, first_half, middle, tiles);
    cut_tiles(second, start + cut, tile_count - first_half, middle, tiles)
}

/// Position along a Hilbert curve over the whole world. Points with positions close to each
/// other are close to each other on the map, which makes for small differences to store.
pub fn hilbert(point: P) -> u64 {
    const SIDE: u64 = 1 << 22;
    let mut x = ((point.1 + 18_000_000) as u64) >> 4;
    let mut y = ((point.0 + 9_000_000) as u64) >> 4;
    let mut position = 0;
    let mut half = SIDE / 2;
    while half > 0 {
        let right = (x & half > 0) as u64;
        let top = (y & half > 0) as u64;
        position += half * half * ((3 * right) ^ top);
        if top == 0 {
            if right == 1 {
                x = SIDE - 1 - x;
                y = SIDE - 1 - y
            }
            std::mem::swap(&mut x, &mut y)
        }
        half /= 2
    }
    position
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hilbert_curve_has_no_jumps() {
        // The first cells next to each other in the south-west corner of the world.
        let cell = |x: i32, y: i32| hilbert((y * 16 - 9_000_000, x * 16 - 18_000_000));
        let mut positions: Vec<u64> = vec![];
        for x in 0..4 {
            for y in 0..4 {
                positions.push(cell(x, y))
            }
        }
        positions.sort_unstable();
        assert_eq!(positions, (0..16).collect::<Vec<_>>());
        let steps = cell(0, 0)
            .abs_diff(cell(1, 0))
            .min(cell(0, 0).abs_diff(cell(0, 1)));
        assert_eq!(steps, 1);
    }

    #[test]
    fn tiles_of_a_region_stay_together() {
        let middle = |street: u32| (0, street as i32);
        let mut streets: Vec<u32> = (0..100).rev().collect();
        let mut tiles = vec![];
        cut_tiles(&mut streets, 0, 10, &middle, &mut tiles);
        assert_eq!(tiles.len(), 10);
        assert_eq!((tiles[0].start, tiles[9].end), (0, 100));
        let region = &streets[tiles[0].start..tiles[TILES_PER_REGION - 1].end];
        assert!(region
            .iter()
            .all(|&street| (street as usize) < region.len()));
    }
}
