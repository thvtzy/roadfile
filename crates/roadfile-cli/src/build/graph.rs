//! The road network as a graph.
//!
//! A *street* is a piece of road between two junctions. An *arc* is one direction of a street:
//! `street * 2` follows its line and `street * 2 + 1` goes against it, so `arc ^ 1` is the way
//! back.
//!
//! A *state* is where a driver can be: at a junction, or at a copy of a junction. Copies are for
//! drivers who arrive by an arc after which not every exit is allowed.

use roadfile::fmt::{dp, metres, P};

/// Stands for "there is none" in lists of numbers.
pub const NONE: u32 = u32::MAX;
/// Extra cost of entering a road that is for local access only, as in OSRM. Not extra time.
pub const LOCAL_ACCESS_COST: u32 = 32_766;

/// Streets are drawn with at most this error, in metres.
const DRAWING_TOLERANCE: f64 = 1.;
/// How far ahead to look for the direction in which a street leaves a junction, in metres.
/// Turn costs need the angle at the junction itself, and forks what a driver sees.
const TURN_LOOK_AHEAD: f64 = 10.;
const FORK_LOOK_AHEAD: f64 = 40.;
/// Two exits whose directions differ by fewer degrees form a fork.
const FORK_ANGLE: f64 = 45.;

/// Times and costs are in tenths of a second. Pairs hold one value per direction.
pub struct Street {
    /// Junctions at the start and at the end of the line.
    pub ends: [u32; 2],
    pub name: u32,
    /// Position in the list of OSM ways.
    pub way: u32,
    /// Where the line is in [`Graph::points`].
    pub first_point: u32,
    pub end_point: u32,
    pub metres: f32,
    pub time: [u32; 2],
    pub cost: [u32; 2],
    pub open: [bool; 2],
    pub local_access: [bool; 2],
    /// In km/h.
    pub speed: [f32; 2],
    pub roundabout: bool,
    /// A connection between roads, such as a motorway ramp.
    pub link_road: bool,
    /// Whether trips can start and end here.
    pub can_snap: bool,
}

/// A copy of a junction. See the start of this file.
pub struct Copy {
    junction: u32,
    exits: Vec<u32>,
    /// The driver already is on a local-access road, and so does not pay for entering one.
    is_inside: bool,
}

#[derive(Default)]
pub struct Graph {
    pub streets: Vec<Street>,
    /// The lines of all streets, one after the other.
    pub points: Vec<P>,
    pub names: Vec<String>,
    /// Positions of the junctions.
    pub junctions: Vec<P>,
    /// Their states come after those of the junctions.
    pub copies: Vec<Copy>,
    /// The copy that each arc leads to, or NONE.
    copy_after: Vec<u32>,
    /// The arcs that leave junction j are
    /// `leaving_arcs[first_leaving[j]..first_leaving[j + 1]]`.
    first_leaving: Vec<u32>,
    leaving_arcs: Vec<u32>,
    /// Direction in degrees in which each arc leaves its tail.
    headings: Vec<f32>,
    /// The cost of a turn is shared between the arc before it and the arc after it, because the
    /// hierarchy only knows costs of arcs. These are the shares of each arc for the turns at its
    /// head and at its tail.
    pub leaving_cost: Vec<f32>,
    pub entering_cost: Vec<f32>,
    /// Waiting time at the head of each arc, for example at a traffic light.
    pub arrival_delay: Vec<f32>,
    /// Arcs that lead from the public network into a local-access road.
    pub enters_local_access: Vec<bool>,
    pub with_turn_costs: bool,
    /// Traffic keeps to the left, as in Indonesia, Japan or the United Kingdom.
    keep_left: bool,
}

impl Graph {
    /// A graph without streets.
    pub fn new(keep_left: bool, with_turn_costs: bool) -> Graph {
        Graph {
            keep_left,
            with_turn_costs,
            ..Graph::default()
        }
    }

    /// Fills in everything that is stored per arc, once all streets are known.
    pub fn index_arcs(&mut self) {
        let arc_count = self.streets.len() * 2;
        let mut first = vec![0u32; self.junctions.len() + 1];
        for arc in 0..arc_count as u32 {
            first[self.tail(arc) as usize + 1] += 1
        }
        for i in 0..self.junctions.len() {
            first[i + 1] += first[i]
        }
        let mut next = first.clone();
        self.leaving_arcs = vec![0; arc_count];
        for arc in 0..arc_count as u32 {
            let slot = &mut next[self.tail(arc) as usize];
            self.leaving_arcs[*slot as usize] = arc;
            *slot += 1
        }
        self.first_leaving = first;
        self.headings = (0..arc_count as u32)
            .map(|arc| self.heading(arc, TURN_LOOK_AHEAD) as f32)
            .collect();
        self.copy_after = vec![NONE; arc_count];
        self.leaving_cost = vec![0.; arc_count];
        self.entering_cost = vec![0.; arc_count];
        self.arrival_delay = vec![0.; arc_count];
        self.enters_local_access = vec![false; arc_count]
    }

