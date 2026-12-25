//! Turns the streets of a route into directions a person can follow.
//!
//! The aim is one instruction for every decision the driver has to make, and none where the
//! road simply goes on under another name.

use crate::blocks::{Fork, Hints};
use crate::fmt::{metres, P};

/// How far before and after a junction to look when judging a turn, in metres.
const LOOK: f64 = 15.0;
/// Closer than that, a turn at the junction differs from a road that merely curves.
const LOOK_CLOSE: f64 = 10.0;
/// Points are rounded to about a metre, so anything shorter says little about direction.
const SHORTEST_LOOK: f64 = 5.0;
/// Below this many degrees a road goes straight on.
const STRAIGHT: f64 = 20.0;
/// Below this it bends, but nobody would call it a turn.
const CALM: f64 = 45.0;
/// From here on it is a turn, even if the street name stays the same.
const CLEAR: f64 = 50.0;
/// The same for roads without a name, where nothing tells whether it is still the same road.
const CLEAR_UNNAMED: f64 = 30.0;
/// The same where another road leaves in nearly the same direction, so that it is easy to go
/// wrong.
const CLEAR_AT_FORK: f64 = 25.0;
/// Unnamed connections shorter than this belong to the junction, in metres.
const TINY: f64 = 40.0;
/// A new name that lasts less than this is not worth mentioning, in metres.
const BRIEF: f64 = 300.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Turn {
    Start,
    Straight,
    KeepRight,
    SlightRight,
    Right,
    SharpRight,
    UTurn,
    SharpLeft,
    Left,
    SlightLeft,
    KeepLeft,
}

impl Turn {
    /// From degrees between -180 and 180, where positive is to the right.
    pub fn from_angle(angle: f64) -> Turn {
        let right = angle >= 0.0;
        match angle.abs() {
            a if a < STRAIGHT => Turn::Straight,
            a if a < CALM => [Turn::SlightLeft, Turn::SlightRight][right as usize],
            a if a < 125.0 => [Turn::Left, Turn::Right][right as usize],
            a if a < 168.0 => [Turn::SharpLeft, Turn::SharpRight][right as usize],
            _ => Turn::UTurn,
        }
    }

    fn at_fork(angle: f64, fork: Fork) -> Turn {
        match fork {
            Fork::Left if angle < STRAIGHT && angle > -CALM => Turn::KeepLeft,
            Fork::Right if angle > -STRAIGHT && angle < CALM => Turn::KeepRight,
            _ => Turn::from_angle(angle),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Turn::Start => "start",
            Turn::Straight => "straight",
            Turn::KeepRight => "keep-right",
            Turn::SlightRight => "slight-right",
            Turn::Right => "right",
            Turn::SharpRight => "sharp-right",
            Turn::UTurn => "u-turn",
            Turn::SharpLeft => "sharp-left",
            Turn::Left => "left",
            Turn::SlightLeft => "slight-left",
            Turn::KeepLeft => "keep-left",
        }
    }
}

/// One instruction: turn, then follow this road.
#[derive(Clone, Debug, PartialEq)]
pub struct Leg {
    pub turn: Turn,
    /// The turn happens at a roundabout, and gives the overall change of direction.
    pub roundabout: bool,
    /// It starts with a ramp or another connecting road.
    pub ramp: bool,
    /// Empty when the map has no name.
    pub name: String,
    /// Road numbers, such as "A 3;IP 1". Empty when there are none.
    pub number: String,
    pub metres: f64,
    /// Time on the road itself, without waiting at junctions.
    pub seconds: f64,
    /// Where on the route's detailed line this leg starts.
    pub start: usize,
}

/// One street, or a part of it, as it is driven.
pub struct Piece<'a> {
    /// Name and road numbers, separated by a tab if there are numbers.
    pub label: &'a str,
    pub metres: f64,
    pub seconds: f64,
    pub hints: Hints,
    pub fork: Fork,
    pub start: usize,
}

fn parts(label: &str) -> (&str, &str) {
    label.split_once('\t').unwrap_or((label, ""))
}

/// "A 3;IP 1" and "A 3" are the same road, and so are two streets of the same name.
fn same_road(a: &str, b: &str) -> bool {
    let ((name_a, numbers_a), (name_b, numbers_b)) = (parts(a), parts(b));
    let shared = numbers_a
        .split(';')
        .any(|x| !x.is_empty() && numbers_b.split(';').any(|y| x.trim() == y.trim()));
    a == b || shared || (!name_a.is_empty() && name_a == name_b)
}

/// Direction from one point to another in degrees, clockwise from north.
fn bearing(from: P, to: P) -> f64 {
    let shrink = (from.0 as f64 / 1e5).to_radians().cos();
    let east = (to.1 - from.1) as f64 * shrink;
    let north = (to.0 - from.0) as f64;
    east.atan2(north).to_degrees()
}

