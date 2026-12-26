//! Lists the named places of an OpenStreetMap extract, for the search on the page.

use crate::args::Args;
use crate::Failure;
use osmpbf::{Element, ElementReader, RelMemberType};
use std::collections::HashMap;
use std::io::Write;

pub const HELP: &str = "\
Lists named places from an OpenStreetMap extract, for searching by name.

usage: roadfile places <extract.osm.pbf> <places.txt>

Writes one line per place, the most important kinds first. Separated by tabs:
  kind, name, longitude, latitude, and other names if there are any

Kinds: c city, t town, v village, s part of a town, h hamlet, a airport,
f ferry terminal, r railway station, m hospital, u university, g shopping mall.
";

/// In the order of the file. Similar matches are shown in this order too.
const ORDER: &str = "ctafmrvsugh";

const SETTLEMENTS: &str = "ctvsh";

/// Not listed itself: it is where the way to an airport ends.
const TERMINAL: char = 'T';

struct Place {
    kind: char,
    name: String,
    others: Vec<String>,
}

pub fn run(words: &[String]) -> Result<(), Failure> {
    let args = Args::parse(words, &[], &[])?;
    let [extract, out] = args.positions(["<extract.osm.pbf>", "<places.txt>"])?;
    let problem =
        |path: &str, error: &dyn std::fmt::Display| Failure::Other(format!("{path}: {error}"));

    let read = |visit: &mut dyn FnMut(Element)| {
        ElementReader::from_path(extract)
            .and_then(|reader| reader.for_each(visit))
            .map_err(|error| problem(extract, &error))
    };

    // Big places such as airports are drawn as outlines, and some outlines consist of several
    // ways. The file has nodes first, then ways, then relations, so this goes backwards.
    let mut outlines: Vec<(Place, Vec<i64>)> = vec![];
    let mut parts: HashMap<i64, Vec<usize>> = HashMap::new();
    read(&mut |element| {
        let Element::Relation(relation) = element else {
            return;
        };
        let Some(place) = place(&relation.tags().collect::<Vec<_>>()) else {
            return;
        };
        for member in relation.members() {
            if member.member_type == RelMemberType::Way {
                parts
                    .entry(member.member_id)
                    .or_default()
                    .push(outlines.len());
            }
        }
        outlines.push((place, vec![]));
    })?;

    let mut found: Vec<(Place, f64, f64)> = vec![];
    read(&mut |element| match element {
        Element::DenseNode(n) => {
            found.extend(place(&n.tags().collect::<Vec<_>>()).map(|p| (p, n.lon(), n.lat())))
        }
        Element::Node(n) => {
            found.extend(place(&n.tags().collect::<Vec<_>>()).map(|p| (p, n.lon(), n.lat())))
        }
        Element::Way(w) => {
            for outline in parts.get(&w.id()).into_iter().flatten() {
                outlines[*outline].1.extend(w.refs());
            }
            let tags: Vec<_> = w.tags().collect();
            outlines.extend(place(&tags).map(|p| (p, w.refs().collect())))
        }
        _ => {}
    })?;

    let mut corners: HashMap<i64, Option<(f64, f64)>> = HashMap::new();
    corners.extend(
        outlines
            .iter()
            .flat_map(|(_, nodes)| nodes)
            .map(|id| (*id, None)),
    );
    let mut put = |id, lon, lat| {
        if let Some(corner) = corners.get_mut(&id) {
            *corner = Some((lon, lat));
        }
    };
    read(&mut |element| match element {
        Element::DenseNode(n) => put(n.id(), n.lon(), n.lat()),
        Element::Node(n) => put(n.id(), n.lon(), n.lat()),
        _ => {}
    })?;
    // Towns are often mapped as a point in the centre and also as a border. The point is where
    // people want to go. The middle of the border can be a forest.
    let mut centres: HashMap<String, Vec<(f64, f64)>> = HashMap::new();
    for (place, lon, lat) in found
        .iter()
        .filter(|(place, ..)| SETTLEMENTS.contains(place.kind))
    {
        centres
            .entry(place.name.clone())
            .or_default()
            .push((*lon, *lat));
    }
    for (place, nodes) in outlines {
        let points: Vec<_> = nodes.iter().filter_map(|id| corners[id]).collect();
        if let Some((lon, lat)) = middle(&points) {
            let near = |c: &(f64, f64)| (c.0 - lon).abs() < 0.5 && (c.1 - lat).abs() < 0.5;
            let has_centre = centres.get(&place.name).is_some_and(|c| c.iter().any(near));
            if SETTLEMENTS.contains(place.kind) && has_centre {
                continue;
            }
            found.push((place, lon, lat));
        }
    }

    let lines = lines(to_terminals(found));
    std::fs::File::create(out)
        .and_then(|mut file| file.write_all(lines.concat().as_bytes()))
        .map_err(|error| problem(out, &error))?;
    println!("{} places", lines.len());
    Ok(())
}

