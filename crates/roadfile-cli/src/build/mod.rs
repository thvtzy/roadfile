//! Builds a road file from an OpenStreetMap extract. The steps, in this order:
//!
//! - [`osm`] and [`profile`] read the ways that the vehicle can use.
//! - [`streets`] cuts them at junctions, and [`turns`] adds turn costs and restrictions. The
//!   result is a [`graph`].
//! - [`network`] leaves out what no route can use.
//! - [`hierarchy`] adds shortcuts, and finds the road that each of them stands for.
//! - [`layout`] and [`numbering`] decide where streets and states go in the file.
//! - [`lines`], [`regions`] and [`tiles`] write the blocks, and [`file`] puts them together.
//!   `blocks.rs` in the `roadfile` crate describes the format from the side of the reader.

mod file;
mod graph;
mod hierarchy;
mod layout;
mod lines;
mod network;
mod numbering;
mod osm;
mod profile;
mod random_routes;
mod regions;
mod stats;
mod streets;
mod tiles;
mod turns;

use crate::args::Args;
use crate::Failure;
use graph::Graph;
use hierarchy::{Hierarchy, Insides, Road};
use layout::Layout;
use network::Network;
use numbering::Numbering;
use osm::Extract;
use profile::{Rules, Speeds, Vehicle};
use roadfile::fmt::rss_mb;
use stats::Stats;
use std::path::Path;
use std::time::Instant;

pub const HELP: &str = "\
Makes a road file from an OpenStreetMap extract.

usage: roadfile build <extract.osm.pbf> <out.road> [options]

  --drive right|left         side of the road that traffic keeps to (default right)
  --vehicle car|motorcycle   who the routes are for (default car). A file is for one of them.
                             With --speeds indonesia, motorcycles stay off toll roads
  --speeds osrm|indonesia    usual speeds: those of OSRM's car profile, which fit Europe, or
                             slower ones for Indonesia (default osrm)
  --threads N                threads to use where possible (default 6)
  --checks N                 also write <out.road>.checks.tsv with N random routes and their
                             costs, computed without the road file, for `roadfile check`
  --no-turn-costs            turns, traffic lights and gates take no time, only turning round
                             does. This exists for comparisons with an engine without turn
                             costs; it makes real routes worse

Statistics go to <out.road>.json. A country the size of Portugal takes about two minutes and
1.6 GB of memory.
";

struct Options<'a> {
    extract: &'a str,
    out: &'a str,
    keep_left: bool,
    rules: Rules,
    threads: usize,
    checks: usize,
    with_turn_costs: bool,
}

/// Everything that the blocks are written from.
struct Plan {
    network: Network,
    hierarchy: Hierarchy,
    /// The road of each link of the hierarchy.
    roads: Vec<Road>,
    layout: Layout,
    numbering: Numbering,
}

pub fn run(words: &[String]) -> Result<(), Failure> {
    let options = ["--drive", "--vehicle", "--speeds", "--threads", "--checks"];
    let args = Args::parse(words, &options, &["--no-turn-costs"])?;
    let [extract, out] = args.positions(["<extract.osm.pbf>", "<out.road>"])?;
    let options = Options {
        extract,
        out,
        keep_left: args.choice("--drive", &[("right", false), ("left", true)])?,
        rules: Rules {
            vehicle: args.choice(
                "--vehicle",
                &[("car", Vehicle::Car), ("motorcycle", Vehicle::Motorcycle)],
            )?,
            speeds: args.choice(
                "--speeds",
                &[("osrm", Speeds::Osrm), ("indonesia", Speeds::Indonesia)],
            )?,
        },
        threads: args.number("--threads", 6)?,
        checks: args.number("--checks", 0)?,
        with_turn_costs: !args.has("--no-turn-costs"),
    };
    if options.threads == 0 {
        return Err(Failure::Usage("--threads must be at least 1".into()));
    }
    // A build can take minutes, so mistakes should show before it.
    let folder = Path::new(out)
        .parent()
        .filter(|p| !p.as_os_str().is_empty());
    if let Some(folder) = folder.filter(|folder| !folder.is_dir()) {
        let message = format!("the folder {} does not exist", folder.display());
        return Err(Failure::Other(message));
    }
    build(&options)
}