/// The point a number of metres away from `at`, along the line.
fn look(line: &[P], at: usize, ahead: bool, distance: f64) -> P {
    let mut left = distance;
    let mut i = at;
    loop {
        let next = if ahead { i + 1 } else { i.wrapping_sub(1) };
        let Some(&to) = line.get(next) else {
            return line[i];
        };
        let step = metres(line[i], to);
        if step >= left {
            let share = left / step;
            let between = |a: i32, b: i32| a + ((b - a) as f64 * share).round() as i32;
            return (between(line[i].0, to.0), between(line[i].1, to.1));
        }
        left -= step;
        i = next;
    }
}

/// Change of direction between arriving at one point of the line and leaving from another.
fn angle(line: &[P], arrive: usize, leave: usize) -> f64 {
    angle_within(line, arrive, leave, LOOK, LOOK)
}

fn angle_within(line: &[P], arrive: usize, leave: usize, back: f64, ahead: f64) -> f64 {
    let before = look(line, arrive, false, back);
    let after = look(line, leave, true, ahead);
    if before == line[arrive] || after == line[leave] {
        return 0.0;
    }
    let change = bearing(line[leave], after) - bearing(before, line[arrive]);
    (change + 540.0).rem_euclid(360.0) - 180.0
}

/// A leg that may still be joined with its neighbours.
struct Draft<'a> {
    angle: f64,
    /// It has to be mentioned even if the road keeps its name.
    turns: bool,
    fork: Fork,
    link: bool,
    roundabout: bool,
    /// The label that covers the longest part so far, and how long that is.
    label: &'a str,
    label_metres: f64,
    /// The label at the very end, to compare with what follows.
    last_label: &'a str,
    metres: f64,
    seconds: f64,
    start: usize,
}

impl<'a> Draft<'a> {
    fn unnamed(&self) -> bool {
        self.label.is_empty()
    }
    fn is_calm(&self) -> bool {
        self.angle.abs() < CALM
    }
    fn goes_straight_on(&self) -> bool {
        self.angle.abs() < STRAIGHT && self.fork == Fork::None && !self.roundabout && !self.link
    }
    fn lengthen(&mut self, metres: f64, seconds: f64) {
        self.metres += metres;
        self.seconds += seconds;
    }
}

pub fn directions(line: &[P], pieces: &[Piece]) -> Vec<Leg> {
    let mut drafts = group(line, pieces);
    join_roundabouts(line, &mut drafts);
    tidy(line, &mut drafts);
    let to_leg = |(i, draft): (usize, Draft)| {
        let (name, number) = parts(draft.label);
        Leg {
            turn: match (i, draft.roundabout) {
                (0, _) => Turn::Start,
                (_, true) => Turn::from_angle(draft.angle),
                _ => Turn::at_fork(draft.angle, draft.fork),
            },
            roundabout: draft.roundabout && i > 0,
            ramp: draft.link && i > 0,
            name: name.to_string(),
            number: number.to_string(),
            metres: draft.metres,
            seconds: draft.seconds,
            start: draft.start,
        }
    };
    drafts.into_iter().enumerate().map(to_leg).collect()
}

/// Joins streets while they are obviously the same road.
fn group<'a>(line: &[P], pieces: &[Piece<'a>]) -> Vec<Draft<'a>> {
    let mut drafts: Vec<Draft> = vec![];
    for piece in pieces {
        let roundabout = piece.hints.is_roundabout();
        let link = piece.hints.is_link();
        let mut bend = 0.0;
        let mut turns = false;
        if let Some(draft) = drafts.last_mut() {
            let ramp_splits = link && piece.fork != Fork::None;
            let limit = if piece.fork != Fork::None {
                CLEAR_AT_FORK
            } else if piece.label.is_empty() {
                CLEAR_UNNAMED
            } else {
                CLEAR
            };
            // Do not look past the turn before this one, or it would be counted twice.
            let bend_within = |distance: f64| {
                let back = distance.min(draft.metres.max(SHORTEST_LOOK));
                let ahead = distance.min(piece.metres.max(SHORTEST_LOOK));
                angle_within(line, piece.start, piece.start, back, ahead)
            };
            bend = bend_within(LOOK);
            turns = bend_within(LOOK_CLOSE).abs() >= limit;
            let goes_on = !turns && same_road(draft.last_label, piece.label) && !ramp_splits;
            if draft.roundabout == roundabout && (roundabout || goes_on) {
                draft.lengthen(piece.metres, piece.seconds);
                draft.last_label = piece.label;
                if piece.metres > draft.label_metres {
                    draft.label = piece.label;
                    draft.label_metres = piece.metres;
                }
                continue;
            }
        }
        drafts.push(Draft {
            angle: bend,
            turns,
            fork: piece.fork,
            link,
            roundabout,
            label: piece.label,
            label_metres: piece.metres,
            last_label: piece.label,
            metres: piece.metres,
            seconds: piece.seconds,
            start: piece.start,
        });
    }
    drafts
}