    pub fn arcs(&self) -> std::ops::Range<u32> {
        0..self.streets.len() as u32 * 2
    }

    pub fn street(&self, arc: u32) -> &Street {
        &self.streets[(arc >> 1) as usize]
    }

    pub fn tail(&self, arc: u32) -> u32 {
        self.street(arc).ends[(arc & 1) as usize]
    }

    pub fn head(&self, arc: u32) -> u32 {
        self.tail(arc ^ 1)
    }

    pub fn is_open(&self, arc: u32) -> bool {
        self.street(arc).open[(arc & 1) as usize]
    }

    pub fn is_local_access(&self, arc: u32) -> bool {
        self.street(arc).local_access[(arc & 1) as usize]
    }

    pub fn speed(&self, arc: u32) -> f32 {
        self.street(arc).speed[(arc & 1) as usize]
    }

    pub fn time(&self, arc: u32) -> u32 {
        self.street(arc).time[(arc & 1) as usize]
    }

    /// All arcs that leave a junction, also closed ones.
    pub fn leaving(&self, junction: u32) -> &[u32] {
        let first = self.first_leaving[junction as usize] as usize;
        let end = self.first_leaving[junction as usize + 1] as usize;
        &self.leaving_arcs[first..end]
    }

    fn line(&self, street: u32) -> &[P] {
        let street = &self.streets[street as usize];
        &self.points[street.first_point as usize..street.end_point as usize]
    }

    /// The line without points that make no visible difference.
    pub fn drawn_line(&self, street: u32) -> Vec<P> {
        dp(self.line(street), DRAWING_TOLERANCE)
    }

    /// The road that an arc drives, simplified to this error in metres.
    pub fn line_along(&self, arc: u32, tolerance: f64) -> Vec<P> {
        let mut line = dp(self.line(arc >> 1), tolerance);
        if arc & 1 == 1 {
            line.reverse()
        }
        line
    }

    /// The point in the middle of a street's list of points.
    pub fn middle(&self, street: u32) -> P {
        let street = &self.streets[street as usize];
        self.points[((street.first_point + street.end_point) / 2) as usize]
    }

    /// The longest straight piece of a street.
    pub fn longest_piece(&self, street: u32) -> [P; 2] {
        let pieces = self.line(street).windows(2).map(|w| [w[0], w[1]]);
        pieces
            .max_by(|a, b| metres(a[0], a[1]).total_cmp(&metres(b[0], b[1])))
            .expect("a line has at least two points")
    }

    pub fn state_count(&self) -> usize {
        self.junctions.len() + self.copies.len()
    }

    fn copy(&self, state: u32) -> Option<&Copy> {
        let i = (state as usize).checked_sub(self.junctions.len())?;
        Some(&self.copies[i])
    }

    pub fn junction_of(&self, state: u32) -> u32 {
        self.copy(state).map_or(state, |copy| copy.junction)
    }

    pub fn position(&self, state: u32) -> P {
        self.junctions[self.junction_of(state) as usize]
    }

    pub fn has_copy_after(&self, arc: u32) -> bool {
        self.copy_after[arc as usize] != NONE
    }

    /// The state of a driver who has driven along an arc.
    pub fn state_after(&self, arc: u32) -> u32 {
        match self.copy_after[arc as usize] {
            NONE => self.head(arc),
            copy => copy,
        }
    }

