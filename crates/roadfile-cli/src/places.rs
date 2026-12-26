//! Lists the named places of an OpenStreetMap extract, for the search on the page.

use crate::args::Args;
use crate::Failure;
use osmpbf::{Element, ElementReader, RelMemberType};
use std::collections::HashMap;
use std::io::Write;

pub const HELP: &str = "\
Lists named places from an OpenStreetMap extract, for searching by name.

usage: roadfile places <extract.osm.pbf> <places.txt> [--detailed]

  --detailed     also list streets, shops, schools, places of worship, offices and the like.
                 For a country the size of Portugal the list then gets too big for a web page

Writes one line per place, the most important kinds first. Separated by tabs:
  kind, name, longitude, latitude, and other names if there are any

Kinds: c city, t town, v village, s part of a town, h hamlet, a airport,
f ferry terminal, r railway station, m hospital, u university, g shopping mall.
Detailed: S street, i mosque, j church, w other place of worship, e school, d clinic,
q pharmacy, k market, b shop, x place to eat, l hotel, n bank, y filling station, p police,
o office, B bus station, z sight, park or sports ground, H housing estate, O other building.
";

/// In the order of the file. Similar matches are shown in this order too.
const ORDER: &str = "ctafmrvsughBkdpSHeijwoyqnlzxbO";

const STREET: char = 'S';

const SETTLEMENTS: &str = "ctvsh";

/// Not listed itself: it is where the way to an airport ends.
const TERMINAL: char = 'T';

struct Place {
    kind: char,
    name: String,
    others: Vec<String>,
}

pub fn run(words: &[String]) -> Result<(), Failure> {
    let args = Args::parse(words, &[], &["--detailed"])?;
    let detailed = args.has("--detailed");
    let place =
        |tags: &[(&str, &str)]| place(tags).or_else(|| detailed.then(|| detail(tags)).flatten());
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
    let mut streets = vec![];
    for (place, nodes) in outlines {
        let points: Vec<_> = nodes.iter().filter_map(|id| corners[id]).collect();
        if place.kind == STREET {
            // The middle of the box around a bent street can be off the street.
            if let Some(&(lon, lat)) = points.get(points.len() / 2) {
                streets.push((place, lon, lat, points.len()));
            }
            continue;
        }
        if let Some((lon, lat)) = middle(&points) {
            let near = |c: &(f64, f64)| (c.0 - lon).abs() < 0.5 && (c.1 - lat).abs() < 0.5;
            let has_centre = centres.get(&place.name).is_some_and(|c| c.iter().any(near));
            if SETTLEMENTS.contains(place.kind) && has_centre {
                continue;
            }
            found.push((place, lon, lat));
        }
    }

    found.extend(whole_streets(streets));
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
    named(kind, tags)
}

/// The things that only a detailed list has.
fn detail(tags: &[(&str, &str)]) -> Option<Place> {
    let get = |key: &str| tags.iter().find(|tag| tag.0 == key).map(|tag| tag.1);
    if let Some(highway) = get("highway") {
        const NO_STREETS: &[&str] = &[
            "construction",
            "proposed",
            "planned",
            "footway",
            "steps",
            "corridor",
            "bus_stop",
            "platform",
            "traffic_signals",
            "motorway_junction",
        ];
        return named(STREET, tags).filter(|_| !NO_STREETS.contains(&highway));
    }
    let by_amenity = |amenity| {
        Some(match amenity {
            "place_of_worship" => match get("religion") {
                Some("muslim") => 'i',
                Some("christian") => 'j',
                _ => 'w',
            },
            "school" | "kindergarten" | "college" => 'e',
            "clinic" | "doctors" | "dentist" => 'd',
            "pharmacy" => 'q',
            "marketplace" => 'k',
            "restaurant" | "cafe" | "fast_food" | "food_court" => 'x',
            "bank" | "atm" => 'n',
            "fuel" => 'y',
            "police" => 'p',
            "townhall" | "courthouse" | "post_office" | "fire_station" => 'o',
            "bus_station" => 'B',
            "community_centre" | "social_facility" | "library" | "events_venue" => 'O',
            _ => return None,
        })
    };
    let kind = get("amenity")
        .and_then(by_amenity)
        .or(get("healthcare").map(|_| 'd'))
        .or(get("shop").map(|_| 'b'))
        .or(get("office").map(|_| 'o'))
        .or(get("tourism").and_then(|tourism| match tourism {
            "hotel" | "guest_house" | "motel" | "hostel" | "apartment" => Some('l'),
            "information" => None,
            _ => Some('z'),
        }))
        .or(get("leisure").map(|_| 'z'))
        .or(get("natural").filter(|x| *x == "beach").map(|_| 'z'))
        .or(get("landuse").and_then(|landuse| match landuse {
            "residential" => Some('H'),
            "industrial" | "commercial" | "retail" | "cemetery" => Some('O'),
            _ => None,
        }))
        // Homes can carry the names of the people who live there, so they stay out.
        .or(get("building")
            .filter(|building| {
                !["house", "residential", "detached", "terrace", "hut"].contains(building)
            })
            .map(|_| 'O'))?;
    named(kind, tags)
}

