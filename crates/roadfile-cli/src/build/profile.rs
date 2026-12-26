//! Which ways a car or a motorcycle may use, how fast, and what the nodes on them cost.
//!
//! For cars this is a port of OSRM's `car.lua` (v26.11.0), so that routes can be compared with
//! those of OSRM. Motorcycles differ only where [`Vehicle`] is asked.

pub type Tags<'a> = [(&'a str, &'a str)];

pub fn get<'a>(tags: &Tags<'a>, key: &str) -> Option<&'a str> {
    tags.iter().find(|tag| tag.0 == key).map(|tag| tag.1)
}

/// The most specific key that is set for one direction, where "key:forward" beats "key".
fn get_directed<'a>(tags: &Tags<'a>, keys: &[&str], direction: usize) -> Option<&'a str> {
    let suffix = ["forward", "backward"][direction];
    keys.iter()
        .find_map(|key| get(tags, &format!("{key}:{suffix}")).or(get(tags, key)))
}

/// One direction of a way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Direction {
    pub open: bool,
    /// In km/h.
    pub speed: f32,
    /// How pleasant the road is, up to 1. The cost of a road is its time divided by this.
    pub rate: f32,
    /// Only for those who live there, visit or deliver.
    pub local_access: bool,
}

#[derive(Clone, Debug)]
pub struct Way {
    /// Along the way, and against it.
    pub directions: [Direction; 2],
    /// Seconds for the whole way when a tag says so, as for ferries. Otherwise 0.
    pub duration: f32,
    /// Name, and after a tab the road number.
    pub name: String,
    pub roundabout: bool,
    /// A connection between roads, such as a motorway ramp.
    pub link_road: bool,
    /// Whether trips can start and end here.
    pub can_snap: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Vehicle {
    Car,
    Motorcycle,
}

impl Vehicle {
    /// What OpenStreetMap calls it in keys such as "oneway:motorcar".
    pub fn key(self) -> &'static str {
        match self {
            Vehicle::Car => "motorcar",
            Vehicle::Motorcycle => "motorcycle",
        }
    }

    /// Keys that say who may use a road, the most specific one first.
    pub fn access_keys(self) -> [&'static str; 4] {
        [self.key(), "motor_vehicle", "vehicle", "access"]
    }
}

/// What a road file is made for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rules {
    pub vehicle: Vehicle,
    pub speeds: Speeds,
}

impl Rules {
    /// Indonesian toll roads are closed to motorcycles by law, but not every part of them says
    /// so in OpenStreetMap. The few with a lane for motorcycles do say that.
    fn is_closed_toll_road(self, tags: &Tags) -> bool {
        self.vehicle == Vehicle::Motorcycle
            && self.speeds == Speeds::Indonesia
            && (is_in(&["motorway", "motorway_link"], get(tags, "highway"))
                || get(tags, "toll") == Some("yes"))
            && !is_in(ALLOWED, get(tags, "motorcycle"))
    }
}

const ALLOWED: &[&str] = &[
    "yes",
    "motorcar",
    "motorcycle",
    "motor_vehicle",
    "vehicle",
    "permissive",
    "designated",
    "hov",
];
const FORBIDDEN: &[&str] = &[
    "no",
    "agricultural",
    "forestry",
    "emergency",
    "psv",
    "taxi",
    "share_taxi",
    "minibus",
    "bus",
    "foot",
    "emergency_vehicle",
    "restricted",
    "military",
    "official",
    "customers",
    "private",
    "delivery",
    "destination",
    "permit",
    "residents",
];
const LOCAL_ACCESS: &[&str] = &[
    "private",
    "delivery",
    "destination",
    "customers",
    "permit",
    "residents",
    "unknown",
];
/// Roads that stay open for local access. Others are closed by the same tags.
const LOCAL_ACCESS_HIGHWAYS: &[&str] = &[
    "motorway",
    "motorway_link",
    "trunk",
    "trunk_link",
    "primary",
    "primary_link",
    "secondary",
    "secondary_link",
    "tertiary",
    "tertiary_link",
    "residential",
    "living_street",
    "unclassified",
    "service",
    "winter_road",
    "ice_road",
];
const CLOSED_HIGHWAYS: &[&str] = &[
    "steps",
    "construction",
    "proposed",
    "area",
    "reversible",
    "impassable",
    "hov_lanes",
];
const SLOW_SERVICE_ROADS: &[&str] = &[
    "alley",
    "parking",
    "parking_aisle",
    "driveway",
    "drive-through",
    "drive-thru",
];
/// Things on a road that do not stop cars.
const PASSABLE_BARRIERS: &[&str] = &[
    "cattle_grid",
    "border_control",
    "toll_booth",
    "sally_port",
    "no",
    "entrance",
    "height_restrictor",
    "arch",
];

