//! Computes many routes from a local road file, each with an empty cache.

use crate::args::Args;
use crate::Failure;
use roadfile::{Detail, Outcome, Road, FIRST_READ};
use std::io::Write;
use std::time::Instant;

pub const HELP: &str = "\
Computes many routes from a road file on this computer, each with an empty cache.

usage: roadfile check <file.road> <pairs.tsv>

Each line of the pairs file holds, separated by tabs: from longitude, from latitude,
to longitude, to latitude, and optionally the cost that the route should have.
`roadfile build --checks` writes such a file.

Prints a table with one line per route, or `none` when there is no route:
  want, got        expected and computed cost, in tenths of a second
  sec, m           driving time and length
  snapa, snapb     metres from the given points to the nearest street
  bytes, reqs      what was read from the file, and in how many pieces
  steps            how many times the route had to wait for a read
  uturns           how many times the route turns round
  streets, legs    how many streets it uses, and how many instructions it has
  points           points of the drawn line
  ms               computing time
";

const COLUMNS: &str =
    "want\tgot\tsec\tm\tsnapa\tsnapb\tbytes\treqs\tsteps\tuturns\tstreets\tlegs\tpoints\tms";
const THREADS: usize = 6;

pub fn run(words: &[String]) -> Result<(), Failure> {
    let args = Args::parse(words, &[], &[])?;
    let [file, pairs] = args.positions(["<file.road>", "<pairs.tsv>"])?;
    let bytes = std::fs::read(file).map_err(|e| Failure::Other(format!("{file}: {e}")))?;
    let start = &bytes[..bytes.len().min(FIRST_READ as usize)];
    Road::open(start).map_err(|e| Failure::Other(format!("{file}: {e}")))?;
    let text =
        std::fs::read_to_string(pairs).map_err(|e| Failure::Other(format!("{pairs}: {e}")))?;
    let pairs = parse_pairs(&text).map_err(|e| Failure::Other(format!("{pairs}: {e}")))?;

    let results: Vec<String> = std::thread::scope(|scope| {
        let chunks = pairs.chunks(pairs.len().div_ceil(THREADS).max(1));
        let workers: Vec<_> = chunks
            .map(|chunk| {
                let bytes = &bytes;
                scope.spawn(move || {
                    let mut road = Road::open(start).expect("it was opened before");
                    chunk
                        .iter()
                        .map(|pair| compute(&mut road, bytes, pair))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().unwrap())
            .collect()
    });
    // An error only means that nobody reads the rest of the table, as with `| head`.
    let mut out = std::io::stdout().lock();
    writeln!(out, "{COLUMNS}").ok();
    for line in results {
        writeln!(out, "{line}").ok();
    }
    Ok(())
}

fn parse_pairs(text: &str) -> Result<Vec<Vec<f64>>, String> {
    let parse_line = |(i, line): (usize, &str)| {
        let numbers: Option<Vec<f64>> = line.split('\t').map(|x| x.parse().ok()).collect();
        numbers
            .filter(|numbers| numbers.len() >= 4)
            .ok_or(format!("line {} needs at least four numbers", i + 1))
    };
    text.lines().enumerate().map(parse_line).collect()
}

fn compute(road: &mut Road, file: &[u8], pair: &[f64]) -> String {
    road.forget();
    let began = Instant::now();
    let (mut bytes, mut reads, mut rounds) = (FIRST_READ, 1, 1);
    let route = loop {
        match road.route((pair[0], pair[1]), (pair[2], pair[3]), Detail::Full) {
            Outcome::Need { ranges, .. } => {
                bytes += ranges.iter().map(|r| r.1).sum::<u64>();
                reads += ranges.len();
                rounds += 1;
                let parts: Vec<&[u8]> = ranges
                    .iter()
                    .map(|r| &file[r.0 as usize..(r.0 + r.1) as usize])
                    .collect();
                road.supply(&parts).unwrap();
            }
            Outcome::Found(route) => break route,
            _ => return "none".into(),
        }
    };
    format!(
        "{}\t{}\t{:.1}\t{:.0}\t{:.1}\t{:.1}\t{bytes}\t{reads}\t{rounds}\t{}\t{}\t{}\t{}\t{:.2}",
        pair.get(4).copied().unwrap_or(0.0),
        route.cost,
        route.seconds,
        route.metres,
        route.ends[0].metres,
        route.ends[1].metres,
        route.turns_round,
        route.streets,
        route.legs.len(),
        route.line.len(),
        began.elapsed().as_secs_f64() * 1e3
    )
}

#[cfg(test)]
mod tests {
    use super::parse_pairs;

    #[test]
    fn pairs() {
        assert_eq!(
            parse_pairs("1\t2\t3\t4\n5\t6\t7\t8\t9\n"),
            Ok(vec![vec![1., 2., 3., 4.], vec![5., 6., 7., 8., 9.]])
        );
        let message = Err("line 2 needs at least four numbers".to_string());
        assert_eq!(parse_pairs("1\t2\t3\t4\n1\t2\t3"), message);
        assert_eq!(parse_pairs("1\t2\t3\t4\n1\t2\tx\t4"), message);
    }
}