    /// The arcs that a driver in this state may take.
    pub fn exits(&self, state: u32) -> impl Iterator<Item = u32> + '_ {
        let arcs = match self.copy(state) {
            Some(copy) => &copy.exits,
            None => self.leaving(state),
        };
        arcs.iter().copied().filter(|&arc| self.is_open(arc))
    }

    /// Makes a copy of the junction at the head of an arc, for those who arrive by that arc.
    pub fn add_copy(&mut self, arrival: u32, exits: Vec<u32>) {
        self.copy_after[arrival as usize] = self.state_count() as u32;
        self.copies.push(Copy {
            junction: self.head(arrival),
            exits,
            is_inside: self.is_local_access(arrival),
        })
    }

    /// The extra cost for a driver in this state who takes an arc into a local-access road.
    pub fn entry_cost(&self, state: u32, arc: u32) -> u32 {
        let is_inside = self.copy(state).is_some_and(|copy| copy.is_inside);
        if self.enters_local_access[arc as usize] && !is_inside {
            LOCAL_ACCESS_COST
        } else {
            0
        }
    }

    /// What the hierarchy pays when a driver in this state takes an arc: the cost of the street
    /// and its shares of the turns at both ends.
    pub fn cost(&self, state: u32, arc: u32) -> u32 {
        let own = self.street(arc).cost[(arc & 1) as usize];
        let i = arc as usize;
        let with_turns = own as f32 + self.leaving_cost[i] + self.entering_cost[i];
        with_turns.round().max(1.) as u32 + self.entry_cost(state, arc)
    }

    /// Whether turning round is the only way to go on after an arc.
    pub fn is_dead_end(&self, arc: u32) -> bool {
        let mut exits = self.leaving(self.head(arc)).iter();
        !exits.any(|&exit| exit != arc ^ 1 && self.is_open(exit))
    }

    /// What turning from one arc into the next one costs, in tenths of a second. A port of
    /// `process_turn` in OSRM's car profile.
    pub fn turn_cost(&self, from: u32, to: u32) -> f32 {
        const SHARPEST: f32 = 7.5;
        const TURNING_ROUND: f32 = 20.;
        let turns_round = from ^ 1 == to;
        if !self.with_turn_costs {
            return if turns_round { TURNING_ROUND * 10. } else { 0. };
        }
        if self.leaving(self.head(from)).len() <= 2 && !turns_round {
            return 0.;
        }
        // Degrees from straight on. Left turns are negative.
        let mut angle = if turns_round {
            180.
        } else {
            self.headings[to as usize] - (self.headings[(from ^ 1) as usize] + 180.)
        };
        while angle > 180. {
            angle -= 360.
        }
        while angle <= -180. {
            angle += 360.
        }
        // Turns across oncoming traffic cost more: left turns where traffic keeps to the right.
        let bias = if self.keep_left { 1. / 1.075f32 } else { 1.075 };
        let mut seconds = if angle >= 0. {
            SHARPEST / (1. + (-((13. / bias) * angle / 180. - 6.5 * bias)).exp())
        } else {
            SHARPEST / (1. + (-((13. * bias) * -angle / 180. - 6.5 / bias)).exp())
        };
        let crosses_oncoming = if self.keep_left {
            angle > 0.
        } else {
            angle < 0.
        };
        let on_roundabout = self.street(from).roundabout || self.street(to).roundabout;
        if crosses_oncoming && !turns_round && !on_roundabout {
            seconds += 2. / (1. + (-(13. * angle.abs() / 180. - 3.25)).exp())
        }
        if turns_round {
            seconds += TURNING_ROUND
        }
        seconds * 10.
    }

    /// Direction in degrees in which an arc leaves its tail, judged some metres ahead.
    fn heading(&self, arc: u32, look_ahead: f64) -> f64 {
        let line = self.line(arc >> 1);
        let point = |i: usize| {
            if arc & 1 == 0 {
                line[i]
            } else {
                line[line.len() - 1 - i]
            }
        };
        let (mut driven, mut i) = (0., 0);
        while driven < look_ahead && i + 1 < line.len() {
            driven += metres(point(i), point(i + 1));
            i += 1
        }
        let (from, to) = (point(0), point(i));
        let shrink = (from.0 as f64 / 1e5).to_radians().cos();
        ((to.1 - from.1) as f64 * shrink)
            .atan2((to.0 - from.0) as f64)
            .to_degrees()
    }

    /// What directions need to know about a street: bit 0 roundabout, bit 1 link road, then two
    /// bits for each driving direction with the side of a fork that it takes.
    pub fn hints(&self, street: u32) -> u8 {
        let [along, back] = [street * 2, street * 2 + 1].map(|arc| {
            if self.is_open(arc) {
                self.fork_side(arc)
            } else {
                0
            }
        });
        let street = &self.streets[street as usize];
        street.roundabout as u8 | (street.link_road as u8) << 1 | along << 2 | back << 4
    }

    /// 0: no other exit goes nearly the same way. 1: this is the left one, 2: the right one,
    /// 3: there are others on both sides.
    fn fork_side(&self, arc: u32) -> u8 {
        let here = self.heading(arc, FORK_LOOK_AHEAD);
        let (mut left, mut right) = (false, false);
        for &other in self.leaving(self.tail(arc)) {
            if other == arc || !self.is_open(other) {
                continue;
            }
            let there = self.heading(other, FORK_LOOK_AHEAD);
            let angle = (there - here + 540.).rem_euclid(360.) - 180.;
            if angle.abs() < FORK_ANGLE {
                left |= angle < 0.;
                right |= angle >= 0.
            }
        }
        match (left, right) {
            (false, false) => 0,
            (false, true) => 1,
            (true, false) => 2,
            (true, true) => 3,
        }
    }
}