/// Things on a road that stop cars, but have room for a motorcycle.
const MOTORCYCLE_GAPS: &[&str] = &["bollard", "block"];

/// Speed on ways that have no usual speed but are explicitly open to the vehicle.
const OPENED_SPEED: f32 = 10.;
/// Speed of ferries, and of bridges that open for ships, when no duration is given.
const FERRY_SPEED: f32 = 5.;
const CAR_TRAIN_SPEED: f32 = 10.;
/// Marks a speed that no rule has set yet.
const UNKNOWN_SPEED: f32 = -1.;

fn is_in(list: &[&str], value: Option<&str>) -> bool {
    value.is_some_and(|value| list.contains(&value))
}

/// Of several values such as "no;destination", the one that lets the most cars through.
fn most_open(value: Option<&str>) -> Option<&str> {
    let value = value?;
    if !value.contains(';') {
        return Some(value);
    }
    let mut best = (-1, value);
    for part in value.split(';').map(str::trim) {
        let openness = if ALLOWED.contains(&part) {
            3
        } else if LOCAL_ACCESS.contains(&part) {
            2
        } else if FORBIDDEN.contains(&part) {
            1
        } else {
            0
        };
        if openness > best.0 {
            best = (openness, part)
        }
    }
    Some(best.1)
}

/// The first number in a text. A comma counts as a decimal point.
fn first_number(text: &str) -> Option<f64> {
    let text = text.replace(',', ".");
    let start = text.find(|c: char| c.is_ascii_digit())?;
    let digits = |from: usize| {
        let rest = &text.as_bytes()[from..];
        from + rest.iter().take_while(|c| c.is_ascii_digit()).count()
    };
    let mut end = digits(start);
    if text[end..].starts_with('.') {
        end = digits(end + 1)
    }
    text[start..end].trim_end_matches('.').parse().ok()
}

/// "3.5", "3.5 m" and "11'6\"".
fn metres(text: &str) -> Option<f64> {
    let number = first_number(text)?;
    let Some(feet_mark) = text.find('\'') else {
        return Some(number);
    };
    let inches: String = text[feet_mark..]
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    Some((number * 12. + inches.parse().unwrap_or(0.)) * 0.0254)
}

fn height(text: &str) -> Option<f64> {
    if ["default", "none", "no-sign", "unsigned"].contains(&text) {
        Some(4.5)
    } else {
        metres(text)
    }
}

/// Tonnes, unless the text names another unit.
fn kilograms(text: &str) -> Option<f64> {
    let number = first_number(text)?;
    Some(if text.contains("lbs") {
        number * 0.45359237
    } else if text.contains("kg") {
        number
    } else {
        number * 1000.
    })
}

/// "MM", "HH:MM", "HH:MM:SS" and "PT1H30M" in seconds.
fn duration(text: &str) -> Option<f32> {
    if let Some(rest) = text.strip_prefix("PT") {
        let mut digits = String::new();
        let mut seconds = 0.;
        for c in rest.chars() {
            if c.is_ascii_digit() {
                digits.push(c);
                continue;
            }
            let number: f32 = digits.parse().ok()?;
            digits.clear();
            seconds += number
                * match c {
                    'H' => 3600.,
                    'M' => 60.,
                    'S' => 1.,
                    _ => return None,
                }
        }
        return Some(seconds);
    }
    let parts: Option<Vec<f32>> = text.split(':').map(|part| part.parse().ok()).collect();
    match parts?[..] {
        [minutes] => Some(minutes * 60.),
        [hours, minutes] => Some(hours * 3600. + minutes * 60.),
        [hours, minutes, seconds] => Some(hours * 3600. + minutes * 60. + seconds),
        _ => None,
    }
}