fn named(kind: char, tags: &[(&str, &str)]) -> Option<Place> {
    let get = |key: &str| tags.iter().find(|tag| tag.0 == key).map(|tag| tag.1);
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

/// Streets consist of many ways. Lists a name once for every 4 kilometres or so, in the middle
/// of the way with the most points.
fn whole_streets(mut ways: Vec<(Place, f64, f64, usize)>) -> Vec<(Place, f64, f64)> {
    const APART: f64 = 0.04;
    ways.sort_by(|a, b| (&a.0.name, b.3).cmp(&(&b.0.name, a.3)));
    let mut streets: Vec<(Place, f64, f64)> = vec![];
    for (place, lon, lat, _) in ways {
        let same = streets
            .iter()
            .rev()
            .take_while(|street| street.0.name == place.name);
        let mut same = same.map(|street| (street.1 - lon).hypot(street.2 - lat));
        if !same.any(|away| away < APART) {
            streets.push((place, lon, lat));
        }
    }
    streets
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
        // Two branches of a shop can be close to each other.
        let same = if "ctafmrvsugh".contains(a.kind) {
            0.02
        } else {
            0.001
        };
        a.kind == b.kind && a.name == b.name && (*ax - *bx).abs() < same && (*ay - *by).abs() < same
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
    fn lists_details_but_no_homes() {
        let kind = |tags: &[(&str, &str)]| {
            let mut tags = tags.to_vec();
            tags.push(("name", "X"));
            detail(&tags).map(|place| place.kind)
        };
        let mosque = [("amenity", "place_of_worship"), ("religion", "muslim")];
        assert_eq!(kind(&mosque), Some('i'));
        assert_eq!(kind(&[("highway", "residential")]), Some('S'));
        assert_eq!(kind(&[("highway", "proposed")]), None);
        assert_eq!(kind(&[("shop", "bakery")]), Some('b'));
        assert_eq!(kind(&[("building", "yes")]), Some('O'));
        assert_eq!(kind(&[("building", "house")]), None);
        assert_eq!(kind(&[("man_made", "survey_point")]), None);
    }

    #[test]
    fn lists_a_street_once_per_neighbourhood() {
        let way = |name: &str, lon, points| {
            let tags = [("highway", "residential"), ("name", name)];
            (detail(&tags).unwrap(), lon, 0.0, points)
        };
        let ways = vec![
            way("A", 0.0, 2),
            way("A", 0.01, 9),
            way("A", 1.0, 3),
            way("B", 0.0, 2),
        ];
        let streets = whole_streets(ways);
        let found: Vec<_> = streets.iter().map(|s| (s.0.name.as_str(), s.1)).collect();
        assert_eq!(found, [("A", 0.01), ("A", 1.0), ("B", 0.0)]);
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
