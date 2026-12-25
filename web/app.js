import * as maplibre from "./vendor/maplibre-gl.mjs";
import { example, region, regions } from "./regions.js";
import { NoRoute, RoadFile } from "./roadfile.js";
import { language, parts, say as fillIn, strings } from "./strings.js";

const MAPS = "https://tiles.openfreemap.org/styles/";
const EMPTY = { type: "FeatureCollection", features: [] };

const $ = (id) => document.getElementById(id);
const dark = matchMedia("(prefers-color-scheme: dark)");
const calm = matchMedia("(prefers-reduced-motion: reduce)");
const narrow = matchMedia("(max-width: 720px)");

/** Start and end as [longitude, latitude], once chosen. */
const places = [null, null];
const pins = [pin("start", 0), pin("end", 1)];
let roads;
let route;
let current;
/** False while a background map style is being loaded. */
let styled = false;

/** The simplest map there is: a coloured background and nothing else. */
const plainMap = () => ({
  version: 8,
  sources: {},
  layers: [{ id: "ground", type: "background", paint: { "background-color": dark.matches ? "#151b21" : "#e9edf0" } }],
});

const map = new maplibre.Map({
  container: "map",
  style: MAPS + (dark.matches ? "dark" : "positron"),
  bounds: region.view,
  fitBoundsOptions: { padding: room() },
  attributionControl: { compact: true },
  dragRotate: false,
  pitchWithRotate: false,
  // A computer without the graphics features the map needs still gets routing.
  failIfMajorPerformanceCaveat: false,
});
try {
  // Drawing needs WebGL. Without it, MapLibre can stop before the map exists.
  if (!document.createElement("canvas").getContext("webgl2")) throw new Error("WebGL2 is not available");
} catch {
  map.setStyle(plainMap());
  styled = true;
}
map.touchZoomRotate.disableRotation();
map.addControl(new maplibre.NavigationControl({ showCompass: false }), "top-right");
map.on("click", (event) => choose([event.lngLat.lng, event.lngLat.lat]));
map.on("style.load", () => {
  styled = true;
  drawRoute();
});
map.on("error", ({ error }) => {
  // Routing does not need the background map, so carry on without it.
  if (!styled && String(error?.url).includes("/styles/")) {
    map.setStyle(plainMap());
  }
});
dark.addEventListener("change", () => {
  styled = false;
  map.setStyle(MAPS + (dark.matches ? "dark" : "positron"));
});

function pin(kind, index) {
  const element = document.createElement("div");
  element.className = `pin ${kind}`;
  const marker = new maplibre.Marker({ element, draggable: true });
  marker.on("dragend", () => {
    const { lng, lat } = marker.getLngLat();
    places[index] = [lng, lat];
    update({ keepView: true });
  });
  return marker;
}

// On a phone the panel lies over the map, so the map's own notes have to move up with it.
new ResizeObserver(() => {
  document.body.style.setProperty("--panel-height", `${$("panel").offsetHeight}px`);
}).observe($("panel"));

/** Space around a route that the panel does not cover. */
function room() {
  if (narrow.matches) return { top: 50, right: 30, bottom: Math.round(innerHeight * 0.52) + 50, left: 30 };
  return { top: 50, right: 60, bottom: 50, left: 372 + 16 + 50 };
}

function choose(place) {
  if (places[0] && places[1]) clear();
  places[places[0] ? 1 : 0] = place;
  update();
}

function clear() {
  places.fill(null);
  update();
}

function say(text, problem = false) {
  $("status").textContent = text;
  $("status").classList.toggle("problem", problem);
}

function show(state) {
  $("panel").dataset.state = state;
  $("intro").hidden = state === "route";
  $("result").hidden = state !== "route";
}