/// What a thing is, if people would look for it by name.
fn place(tags: &[(&str, &str)]) -> Option<Place> {
    let get = |key: &str| tags.iter().find(|tag| tag.0 == key).map(|tag| tag.1);
    if get("aeroway") == Some("terminal") {
        let (name, others) = (String::new(), vec![]);
        return Some(Place {
            kind: TERMINAL,
            name,
            others,
        });
    }
    let kind = match (
        get("place"),
        get("aeroway"),
        get("amenity"),
        get("railway"),
        get("shop"),
    ) {
        (Some("city"), ..) => 'c',
        (Some("town"), ..) => 't',
        (Some("village"), ..) => 'v',
        (Some("suburb" | "quarter" | "neighbourhood"), ..) => 's',
        (Some("hamlet"), ..) => 'h',
        // Only airports with a code have passengers. The others are mostly airstrips.
        (_, Some("aerodrome"), ..) if get("iata").is_some() => 'a',
        (_, _, Some("ferry_terminal"), ..) => 'f',
        (_, _, Some("hospital"), ..) => 'm',
        (_, _, Some("university"), ..) => 'u',
        (_, _, _, Some("station"), _) => 'r',
        (_, _, _, _, Some("mall")) => 'g',
        _ => return None,
    };
    let clean = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = clean(get("name")?);
    if name.is_empty() {
        return None;
    }
    let mut others: Vec<String> = vec![];
    for key in ["name:en", "name:id", "short_name", "alt_name", "iata"] {
        for other in get(key).unwrap_or("").split(';').map(clean) {
            if !other.is_empty() && other != name && !others.contains(&other) {
                others.push(other);
            }
        }
    }
    Some(Place { kind, name, others })
}

/// Moves airports from the middle of the runway to their terminal, if it is on the map.
fn to_terminals(found: Vec<(Place, f64, f64)>) -> Vec<(Place, f64, f64)> {
    let (terminals, mut places): (Vec<_>, Vec<_>) = found
        .into_iter()
        .partition(|(place, ..)| place.kind == TERMINAL);
    for (_, lon, lat) in places.iter_mut().filter(|(place, ..)| place.kind == 'a') {
        let away = |t: &(Place, f64, f64)| (t.1 - *lon).hypot(t.2 - *lat);
        let nearest = terminals.iter().min_by(|a, b| away(a).total_cmp(&away(b)));
        // About 3 kilometres. A terminal farther away belongs to another airport.
        if let Some(terminal) = nearest.filter(|t| away(t) < 0.03) {
            (*lon, *lat) = (terminal.1, terminal.2);
        }
    }
    places
}

/// The middle of the box around some points.
fn middle(points: &[(f64, f64)]) -> Option<(f64, f64)> {
    let &(mut west, mut south) = points.first()?;
    let (mut east, mut north) = (west, south);
    for &(lon, lat) in points {
        (west, east) = (west.min(lon), east.max(lon));
        (south, north) = (south.min(lat), north.max(lat));
    }
    Some(((west + east) / 2.0, (south + north) / 2.0))
}

fn lines(mut found: Vec<(Place, f64, f64)>) -> Vec<String> {
    let rank = |place: &Place| ORDER.find(place.kind);
    found.sort_by(|(a, ax, ay), (b, bx, by)| {
        let names = (rank(a), &a.name).cmp(&(rank(b), &b.name));
        names.then(ax.total_cmp(bx)).then(ay.total_cmp(by))
    });
    // A place that is mapped both as a point and as an outline should appear once.
    found.dedup_by(|(b, bx, by), (a, ax, ay)| {
        a.kind == b.kind && a.name == b.name && (*ax - *bx).abs() < 0.02 && (*ay - *by).abs() < 0.02
    });
    let line = |(Place { kind, name, others }, lon, lat): &(Place, f64, f64)| {
        let mut line = format!("{kind}\t{name}\t{lon:.4}\t{lat:.4}");
        for other in others {
            line.push('\t');
            line.push_str(other);
        }
        line + "\n"
    };
    found.iter().map(line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_named_places_with_their_other_names() {
        let lisbon = [
            ("place", "city"),
            ("name", "Lisboa"),
            ("name:en", "Lisbon"),
            ("name:id", "Lisboa"),
        ];
        let lisbon = place(&lisbon).unwrap();
        assert_eq!(
            (lisbon.kind, lisbon.others),
            ('c', vec!["Lisbon".to_string()])
        );
        assert!(place(&[("place", "city")]).is_none());
        assert!(place(&[("aeroway", "aerodrome"), ("name", "Strip")]).is_none());
        assert!(place(&[("shop", "bakery"), ("name", "Roti")]).is_none());
    }

    #[test]
    fn writes_important_places_first_and_doubles_once() {
        let make = |kind, name: &str| Place {
            kind,
            name: name.into(),
            others: vec![],
        };
        let lines = lines(vec![
            (make('h', "Alpha"), 1.0, 1.0),
            (make('m', "RSUD"), 2.0, 2.0),
            (make('m', "RSUD"), 2.001, 2.001),
            (make('c', "Zulu"), 3.0, -3.0),
        ]);
        assert_eq!(
            lines,
            [
                "c\tZulu\t3.0000\t-3.0000\n",
                "m\tRSUD\t2.0000\t2.0000\n",
                "h\tAlpha\t1.0000\t1.0000\n"
            ]
        );
    }

    #[test]
    fn leads_to_the_terminal_of_an_airport() {
        let terminal = place(&[("aeroway", "terminal")]).unwrap();
        let airport = |lon| {
            (
                Place {
                    kind: 'a',
                    name: "X".into(),
                    others: vec![],
                },
                lon,
                0.0,
            )
        };
        let places = to_terminals(vec![airport(1.0), (terminal, 1.01, 0.01), airport(2.0)]);
        let points: Vec<_> = places.iter().map(|p| (p.1, p.2)).collect();
        assert_eq!(points, [(1.01, 0.01), (2.0, 0.0)]);
    }

    #[test]
    fn finds_the_middle_of_an_outline() {
        assert_eq!(
            middle(&[(0.0, 0.0), (4.0, 0.0), (4.0, 2.0)]),
            Some((2.0, 1.0))
        );
        assert_eq!(middle(&[]), None);
    }
}