/// Which table of usual driving speeds to use, in km/h.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Speeds {
    /// The table of OSRM's car profile, which fits European roads.
    Osrm,
    /// National roads: about 2.15 hours per 100 km according to the Ministry of Public Works.
    /// Toll roads: 99 km from Balikpapan to Samarinda in about 75 minutes. The smaller roads
    /// are scaled down from there by judgement.
    Indonesia,
}

impl Speeds {
    fn usual(self, highway: &str) -> Option<f32> {
        match self {
            Speeds::Osrm => Some(match highway {
                "motorway" => 90.,
                "motorway_link" => 45.,
                "trunk" => 85.,
                "trunk_link" => 40.,
                "primary" => 65.,
                "primary_link" => 30.,
                "secondary" => 55.,
                "secondary_link" => 25.,
                "tertiary" => 40.,
                "tertiary_link" => 20.,
                "unclassified" => 25.,
                "residential" => 25.,
                "living_street" => 10.,
                "service" => 15.,
                "winter_road" => 20.,
                "ice_road" => 15.,
                _ => return None,
            }),
            Speeds::Indonesia => Some(match highway {
                "motorway" => 80.,
                "motorway_link" => 35.,
                "trunk" => 45.,
                "trunk_link" => 30.,
                "primary" => 42.,
                "primary_link" => 25.,
                "secondary" => 35.,
                "secondary_link" => 22.,
                "tertiary" => 30.,
                "tertiary_link" => 18.,
                "unclassified" => 22.,
                "residential" => 18.,
                "living_street" => 10.,
                "service" => 12.,
                _ => return None,
            }),
        }
    }

    /// The speed on a road with a signposted limit.
    fn limited(self, usual: f32, limit: f32) -> f32 {
        match self {
            Speeds::Osrm => limit * 0.8,
            // Signs rarely tell how fast traffic really moves, so they can only slow it down.
            Speeds::Indonesia if usual > 0. => usual.min(limit),
            Speeds::Indonesia => limit * 0.8,
        }
    }
}

/// A speed limit in km/h, or 0 when the text is not understood.
fn speed_limit(text: &str) -> f32 {
    let digits: String = text.chars().take_while(|c| c.is_ascii_digit()).collect();
    if let Ok(number) = digits.parse::<f32>() {
        return if text.contains("mph") || text.contains("mp/h") {
            number * 1.609
        } else {
            number
        };
    }
    let text = text.to_lowercase();
    match text.as_str() {
        "none" => return 140.,
        "es:trunk" => return 90.,
        _ => {}
    }
    // A country and a kind of road, as in "DE:urban".
    for (colon, _) in text.match_indices(':') {
        let before = text[..colon].chars().rev().take(2);
        let has_country = before.filter(|c| c.is_alphabetic()).count() == 2;
        let after = text[colon + 1..].chars();
        let kind: String = after.take_while(|c| c.is_alphabetic()).collect();
        if has_country && !kind.is_empty() {
            return match kind.as_str() {
                "urban" => 50.,
                "rural" => 90.,
                "trunk" => 110.,
                "motorway" => 130.,
                _ => 0.,
            };
        }
    }
    0.
}

fn surface_speed(surface: &str) -> Option<f32> {
    Some(match surface {
        "cement" | "compacted" | "fine_gravel" => 80.,
        "paving_stones" | "metal" | "bricks" => 60.,
        "grass" | "wood" | "sett" | "grass_paver" | "gravel" | "unpaved" | "ground" | "dirt"
        | "pebblestone" | "tartan" => 40.,
        "cobblestone" | "clay" | "snow" => 30.,
        "earth" | "stone" | "rocky" | "sand" | "ice" => 20.,
        "laterite" => 15.,
        "mud" => 10.,
        _ => return None,
    })
}

fn track_speed(tracktype: &str) -> Option<f32> {
    Some(match tracktype {
        "grade1" => 60.,
        "grade2" => 40.,
        "grade3" => 30.,
        "grade4" => 25.,
        "grade5" => 20.,
        _ => return None,
    })
}

fn smoothness_speed(smoothness: &str) -> Option<f32> {
    Some(match smoothness {
        "intermediate" => 80.,
        "bad" => 40.,
        "very_bad" => 20.,
        "horrible" => 10.,
        "very_horrible" => 5.,
        "impassable" => 0.,
        _ => return None,
    })
}