async function update({ keepView = false } = {}) {
  current?.abort();
  const mine = (current = new AbortController());
  places.forEach((place, i) => (place ? pins[i].setLngLat(place).addTo(map) : pins[i].remove()));
  const [from, to] = places;
  const short = (place) => place.map((x) => x.toFixed(5)).join(",");
  history.replaceState(null, "", from && to ? `#${short(from)};${short(to)}` : location.pathname + location.search);

  if (!from || !to) {
    route = undefined;
    drawRoute();
    show("choose");
    say(from ? strings.next : "");
    return;
  }
  say(strings.working);
  let framed = keepView;
  try {
    roads ??= await opened;
    const found = await roads.route(from, to, {
      signal: mine.signal,
      onLine(line) {
        if (mine.signal.aborted) return;
        route = line;
        drawRoute();
        fill(line);
        if (!framed) frame(line);
        framed = true;
      },
    });
    if (mine.signal.aborted) return;
    route = found;
    drawRoute();
    fill(found);
    if (!framed) frame(found);
    say(farFromRoad(found));
  } catch (error) {
    if (mine.signal.aborted) return;
    route = undefined;
    drawRoute();
    show("choose");
    say(problem(error), true);
    if (!(error instanceof NoRoute)) console.error(error);
  }
}

/** Tells people when the drive does not start or end where they clicked. */
function farFromRoad({ ends }) {
  return ends
    .map(({ metres: far, isolated }, i) => {
      const texts = isolated ? [strings.isolatedStart, strings.isolatedEnd] : [strings.farStart, strings.farEnd];
      return far > 300 ? fillIn(texts[i], { far: metres(far) }) : "";
    })
    .filter(Boolean)
    .join(" ");
}

function problem(error) {
  if (!(error instanceof NoRoute)) return fillIn(strings.failed, { why: error.message });
  if (error.end === 0) return strings.noRoadStart;
  if (error.end === 1) return strings.noRoadEnd;
  return strings.noRoute;
}

function drawRoute() {
  if (!styled) return;
  const data = route ? { type: "Feature", properties: {}, geometry: { type: "LineString", coordinates: route.coordinates } } : EMPTY;
  const source = map.getSource("route");
  if (source) return source.setData(data);
  map.addSource("route", { type: "geojson", data });
  // Above every road but below the labels that follow, so that place names stay readable.
  const layers = map.getStyle().layers;
  const lastRoad = layers.findLastIndex((layer) => layer.type !== "symbol");
  const labels = layers[lastRoad + 1]?.id;
  const layout = { "line-cap": "round", "line-join": "round" };
  const width = (extra) => ["interpolate", ["linear"], ["zoom"], 6, 3 + extra, 14, 7 + extra];
  map.addLayer({ id: "route-edge", type: "line", source: "route", layout, paint: { "line-color": dark.matches ? "#0a0f14" : "#ffffff", "line-width": width(3) } }, labels);
  map.addLayer({ id: "route-line", type: "line", source: "route", layout, paint: { "line-color": dark.matches ? "#6ab0ff" : "#1565d8", "line-width": width(0) } }, labels);
}

function frame({ coordinates }) {
  const bounds = new maplibre.LngLatBounds();
  for (const point of coordinates) bounds.extend(point);
  map.fitBounds(bounds, { padding: room(), maxZoom: 15, duration: calm.matches ? 0 : 600 });
}

const number = (value, digits) => value.toLocaleString(language, { minimumFractionDigits: digits, maximumFractionDigits: digits });
const metres = (m) => (m < 950 ? `${Math.max(10, Math.round(m / 10) * 10)} m` : `${number(m / 1000, m < 9950 ? 1 : 0)} km`);
const megabytes = (bytes) => `${number(bytes / 1e6, bytes < 1e7 ? 2 : 0)} MB`;

function duration(seconds) {
  const minutes = Math.max(1, Math.round(seconds / 60));
  const hours = Math.floor(minutes / 60);
  return fillIn(hours ? strings.hours : strings.minutes, { h: hours, m: minutes % 60 });
}