fn build(options: &Options) -> Result<(), Failure> {
    let began = Instant::now();
    let progress = |step: &str| {
        let seconds = began.elapsed().as_secs_f64();
        println!("{seconds:6.1} s, {:5.0} MB  {step}", rss_mb())
    };
    let mut stats = Stats::default();

    let mut extract = Extract::read(options.extract, options.rules, options.with_turn_costs)
        .map_err(|e| Failure::Other(format!("{}: {e}", options.extract)))?;
    stats.report(
        "restrictions through a way (ignored)",
        extract.ignored_restrictions,
    );
    progress("read the extract");

    let graph = Graph::new(options.keep_left, options.with_turn_costs);
    let cut = streets::cut(graph, &mut extract, &mut stats);
    let graph = turns::add_turns(cut, &extract, &mut stats);
    drop(extract);
    progress("made the graph");

    let network = Network::new(graph, &mut stats);
    if network.states.is_empty() {
        let message = format!("{} has no roads for this vehicle", options.extract);
        return Err(Failure::Other(message));
    }
    let steps = network.steps();
    let fast_graph = hierarchy::contract(&steps);
    let insides = Insides::of(&fast_graph);
    let engine = (options.checks > 0).then_some(fast_graph);
    let hierarchy = Hierarchy::new(insides, &network, &steps);
    drop(steps);
    progress("made the hierarchy");

    let roads = hierarchy::roads(&hierarchy, &network.graph);
    progress("found the roads of its links");

    let layout = Layout::new(&network, &hierarchy);
    let trip_ends: Vec<_> = (0..layout.region_count())
        .map(|region| {
            let streets = layout.streets_of_region(region);
            numbering::find_trip_ends(&network, &hierarchy, streets)
        })
        .collect();
    let numbering = Numbering::new(&network, &hierarchy, &layout, &trip_ends, options.threads);
    let plan = Plan {
        network,
        hierarchy,
        roads,
        layout,
        numbering,
    };
    progress("numbered streets and states");

    let groups = lines::write_groups(&plan, options.threads);
    progress("wrote lines and street lists");
    let regions = regions::write_regions(&plan, &trip_ends, &groups, options.threads);
    progress("wrote regions");
    let blocks = file::Blocks {
        regions,
        groups,
        main_streets: tiles::write_main_streets(&plan, options.threads),
        main_street_count: plan.layout.main_streets.len(),
        tiles: tiles::write_tiles(&plan, options.threads),
    };
    progress("wrote main streets and tiles");

    let write_error = |e: std::io::Error| Failure::Other(format!("{}: {e}", options.out));
    let mut all_stats = blocks.write(options.out).map_err(write_error)?;
    let seconds = began.elapsed().as_secs_f64();
    all_stats.add("build_seconds", format!("{seconds:.1}"));
    all_stats.add("peak_memory_mb", format!("{:.0}", rss_mb()));
    all_stats.add("regions", blocks.regions.len());
    all_stats.add("main_street_blocks", blocks.main_streets.len());
    all_stats.add("tiles", blocks.tiles.len());
    all_stats.add("line_groups", blocks.groups.len());
    all_stats.append(stats);
    std::fs::write(format!("{}.json", options.out), all_stats.to_json()).map_err(write_error)?;

    if let Some(engine) = engine {
        let routes = random_routes::compute(&plan, &engine, options.checks);
        let path = format!("{}.checks.tsv", options.out);
        std::fs::write(&path, routes).map_err(write_error)?;
        progress(&format!("wrote {} random routes to {path}", options.checks))
    }
    Ok(())
}