fn is_closed(tags: &Tags) -> bool {
    let is = |key: &str, value: &str| get(tags, key) == Some(value);
    let highway = get(tags, "highway").unwrap_or("");
    let under_construction = get(tags, "construction")
        .is_some_and(|value| !["no", "widening", "minor"].contains(&value));
    CLOSED_HIGHWAYS.contains(&highway)
        || (highway.is_empty() && get(tags, "proposed").is_some())
        || under_construction
        || is("area", "yes")
        || is("railway", "construction")
        || is("oneway", "reversible")
        || is("impassable", "yes")
        || is("status", "impassable")
        || is("service", "emergency_access")
}

/// Whether a limit on height, width, length or weight keeps out a normal car or motorcycle.
fn is_too_small(tags: &Tags, vehicle: Vehicle, direction: usize) -> bool {
    let (tallest, widest, longest, heaviest) = match vehicle {
        Vehicle::Car => (2., 1.9, 4.8, 2000.),
        Vehicle::Motorcycle => (1.7, 0.8, 2.2, 300.),
    };
    let limit = |keys: &[&str], parse: fn(&str) -> Option<f64>| {
        get_directed(tags, keys, direction).and_then(parse)
    };
    let widths = ["maxwidth:physical", "maxwidth", "width", "est_width"];
    limit(&["maxheight:physical", "maxheight"], height).is_some_and(|x| x < tallest)
        || limit(&widths, metres).is_some_and(|x| x <= widest)
        || limit(&["maxlength"], metres).is_some_and(|x| x < longest)
        || limit(&["maxweightrating", "maxweight"], kilograms).is_some_and(|x| x < heaviest)
}

/// See [`Direction::rate`].
fn rates(tags: &Tags, rules: Rules, both_open: bool, oneway: Option<&str>) -> [f32; 2] {
    let is = |key: &str, value: &str| get(tags, key) == Some(value);
    let mut narrowness = 1f32;
    // Motorcycles can pass each other on any road.
    if both_open && rules.vehicle == Vehicle::Car {
        if is("lane_markings", "no") {
            narrowness = 0.75
        }
        match get(tags, "width").and_then(metres) {
            Some(width) if width <= 3. => narrowness = 0.5,
            Some(width) if width < 4. => narrowness = 0.6,
            Some(width) if width < 5. => narrowness = 0.75,
            Some(width) if width < 6. => narrowness = 0.8,
            _ => {}
        }
        let lanes = get(tags, "lanes").unwrap_or("");
        let digits: String = lanes.chars().take_while(|c| c.is_ascii_digit()).collect();
        // In Indonesia, "1" on a main road means one lane for each direction: even the national
        // road from Samarinda to Bontang has it.
        let is_per_direction = rules.speeds == Speeds::Indonesia
            && is_in(
                &["trunk", "primary", "secondary", "tertiary"],
                get(tags, "highway"),
            );
        if !is_per_direction && digits.parse::<u32>().is_ok_and(|lanes| lanes <= 1) {
            narrowness = 0.5
        }
    }
    let mut rate = narrowness;
    if is_in(SLOW_SERVICE_ROADS, get(tags, "service")) {
        rate = rate.min(0.5)
    }
    if oneway == Some("alternating") {
        rate = rate.min(0.4)
    }
    if is("side_road", "yes") || is("side_road", "rotary") {
        rate = rate.min(0.8)
    }
    // Those who have to give way lose time.
    let yielding = rate.min(0.7);
    [
        if is("priority", "backward") {
            yielding
        } else {
            rate
        },
        if is("priority", "forward") {
            yielding
        } else {
            rate
        },
    ]
}