function fill(found) {
  show("route");
  $("time").textContent = duration(found.seconds);
  $("distance").textContent = metres(found.metres);
  const read = document.createElement("b");
  read.textContent = megabytes(found.bytes);
  $("proof").replaceChildren(...parts(strings.proof, { read, size: megabytes(roads.size) }));
  const rows = found.legs.map((leg, i) => row(leg, found.legs[i - 1], found));
  if (rows.length) rows.push(arrival(found));
  $("legs").replaceChildren(...rows);
  $("legs").scrollTop = 0;
}

const ANGLES = { "keep-right": 25, "keep-left": -25, "slight-right": 40, right: 90, "sharp-right": 140, "sharp-left": -140, left: -90, "slight-left": -40 };
/** At a roundabout only the overall direction matters. */
const BROADLY = { "slight-right": "straight", "slight-left": "straight", "sharp-right": "right", "sharp-left": "left" };
const lower = (text) => text[0].toLowerCase() + text.slice(1);

function turnText(leg, before) {
  if (leg.roundabout) return fillIn(strings.roundabout, { turn: lower(strings.turns[BROADLY[leg.turn] ?? leg.turn]) });
  const onRamp = before.ramp && !before.name && !before.number;
  if (leg.ramp && !onRamp) {
    const side = /^(keep|slight)-(left|right)$/.exec(leg.turn)?.[2];
    if (side) return side === "left" ? strings.rampLeft : strings.rampRight;
    if (leg.turn === "straight") return strings.ramp;
  }
  return strings.turns[leg.turn];
}

/** The road as it is written on signs: numbers first, then the name. */
function roadName({ name, number }) {
  const road = document.createElement("span");
  for (const one of number.split(";").filter(Boolean).slice(0, 2)) {
    const badge = document.createElement("span");
    badge.className = /^A ?\d/.test(one.trim()) ? "number motorway" : "number";
    badge.textContent = one.trim();
    road.append(badge, " ");
  }
  road.append(name);
  return road;
}

function instruction(leg, before) {
  const road = (leg.name || leg.number) && roadName(leg);
  if (leg.turn === "start") return road ? parts(strings.startOn, { road }) : [strings.start];
  if (leg.turn === "straight" && !leg.roundabout && !leg.ramp) return road ? parts(strings.continueOn, { road }) : [strings.continue];
  const turn = turnText(leg, before);
  if (!road) return [turn];
  const same = leg.name === before.name && leg.number === before.number;
  return parts(same ? strings.stay : strings.onto, { turn, road });
}

function row(leg, before, found) {
  const words = document.createElement("span");
  words.append(...instruction(leg, before));
  return entry(arrow(leg), words, metres(leg.metres), found.coordinates[leg.start]);
}

function arrival(found) {
  const words = document.createElement("span");
  words.textContent = strings.arrive;
  return entry(arrow({ turn: "arrive" }), words, "", found.coordinates.at(-1));
}

function entry(icon, words, far, place) {
  const button = document.createElement("button");
  button.type = "button";
  const distance = document.createElement("span");
  distance.className = "far";
  distance.textContent = far;
  button.append(icon, words, distance);
  button.addEventListener("click", () => {
    map.easeTo({ center: place, zoom: Math.max(map.getZoom(), 15.5), padding: room(), duration: calm.matches ? 0 : 500 });
  });
  const item = document.createElement("li");
  item.append(button);
  return item;
}