/// "Enter the roundabout" and "leave it onto X" become one instruction.
fn join_roundabouts(line: &[P], drafts: &mut Vec<Draft>) {
    let mut i = 0;
    while i + 1 < drafts.len() {
        if drafts[i].roundabout {
            let circle = drafts.remove(i);
            let exit = &mut drafts[i];
            exit.angle = angle(line, circle.start, exit.start);
            exit.fork = Fork::None;
            exit.roundabout = true;
            exit.start = circle.start;
            exit.lengthen(circle.metres, circle.seconds);
        }
        i += 1;
    }
}

/// Removes instructions that do not help. The first leg always stays.
fn tidy(line: &[P], drafts: &mut Vec<Draft>) {
    let mut i = 1;
    while i < drafts.len() {
        if i + 1 < drafts.len() && !drafts[i + 1].roundabout {
            let (leg, next) = (&drafts[i], &drafts[i + 1]);
            let zigzag = leg.angle.abs() >= CLEAR
                && next.angle.abs() >= CLEAR
                && (leg.angle > 0.0) != (next.angle > 0.0);
            // A few metres between two carriageways: judge the junction as a whole.
            let crossing = leg.unnamed() && leg.metres < TINY && !leg.roundabout && !zigzag;
            // A ramp that ends on another road: name that road right away.
            let connects = leg.link
                && leg.unnamed()
                && next.is_calm()
                && !(next.link && next.unnamed() && next.fork != Fork::None);
            if crossing || connects {
                let first = drafts.remove(i);
                let leg = &mut drafts[i];
                if crossing {
                    leg.angle = angle(line, first.start, leg.start);
                    leg.turns = leg.angle.abs() >= CLEAR;
                    if leg.fork == Fork::None {
                        leg.fork = first.fork;
                    }
                } else {
                    leg.angle = first.angle;
                    leg.turns = first.turns;
                    leg.fork = first.fork;
                    leg.roundabout = first.roundabout;
                }
                leg.link |= first.link;
                leg.start = first.start;
                leg.lengthen(first.metres, first.seconds);
                continue;
            }
        }
        let (before, leg) = (&drafts[i - 1], &drafts[i]);
        let resumes = same_road(before.last_label, leg.label)
            && !leg.unnamed()
            && !leg.roundabout
            && !leg.turns
            && !(leg.link && leg.fork != Fork::None);
        let fades = leg.goes_straight_on() && (leg.unnamed() || leg.metres < BRIEF);
        if resumes || fades {
            let gone = drafts.remove(i);
            let before = &mut drafts[i - 1];
            before.lengthen(gone.metres, gone.seconds);
            if resumes {
                before.last_label = gone.last_label;
            }
            continue;
        }
        i += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(label: &str, metres: f64, start: usize) -> Piece<'_> {
        Piece {
            label,
            metres,
            seconds: metres / 10.0,
            hints: Hints::default(),
            fork: Fork::None,
            start,
        }
    }
    fn circle(metres: f64, start: usize) -> Piece<'static> {
        Piece {
            hints: Hints::ROUNDABOUT,
            ..piece("", metres, start)
        }
    }
    fn ramp(label: &str, metres: f64, start: usize, fork: Fork) -> Piece<'_> {
        Piece {
            hints: Hints::LINK,
            fork,
            ..piece(label, metres, start)
        }
    }
    fn turns(legs: &[Leg]) -> Vec<Turn> {
        legs.iter().map(|l| l.turn).collect()
    }
    /// Due north, with a point every 1000 units (about 1.1 km).
    const NORTH: [P; 6] = [
        (0, 0),
        (1000, 0),
        (2000, 0),
        (3000, 0),
        (4000, 0),
        (5000, 0),
    ];

    #[test]
    fn turns_are_named_from_the_drivers_view() {
        for (east, turn) in [(100, Turn::Right), (-100, Turn::Left)] {
            let line = [(0, 0), (100, 0), (100, east)];
            let legs = directions(&line, &[piece("A", 111.0, 0), piece("B", 111.0, 1)]);
            assert_eq!(turns(&legs), [Turn::Start, turn]);
        }
    }

    #[test]
    fn a_street_that_goes_on_is_one_leg_but_a_clear_turn_is_not_hidden() {
        let line = [(0, 0), (100, 0), (200, 0), (200, 100)];
        let pieces = [0, 1, 2].map(|i| piece("A\tN 1", 111.0, i));
        let legs = directions(&line, &pieces);
        assert_eq!(turns(&legs), [Turn::Start, Turn::Right]);
        assert_eq!(legs[0].metres, 222.0);
        assert_eq!((&*legs[0].name, &*legs[0].number), ("A", "N 1"));
    }

    #[test]
    fn a_roundabout_is_one_instruction_with_the_overall_direction() {
        // Arrive going north, go round, leave going west.
        let line = [
            (0, 0),
            (100, 0),
            (110, 10),
            (120, 0),
            (110, -10),
            (110, -110),
        ];
        let pieces = [
            piece("A", 111.0, 0),
            circle(15.0, 1),
            circle(30.0, 2),
            piece("B", 111.0, 4),
        ];
        let legs = directions(&line, &pieces);
        assert_eq!(turns(&legs), [Turn::Start, Turn::Left]);
        assert!(legs[1].roundabout);
        assert_eq!((legs[1].metres, legs[1].start), (156.0, 1));
    }

    #[test]
    fn crossing_a_divided_road_is_one_turn() {
        let line = [(0, 0), (100, 0), (100, -20), (0, -20)];
        let pieces = [
            piece("A", 111.0, 0),
            piece("", 22.0, 1),
            piece("A", 111.0, 2),
        ];
        assert_eq!(
            turns(&directions(&line, &pieces)),
            [Turn::Start, Turn::UTurn]
        );
    }

    #[test]
    fn right_and_left_again_stays_two_turns() {
        let line = [(0, 0), (100, 0), (100, 30), (200, 30)];
        let pieces = [
            piece("A", 111.0, 0),
            piece("", 33.0, 1),
            piece("B", 111.0, 2),
        ];
        assert_eq!(
            turns(&directions(&line, &pieces)),
            [Turn::Start, Turn::Right, Turn::Left]
        );
    }

    #[test]
    fn names_that_change_on_the_way_are_not_instructions() {
        let pieces = [
            piece("A\tA 3;IP 1", 1100.0, 0),
            piece("Bridge\tA 3", 1100.0, 1),
            piece("", 1100.0, 2),
            piece("C", 200.0, 3),
            piece("D", 900.0, 4),
        ];
        let legs = directions(&NORTH, &pieces);
        assert_eq!(turns(&legs), [Turn::Start, Turn::Straight]);
        assert_eq!((legs[0].metres, &*legs[1].name), (3500.0, "D"));
    }

    #[test]
    fn a_ramp_names_the_road_it_leads_to() {
        let pieces = [
            piece("\tA 1", 1100.0, 0),
            ramp("", 1100.0, 1, Fork::Right),
            piece("\tA 10", 1100.0, 2),
        ];
        let legs = directions(&NORTH, &pieces);
        assert_eq!(turns(&legs), [Turn::Start, Turn::KeepRight]);
        assert!(legs[1].ramp);
        assert_eq!((legs[1].metres, &*legs[1].number), (2200.0, "A 10"));
    }

    #[test]
    fn a_ramp_that_splits_needs_two_instructions() {
        let pieces = [
            piece("\tA 1", 1100.0, 0),
            ramp("", 500.0, 1, Fork::Right),
            ramp("", 600.0, 2, Fork::Left),
            piece("\tA 10", 1100.0, 3),
        ];
        let legs = directions(&NORTH, &pieces);
        assert_eq!(turns(&legs), [Turn::Start, Turn::KeepRight, Turn::KeepLeft]);
        assert_eq!((&*legs[1].number, &*legs[2].number), ("", "A 10"));
    }

    #[test]
    fn passing_an_exit_is_not_an_instruction() {
        let stay = Piece {
            fork: Fork::Left,
            ..piece("\tA 1", 1100.0, 1)
        };
        let legs = directions(&NORTH, &[piece("\tA 1", 1100.0, 0), stay]);
        assert_eq!(legs.len(), 1);
    }

    #[test]
    fn two_turns_close_together_do_not_add_up() {
        // Right, and after 9 m slightly left.
        let line = [(0, 0), (100, 0), (100, 8), (150, 95)];
        let pieces = [
            piece("A", 111.0, 0),
            piece("B", 9.0, 1),
            piece("C", 78.0, 2),
        ];
        assert_eq!(
            turns(&directions(&line, &pieces)),
            [Turn::Start, Turn::Right, Turn::SlightLeft]
        );
    }

    #[test]
    fn angles_wrap_around_south() {
        // Driving south, with a slight bend across the 180 degree line.
        let line = [(200, 0), (100, 2), (0, 0)];
        assert!(angle(&line, 1, 1).abs() < 5.0);
    }
}
