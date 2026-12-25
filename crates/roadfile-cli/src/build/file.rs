//! Puts the blocks into one file, after a header that says where they are.

use super::layout::TILES_PER_REGION;
use super::lines::LineGroup;
use super::stats::Stats;
use super::tiles::{TileBlock, STREETS_PER_MAIN_BLOCK};
use roadfile::fmt::{pack, vi, zz, MAGIC, VERSION};
use std::fs::File;
use std::io::{BufWriter, Write};

pub struct Blocks {
    pub regions: Vec<Vec<u8>>,
    pub groups: Vec<LineGroup>,
    pub main_streets: Vec<Vec<u8>>,
    pub main_street_count: usize,
    pub tiles: Vec<TileBlock>,
}

impl Blocks {
    /// Returns the sizes of the parts, for the statistics.
    pub fn write(&self, path: &str) -> std::io::Result<Stats> {
        let header = self.header();
        let regions = self.regions.iter().map(Vec::len).sum::<usize>();
        let lines: usize = self.groups.iter().map(|group| group.lines.len()).sum();
        let street_lists: usize = self.groups.iter().map(|g| g.street_lists.len()).sum();
        let main_streets: usize = self.main_streets.iter().map(Vec::len).sum();
        let tiles: usize = self.tiles.iter().map(|tile| tile.bytes.len()).sum();
        let total = header.len() + regions + lines + street_lists + main_streets + tiles;

        let mut file = BufWriter::new(File::create(path)?);
        file.write_all(&header)?;
        for block in &self.regions {
            file.write_all(block)?
        }
        for group in &self.groups {
            file.write_all(&group.lines)?;
            file.write_all(&group.street_lists)?
        }
        for block in &self.main_streets {
            file.write_all(block)?
        }
        for tile in &self.tiles {
            file.write_all(&tile.bytes)?
        }
        file.flush()?;

        let mb = |bytes: usize| bytes as f64 / 1e6;
        println!(
            "{path}: {:.2} MB = header {:.2} + regions {:.2} + lines {:.2} + street lists {:.2} + main streets {:.2} + tiles {:.2}",
            mb(total), mb(header.len()), mb(regions), mb(lines), mb(street_lists), mb(main_streets), mb(tiles)
        );
        let mut sizes = Stats::default();
        sizes.add("file_bytes", total);
        sizes.add("header_bytes", header.len());
        sizes.add("distances", regions);
        sizes.add("lines", lines);
        sizes.add("street_lists", street_lists);
        sizes.add("main_streets", main_streets);
        sizes.add("nearest_section_bytes", tiles);
        Ok(sizes)
    }

    /// `roadfile::blocks::Header` reads it.
    fn header(&self) -> Vec<u8> {
        let [mut numbers, mut regions, mut main_streets, mut tiles, mut boxes] =
            [(); 5].map(|_| vec![]);
        let groups = self.groups.iter();
        let line_bytes = groups.map(|group| group.lines.len() + group.street_lists.len());
        for number in [
            TILES_PER_REGION,
            self.regions.len(),
            self.main_streets.len(),
            self.tiles.len(),
            STREETS_PER_MAIN_BLOCK,
            self.main_street_count,
            line_bytes.sum(),
        ] {
            vi(&mut numbers, number as u64)
        }
        for block in &self.regions {
            vi(&mut regions, block.len() as u64)
        }
        for block in &self.main_streets {
            vi(&mut main_streets, block.len() as u64)
        }
        let (mut last_south, mut last_west) = (0, 0);
        for tile in &self.tiles {
            vi(&mut tiles, tile.street_count as u64);
            vi(&mut tiles, tile.bytes.len() as u64);
            let [south, west, north, east] = match tile.bounds {
                Some([south, west, north, east]) => [
                    south.div_euclid(100),
                    west.div_euclid(100),
                    north.div_euclid(100) + 1,
                    east.div_euclid(100) + 1,
                ],
                None => [0; 4],
            };
            zz(&mut boxes, (south - last_south) as i64);
            zz(&mut boxes, (west - last_west) as i64);
            vi(&mut boxes, (north - south) as u64);
            vi(&mut boxes, (east - west) as u64);
            (last_south, last_west) = (south, west)
        }
        let packed = pack(&[&numbers, &regions, &main_streets, &tiles, &boxes]);
        let mut header = MAGIC.to_vec();
        let length = MAGIC.len() + 4 + 4 + packed.len();
        header.extend((length as u32).to_le_bytes());
        header.extend(VERSION.to_le_bytes());
        header.extend(packed);
        header
    }
}