/// What the tags of a way mean for a vehicle. None when it cannot be used.
pub fn way(tags: &Tags, rules: Rules) -> Option<Way> {
    let Rules { vehicle, speeds } = rules;
    let is = |key: &str, value: &str| get(tags, key) == Some(value);
    let highway = get(tags, "highway").unwrap_or("");
    let route = get(tags, "route").unwrap_or("");
    if (highway.is_empty() && route.is_empty()) || is_closed(tags) {
        return None;
    }
    if rules.is_closed_toll_road(tags) {
        return None;
    }

    let access = [0, 1].map(|d| most_open(get_directed(tags, &vehicle.access_keys(), d)));
    let mut local_access =
        access.map(|value| LOCAL_ACCESS_HIGHWAYS.contains(&highway) && is_in(LOCAL_ACCESS, value));
    let mut open = [0, 1].map(|d| {
        let forbidden = is_in(FORBIDDEN, access[d]) && !local_access[d];
        !forbidden && !is_too_small(tags, vehicle, d)
    });
    if open == [false; 2] {
        return None;
    }
    if is("hov", "designated") {
        local_access = [true; 2]
    }

    let roundabout = is("junction", "roundabout") || is("junction", "circular");
    let oneway = get(tags, &format!("oneway:{}", vehicle.key()))
        .or(get(tags, "oneway:motor_vehicle"))
        .or(get(tags, "oneway:vehicle"))
        .or(get(tags, "oneway"));
    match oneway {
        Some("-1") => open[0] = false,
        Some("yes" | "1" | "true") => open[1] = false,
        Some("no") => {}
        _ if highway == "motorway" || roundabout => open[1] = false,
        _ => {}
    }

    let tagged_duration = get(tags, "duration").and_then(duration).map(|d| d.max(1.));
    let mut duration = 0.;
    let mut speed = [UNKNOWN_SPEED; 2];
    let mut is_ferry = false;
    if route == "ferry" || route == "shuttle_train" {
        is_ferry = true;
        open = [true; 2];
        speed = [if route == "ferry" {
            FERRY_SPEED
        } else {
            CAR_TRAIN_SPEED
        }; 2];
        duration = tagged_duration.unwrap_or(0.)
    }
    if is("bridge", "movable") {
        is_ferry = false;
        open = [true; 2];
        match tagged_duration {
            Some(tagged) => duration = tagged,
            None => speed = [FERRY_SPEED; 2],
        }
    }
    if speed == [UNKNOWN_SPEED; 2] {
        if let Some(usual) = speeds.usual(highway) {
            speed = [usual; 2]
        } else {
            for d in 0..2 {
                if access[d].is_some() && !is_in(FORBIDDEN, access[d]) {
                    speed[d] = OPENED_SPEED
                } else if access[d].is_none() && access[1 - d].is_some() {
                    open[d] = false
                }
            }
        }
        if speed == [UNKNOWN_SPEED; 2] && duration <= 0. {
            return None;
        }
    }
    let limit_keys = [
        "maxspeed:advisory",
        "maxspeed",
        "source:maxspeed",
        "maxspeed:type",
    ];
    let road_quality = [
        get(tags, "surface").and_then(surface_speed),
        get(tags, "tracktype").and_then(track_speed),
        get(tags, "smoothness").and_then(smoothness_speed),
    ];
    for (d, speed) in speed.iter_mut().enumerate() {
        let limit = get_directed(tags, &limit_keys, d).map_or(0., speed_limit);
        if limit > 0. {
            *speed = speeds.limited(*speed, limit)
        }
        for most in road_quality.into_iter().flatten() {
            *speed = speed.min(most)
        }
    }

    let rates = rates(tags, rules, open == [true; 2], oneway);
    let directions = [0, 1].map(|d| Direction {
        open: open[d] && (speed[d] > 0. || duration > 0.),
        speed: speed[d],
        rate: rates[d],
        local_access: local_access[d],
    });
    if !directions[0].open && !directions[1].open {
        return None;
    }
    let name = get(tags, "name").unwrap_or("");
    let number = get(tags, "ref").unwrap_or("");
    Some(Way {
        directions,
        duration,
        name: if number.is_empty() {
            name.to_string()
        } else {
            format!("{name}\t{number}")
        },
        roundabout,
        link_road: highway.ends_with("_link"),
        can_snap: !is_ferry && !(highway == "service" && access[0] == Some("private")),
    })
}

/// Something on a node that holds up traffic, such as a traffic light.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Delay {
    /// In tenths of a second.
    pub time: u32,
    /// The direction of the way that has to wait. None: both.
    pub direction: Option<usize>,
    /// A stop sign that only holds up the less important road.
    pub minor_road_only: bool,
}

