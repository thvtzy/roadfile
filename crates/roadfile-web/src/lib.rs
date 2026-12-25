//! The road file reader for browsers.
//!
//! A deliberately small interface without generated glue code: bytes go in through a buffer,
//! answers come out as JSON. `web/roadfile.js` is the other half.

use roadfile::{BadFile, Detail, Outcome, Road, Route};
use std::fmt::Write;

#[derive(Default)]
struct State {
    road: Option<Road>,
    /// Bytes on their way in, or the answer on its way out.
    buffer: Vec<u8>,
    /// Lengths of the ranges that were asked for last.
    expected: Vec<usize>,
}

// WebAssembly in a browser tab runs one call at a time on one thread.
static mut STATE: Option<State> = None;

#[allow(static_mut_refs)]
fn state() -> &'static mut State {
    // SAFETY: there is a single thread, and no call into this module is ever nested.
    unsafe { STATE.get_or_insert_with(State::default) }
}

/// Makes room for incoming bytes and returns where to put them.
#[no_mangle]
pub extern "C" fn buffer(length: usize) -> *mut u8 {
    let buffer = &mut state().buffer;
    buffer.clear();
    buffer.resize(length, 0);
    buffer.as_mut_ptr()
}

/// Where the answer is. Valid until the next call.
#[no_mangle]
pub extern "C" fn answer() -> *const u8 {
    state().buffer.as_ptr()
}

/// Opens a road file from its first bytes, which are in the buffer. Returns the length of the
/// answer: `{"bounds":[south,west,north,east]}`, `{"header":bytes}` if more bytes are needed,
/// or `{"error":"..."}`.
#[no_mangle]
pub extern "C" fn open_file() -> usize {
    let state = state();
    let text = match Road::open(&state.buffer) {
        Ok(road) => {
            let [south, west, north, east] = road.bounds();
            state.road = Some(road);
            format!("{{\"bounds\":[{south},{west},{north},{east}]}}")
        }
        Err(BadFile::HeaderNeeds(bytes)) => format!("{{\"header\":{bytes}}}"),
        Err(error) => format!("{{\"error\":\"{error}\"}}"),
    };
    reply(state, text)
}

/// Hands over the ranges that were asked for, one after the other in the buffer.
/// Returns 1 if they fit.
#[no_mangle]
pub extern "C" fn supply() -> usize {
    let state = state();
    if state.expected.iter().sum::<usize>() != state.buffer.len() {
        return 0;
    }
    let mut rest = state.buffer.as_slice();
    let mut parts: Vec<&[u8]> = vec![];
    for length in &state.expected {
        let (part, after) = rest.split_at(*length);
        parts.push(part);
        rest = after;
    }
    let road = state.road.as_mut();
    road.is_some_and(|road| road.supply(&parts).is_ok()) as usize
}

/// Asks for a route. Returns the length of the answer.
#[no_mangle]
pub extern "C" fn route(
    from_lon: f64,
    from_lat: f64,
    to_lon: f64,
    to_lat: f64,
    full: usize,
) -> usize {
    let state = state();
    let Some(road) = state.road.as_mut() else {
        return reply(state, "{\"error\":\"no road file is open\"}".into());
    };
    let detail = if full == 1 {
        Detail::Full
    } else {
        Detail::Line
    };
    let mut out = String::new();
    match road.route((from_lon, from_lat), (to_lon, to_lat), detail) {
        Outcome::Need { ranges, so_far } => {
            state.expected = ranges.iter().map(|r| r.1 as usize).collect();
            out += "{\"need\":[";
            for (i, (start, length)) in ranges.iter().enumerate() {
                let comma = if i > 0 { "," } else { "" };
                write!(out, "{comma}[{start},{length}]").unwrap();
            }
            out += "]";
            if let Some(route) = so_far {
                out += ",\"route\":";
                write_route(&mut out, &route);
            }
            out += "}";
        }
        Outcome::Found(route) => {
            out += "{\"route\":";
            write_route(&mut out, &route);
            out += "}";
        }
        Outcome::NoRoadNear(end) => write!(out, "{{\"noRoadNear\":{end}}}").unwrap(),
        Outcome::NoRoute => out += "{\"noRoute\":true}",
    }
    reply(state, out)
}

fn reply(state: &mut State, text: String) -> usize {
    state.buffer = text.into_bytes();
    state.buffer.len()
}

fn write_route(out: &mut String, route: &Route) {
    write!(
        out,
        "{{\"seconds\":{:.1},\"metres\":{:.1},\"ends\":[",
        route.seconds, route.metres
    )
    .unwrap();
    for (i, end) in route.ends.iter().enumerate() {
        let comma = if i > 0 { "," } else { "" };
        let (lon, lat) = end.point;
        write!(
            out,
            "{comma}{{\"point\":[{lon:.6},{lat:.6}],\"metres\":{:.1},\"isolated\":{}}}",
            end.metres, end.isolated
        )
        .unwrap();
    }
    // Steps from point to point are much shorter to write than coordinates.
    out.push_str("],\"line\":[");
    let mut last = (0, 0);
    for (i, point) in route.line.iter().enumerate() {
        let comma = if i > 0 { "," } else { "" };
        write!(out, "{comma}{},{}", point.0 - last.0, point.1 - last.1).unwrap();
        last = *point;
    }
    out.push_str("],\"legs\":[");
    for (i, leg) in route.legs.iter().enumerate() {
        let comma = if i > 0 { "," } else { "" };
        write!(
            out,
            "{comma}{{\"turn\":\"{}\",\"roundabout\":{},\"ramp\":{},\"name\":",
            leg.turn.as_str(),
            leg.roundabout,
            leg.ramp
        )
        .unwrap();
        write_text(out, &leg.name);
        out.push_str(",\"number\":");
        write_text(out, &leg.number);
        write!(
            out,
            ",\"metres\":{:.1},\"seconds\":{:.1},\"start\":{}}}",
            leg.metres, leg.seconds, leg.start
        )
        .unwrap();
    }
    out.push_str("]}");
}

/// Street names come from the map and may hold anything.
fn write_text(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => write!(out, "\\u{:04x}", c as u32).unwrap(),
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_cannot_break_the_answer() {
        let mut out = String::new();
        write_text(&mut out, "a\"b\\c\n\u{1}é");
        assert_eq!(out, "\"a\\\"b\\\\c\\u000a\\u0001é\"");
    }
}