/** A road sign arrow: up to the junction, then off at an angle. */
function arrow({ turn, roundabout }) {
  const svg = (name, attributes) => {
    const element = document.createElementNS("http://www.w3.org/2000/svg", name);
    for (const [key, value] of Object.entries(attributes)) element.setAttribute(key, value);
    return element;
  };
  const icon = svg("svg", { class: "arrow", viewBox: "0 0 32 32", "aria-hidden": "true" });
  if (turn === "arrive" || turn === "start") {
    icon.append(svg("circle", { cx: 16, cy: 16, r: turn === "start" ? 5 : 7 }));
    if (turn === "arrive") icon.append(svg("circle", { cx: 16, cy: 16, r: 1.5 }));
    return icon;
  }
  if (turn === "u-turn") {
    // Drivers turn around towards the oncoming side.
    const flip = region.keepLeft ? { transform: "matrix(-1 0 0 1 32 0)" } : {};
    icon.append(svg("path", { d: "M20 25V13a5 5 0 0 0-10 0v8M6 17l4 4 4-4", ...flip }));
    return icon;
  }
  const angle = ((ANGLES[turn] ?? 0) * Math.PI) / 180;
  const centre = [16, roundabout ? 15 : 17];
  const reach = roundabout ? 10.5 : 10;
  const at = (distance, turned) => [centre[0] + distance * Math.sin(turned), centre[1] - distance * Math.cos(turned)];
  const tip = at(reach, angle);
  const from = roundabout ? at(4.5, angle) : centre;
  const barb = (side) => [tip[0] - 5.5 * Math.sin(angle + side), tip[1] + 5.5 * Math.cos(angle + side)];
  const p = (point) => point.map((x) => x.toFixed(1)).join(" ");
  const stem = roundabout ? `M16 27V${centre[1] + 4.5}` : `M16 27V${centre[1]}`;
  icon.append(svg("path", { d: `${stem}M${p(from)}L${p(tip)}M${p(barb(0.7))}L${p(tip)}L${p(barb(-0.7))}` }));
  if (roundabout) icon.append(svg("circle", { cx: centre[0], cy: centre[1], r: 4.5 }));
  return icon;
}

$("clear").addEventListener("click", clear);
$("swap").addEventListener("click", () => {
  places.reverse();
  update({ keepView: true });
});

/** Puts the texts of the page in place. */
function write() {
  const link = document.createElement("a");
  link.href = "https://www.openstreetmap.org/copyright";
  link.textContent = strings.contributors;
  document.documentElement.lang = language;
  $("title").textContent = fillIn(strings.title, { place: region.name[language] });
  $("explain").textContent = strings.intro;
  $("swap").textContent = strings.swap;
  $("clear").textContent = strings.clear;
  $("note").replaceChildren(strings.note, " ", ...parts(strings.source, { link }));
  $("examples").replaceChildren(
    ...region.examples.map((keys) => {
      const [from, to] = keys.map((key) => example(key, language));
      const button = document.createElement("button");
      button.type = "button";
      button.textContent = fillIn(strings.to, { from: from.name, to: to.name });
      button.addEventListener("click", () => {
        places[0] = from.point;
        places[1] = to.point;
        update();
      });
      return button;
    }),
  );
  const elsewhere = Object.entries(regions)
    .filter(([, other]) => other !== region)
    .map(([key, other]) => {
      const area = document.createElement("a");
      const address = new URL(location.pathname, location.href);
      address.searchParams.set("region", key);
      if (new URLSearchParams(location.search).has("lang")) address.searchParams.set("lang", language);
      area.href = address.href;
      area.textContent = other.name[language];
      return area;
    });
  const code = document.createElement("a");
  code.href = "https://github.com/thvtzy/roadfile";
  code.textContent = strings.code;
  $("more").replaceChildren(...parts(strings.other, { area: elsewhere[0] }), " · ", code);
}

write();
say(strings.opening);
const opened = RoadFile.open(region.roads);
opened.then(
  (file) => {
    roads = file;
    if (places[0] || places[1]) return;
    const shared = location.hash.slice(1).split(";").map((place) => place.split(",").map(Number));
    if (shared.length === 2 && shared.every((place) => place.length === 2 && place.every(Number.isFinite))) {
      places[0] = shared[0];
      places[1] = shared[1];
      update();
    } else {
      show("choose");
      say("");
    }
  },
  (error) => {
    show("choose");
    say(fillIn(strings.notOpened, { why: error.message }), true);
  },
);