impl Delay {
    pub fn applies_to(&self, direction: usize) -> bool {
        self.direction.is_none_or(|d| d == direction)
    }
}

/// What a node does to traffic.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Node {
    /// The vehicle cannot pass.
    pub is_barrier: bool,
    pub delays: Vec<Delay>,
}

const GATE_TIME: u32 = 600;
const STOP_TIME: u32 = 20;
const GIVE_WAY_TIME: u32 = 10;

pub fn node(tags: &Tags, vehicle: Vehicle) -> Node {
    let mut node = Node::default();
    let is = |key: &str, value: &str| get(tags, key) == Some(value);
    let access = most_open(vehicle.access_keys().iter().find_map(|key| get(tags, key)));
    if access.is_some() {
        node.is_barrier = is_in(FORBIDDEN, access) && !is_in(LOCAL_ACCESS, access)
    } else if let Some(barrier) = get(tags, "barrier") {
        let is_gate = barrier == "gate" || barrier == "lift_gate";
        let is_passable = is_gate
            || PASSABLE_BARRIERS.contains(&barrier)
            || (vehicle == Vehicle::Motorcycle && MOTORCYCLE_GAPS.contains(&barrier))
            || is("bollard", "rising")
            || is("kerb", "lowered")
            || is("kerb", "flush")
            || (barrier == "kerb" && is("highway", "crossing"))
            || (barrier == "fence" && (is("sensory", "audible") || is("sensory", "audio")));
        let is_low = barrier == "height_restrictor"
            && get(tags, "maxheight")
                .and_then(height)
                .is_some_and(|height| height < 2.);
        node.is_barrier = !is_passable || is_low;
        if is_gate {
            node.delays.push(Delay {
                time: GATE_TIME,
                direction: None,
                minor_road_only: false,
            })
        }
    }
    let direction = get(tags, "direction");
    let (time, direction) = match get(tags, "highway") {
        Some("traffic_signals") => (
            STOP_TIME,
            get(tags, "traffic_signals:direction").or(direction),
        ),
        Some("stop") => (STOP_TIME, direction),
        Some("give_way") => (GIVE_WAY_TIME, direction),
        _ => return node,
    };
    node.delays.push(Delay {
        time,
        direction: match direction {
            Some("forward") => Some(0),
            Some("backward") => Some(1),
            _ => None,
        },
        minor_road_only: is("highway", "stop") && is("stop", "minor"),
    });
    node
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAR: Rules = Rules {
        vehicle: Vehicle::Car,
        speeds: Speeds::Osrm,
    };
    const INDONESIAN_CAR: Rules = Rules {
        vehicle: Vehicle::Car,
        speeds: Speeds::Indonesia,
    };
    const MOTORCYCLE: Rules = Rules {
        vehicle: Vehicle::Motorcycle,
        speeds: Speeds::Indonesia,
    };

    #[test]
    fn reads_units() {
        assert_eq!(first_number("ca. 3,5 m"), Some(3.5));
        assert_eq!(first_number("4."), Some(4.));
        assert_eq!(first_number("none"), None);
        assert!((metres("6'6\"").unwrap() - 1.9812).abs() < 1e-9);
        assert_eq!(kilograms("3.5"), Some(3500.));
        assert_eq!(kilograms("800 kg"), Some(800.));
        assert_eq!(duration("1:30"), Some(5400.));
        assert_eq!(duration("PT1H5M"), Some(3900.));
        assert_eq!(duration("a while"), None);
    }

    #[test]
    fn reads_speed_limits() {
        assert_eq!(speed_limit("50"), 50.);
        assert_eq!(speed_limit("30 mph"), 30. * 1.609);
        assert_eq!(speed_limit("DE:rural"), 90.);
        assert_eq!(speed_limit("signals"), 0.);
    }

    #[test]
    fn oneway_streets() {
        let open = |tags: &Tags| {
            let way = way(tags, CAR).unwrap();
            way.directions.map(|direction| direction.open)
        };
        assert_eq!(open(&[("highway", "primary")]), [true, true]);
        assert_eq!(open(&[("highway", "motorway")]), [true, false]);
        assert_eq!(
            open(&[("highway", "motorway"), ("oneway", "no")]),
            [true, true]
        );
        assert_eq!(
            open(&[("highway", "service"), ("oneway", "-1")]),
            [false, true]
        );
    }

    #[test]
    fn access() {
        let private = [("highway", "service"), ("access", "private")];
        let way_private = way(&private, CAR).unwrap();
        assert!(way_private.directions[0].local_access && !way_private.can_snap);
        assert!(way(&[("highway", "track"), ("access", "private")], CAR).is_none());
        assert!(way(&[("highway", "footway")], CAR).is_none());
        assert!(way(&[("highway", "primary"), ("access", "no")], CAR).is_none());
    }

    #[test]
    fn signs_only_slow_down_traffic_in_indonesia() {
        let speed = |limit, rules| {
            let tags = [("highway", "trunk"), ("maxspeed", limit)];
            way(&tags, rules).unwrap().directions[0].speed
        };
        assert_eq!(speed("80", CAR), 64.);
        assert_eq!(speed("80", INDONESIAN_CAR), 45.);
        assert_eq!(speed("30", INDONESIAN_CAR), 30.);
    }

    #[test]
    fn nodes() {
        assert!(node(&[("barrier", "bollard")], Vehicle::Car).is_barrier);
        assert!(!node(&[("barrier", "bollard"), ("access", "yes")], Vehicle::Car).is_barrier);
        let gate = node(&[("barrier", "gate")], Vehicle::Car);
        assert!(!gate.is_barrier && gate.delays[0].time == 600);
        let stop = node(
            &[("highway", "stop"), ("direction", "backward")],
            Vehicle::Car,
        );
        assert!(!stop.delays[0].applies_to(0) && stop.delays[0].applies_to(1));
    }

    #[test]
    fn main_roads_with_one_lane_are_not_narrow_in_indonesia() {
        let rate = |highway, rules| {
            let tags = [("highway", highway), ("lanes", "1")];
            way(&tags, rules).unwrap().directions[0].rate
        };
        assert_eq!(rate("trunk", CAR), 0.5);
        assert_eq!(rate("trunk", INDONESIAN_CAR), 1.);
        assert_eq!(rate("residential", INDONESIAN_CAR), 0.5);
    }

    #[test]
    fn motorcycles_stay_off_toll_roads_in_indonesia() {
        let toll = [("highway", "motorway"), ("motor_vehicle", "yes")];
        assert!(way(&toll, INDONESIAN_CAR).is_some());
        assert!(way(&toll, MOTORCYCLE).is_none());
        assert!(way(&[("highway", "motorway_link")], MOTORCYCLE).is_none());
        assert!(way(&[("highway", "trunk"), ("toll", "yes")], MOTORCYCLE).is_none());
        let with_lane = [("highway", "motorway"), ("motorcycle", "designated")];
        assert!(way(&with_lane, MOTORCYCLE).is_some());
        let elsewhere = Rules {
            speeds: Speeds::Osrm,
            ..MOTORCYCLE
        };
        assert!(way(&toll, elsewhere).is_some());
    }

    #[test]
    fn motorcycles_have_tags_of_their_own() {
        let alley = [
            ("highway", "living_street"),
            ("motorcar", "no"),
            ("width", "1.5"),
        ];
        assert!(way(&alley, INDONESIAN_CAR).is_none());
        assert_eq!(way(&alley, MOTORCYCLE).unwrap().directions[0].rate, 1.);
        let no_motorcycles = [("highway", "residential"), ("motorcycle", "no")];
        assert!(way(&no_motorcycles, INDONESIAN_CAR).is_some());
        assert!(way(&no_motorcycles, MOTORCYCLE).is_none());
        let against = [
            ("highway", "residential"),
            ("oneway", "yes"),
            ("oneway:motorcycle", "no"),
        ];
        assert!(way(&against, MOTORCYCLE).unwrap().directions[1].open);
        let path = [("highway", "path"), ("motorcycle", "yes")];
        assert!(way(&path, MOTORCYCLE).is_some() && way(&path, INDONESIAN_CAR).is_none());
        assert!(way(&[("highway", "path")], MOTORCYCLE).is_none());
        assert!(!node(&[("barrier", "bollard")], Vehicle::Motorcycle).is_barrier);
        let closed = [("barrier", "gate"), ("motorcycle", "no")];
        assert!(node(&closed, Vehicle::Motorcycle).is_barrier);
    }
}
