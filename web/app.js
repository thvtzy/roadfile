import { createFields } from "./fields.js";
import { repaint } from "./look.js";
import { createOffline } from "./offline.js";
import { example, firstVehicle, region, regions, showInAddress } from "./regions.js";
import { NoRoute, RoadFile } from "./roadfile.js";
import { Squares } from "./squares.js";
import { language, parts, say as fillIn, strings } from "./strings.js";

const MAP_STYLE = "https://tiles.openfreemap.org/styles/positron";
const EMPTY = { type: "FeatureCollection", features: [] };

const $ = (id) => document.getElementById(id);
const dark = matchMedia("(prefers-color-scheme: dark)");
const calm = matchMedia("(prefers-reduced-motion: reduce)");
const narrow = matchMedia("(max-width: 720px)");
const press = strings.press[matchMedia("(pointer: coarse)").matches ? 1 : 0];
const pressing = { click: press, Click: press[0].toUpperCase() + press.slice(1) };

/** Start and end as [longitude, latitude], once chosen. */
const places = [null, null];
/** What people chose them by, if it was a name. */
const labels = [null, null];
/** The end that the next click on the map is for, if somebody said so. */
let wanted;
const squares = new Squares($("squares"));
/** The open road file of each vehicle. */
const files = {};
let vehicle = firstVehicle;
let roads;
let route;
let current;
/** False while a background map style is being loaded. */
let styled = false;

/** The simplest map there is: a coloured background and nothing else. */
const plainMap = () => ({
  version: 8,
  sources: {},
  layers: [{ id: "ground", type: "background", paint: { "background-color": dark.matches ? "#1a2229" : "#e9edf0" } }],
});

/** The map library, and the map. Undefined until they are loaded, and in browsers without WebGL2. */
let maplibre;
let map;
let pins = [];

/** Adds the map. It is by far the biggest part of the page, so everything else works before it. */
async function addMap() {
  try {
    maplibre = await import("./vendor/maplibre-gl.mjs");
  } catch (error) {
    console.warn(error);
    return explainNoMap(strings.mapNotLoaded);
  }
  try {
    map = new maplibre.Map({
      container: "map",
      bounds: region.view,
      fitBoundsOptions: { padding: room() },
      attributionControl: { compact: true },
      dragRotate: false,
      pitchWithRotate: false,
    });
  } catch (error) {
    console.warn(error);
    return explainNoMap(strings.noMap);
  }
  dress();
  map.touchZoomRotate.disableRotation();
  map.addControl(new maplibre.NavigationControl({ showCompass: false }), "top-right");
  map.on("click", (event) => choose([event.lngLat.lng, event.lngLat.lat]));
  map.on("style.load", () => {
    styled = true;
    drawRoute();
  });
  map.on("error", ({ error }) => {
    // Routing does not need the background map, so carry on without it.
    if (!styled && String(error?.url).includes("/styles/")) map.setStyle(plainMap());
  });
  addAim();
  pins = [pin("start", 0), pin("end", 1)];
  movePins();
  if (route) frame(route);
}

function explainNoMap(text) {
  $("map").replaceChildren(Object.assign(document.createElement("p"), { textContent: text }));
}

/** Lets people choose places with the keyboard: the arrows move the map under a cross, Enter takes the place there. */
function addAim() {
  const canvas = map.getCanvas();
  const aim = Object.assign(document.createElement("div"), { className: "aim" });
  aim.append(Object.assign(document.createElement("span"), { textContent: strings.aim }));
  canvas.setAttribute("aria-label", strings.mapLabel);
  canvas.after(aim);
  // The middle of the part that the panel leaves free.
  const middle = () => {
    const { top, right, bottom, left } = room();
    return [(left + canvas.clientWidth - right) / 2, (top + canvas.clientHeight - bottom) / 2];
  };
  const place = () => {
    const [x, y] = middle();
    aim.style.left = `${x}px`;
    aim.style.top = `${y}px`;
  };
  place();
  map.on("resize", place);
  canvas.addEventListener("keydown", (event) => {
    if (event.key !== "Enter" || event.repeat) return;
    const { lng, lat } = map.unproject(middle());
    choose([lng, lat]);
  });
}

function movePins() {
  pins.forEach((marker, i) => (places[i] ? marker.setLngLat(places[i]).addTo(map) : marker.remove()));
}

/** Loads the background map in the colours of the moment. */
function dress() {
  styled = false;
  map.setStyle(MAP_STYLE, { diff: false, transformStyle: (before, style) => repaint(style, dark.matches, language) });
}

dark.addEventListener("change", () => {
  if (map) dress();
  squares.draw();
});

function svg(name, attributes) {
  const element = document.createElementNS("http://www.w3.org/2000/svg", name);
  for (const [key, value] of Object.entries(attributes)) element.setAttribute(key, value);
  return element;
}

function pin(kind, index) {
  const element = document.createElement("div");
  element.className = `pin ${kind}`;
  element.title = strings.drag;
  const start = kind === "start";
  const shape = svg("svg", { viewBox: start ? "0 0 28 28" : "0 0 32 42" });
  if (start) shape.append(svg("circle", { class: "body", cx: 14, cy: 14, r: 12 }), svg("circle", { class: "hole", cx: 14, cy: 14, r: 5 }));
  else shape.append(svg("path", { class: "body", d: "M16 2C8.3 2 2 8.2 2 15.9 2 26 16 40 16 40s14-14 14-24.1C30 8.2 23.7 2 16 2z" }), svg("circle", { class: "hole", cx: 16, cy: 16, r: 5 }));
  element.append(shape);
  const marker = new maplibre.Marker({ element, draggable: true, anchor: start ? "center" : "bottom" });
  marker.on("dragend", () => {
    const { lng, lat } = marker.getLngLat();
    places[index] = [lng, lat];
    labels[index] = null;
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
  if (narrow.matches) return { top: 50, right: 30, bottom: Math.round(innerHeight * 0.54) + 60, left: 30 };
  return { top: 50, right: 60, bottom: 50, left: 380 + 16 + 50 };
}

function choose(place) {
  if (places[0] && places[1]) clear();
  const index = wanted ?? (places[0] ? 1 : 0);
  places[index] = place;
  labels[index] = null;
  update();
}

function clear() {
  places.fill(null);
  labels.fill(null);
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
  // The picture of the file belongs to whichever part is on show.
  if (state === "route") {
    $("legs").before($("file"));
    $("ends").after($("vehicles"));
  } else {
    $("intro").append($("file"));
    document.querySelector(".fields").before($("vehicles"));
    if (roads) tellFile(strings.soFar, roads.bytes);
  }
}

/** Says how much of the file was read, and explains the squares. */
function tellFile(text, bytes) {
  const read = document.createElement("b");
  read.textContent = megabytes(bytes);
  $("proof").replaceChildren(...parts(text, { read, size: megabytes(roads.size) }));
  $("squares").setAttribute("aria-label", $("proof").textContent);
  const swatch = (kind) => {
    const element = document.createElement("span");
    element.className = kind;
    element.textContent = strings[kind];
    return element;
  };
  const size = `${number(squares.each / 1000, 0)} KB`;
  $("key").replaceChildren(...(text === strings.proof ? [swatch("now")] : []), swatch("before"), fillIn(strings.square, { size }));
}

async function update({ keepView = false } = {}) {
  wanted = undefined;
  current?.abort();
  const mine = (current = new AbortController());
  movePins();
  fields.show(places.map((place, i) => place && (labels[i] ?? strings.onMap)));
  const [from, to] = places;
  const short = (place) => place.map((x) => x.toFixed(5)).join(",");
  history.replaceState(null, "", from && to ? `#${short(from)};${short(to)}` : location.pathname + location.search);

  if (!from || !to) {
    route = undefined;
    drawRoute();
    squares.settle();
    show("choose");
    say(from ? fillIn(strings.next, pressing) : to ? fillIn(strings.nextStart, pressing) : "");
    return;
  }
  say(strings.working);
  squares.settle();
  let framed = keepView;
  try {
    const file = await open();
    mine.signal.throwIfAborted();
    const found = await file.route(from, to, {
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
  if (error.end === 0) return fillIn(strings.noRoadStart, pressing);
  if (error.end === 1) return fillIn(strings.noRoadEnd, pressing);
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
  if (!map) return;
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
  $("ends").replaceChildren(...ends(found));
  tellFile(strings.proof, found.bytes);
  const rows = found.legs.map((leg, i) => row(leg, found.legs[i - 1], found));
  if (rows.length) rows.push(arrival(found));
  $("legs").replaceChildren(...rows);
  $("legs").scrollTop = $("result").scrollTop = 0;
}

/** Where the drive goes: the names of example places, otherwise the first and last street. */
function ends(found) {
  const streets = found.legs.map((leg) => leg.name || leg.number.split(";")[0]).filter(Boolean);
  const known = (place) => region.known.find(({ point }) => point.every((x, k) => Math.abs(x - place[k]) < 1e-5))?.name[language];
  const [from, to] = places.map((place, i) => {
    const name = labels[i] ?? known(place) ?? streets.at(i ? -1 : 0) ?? strings.onMap;
    const button = Object.assign(document.createElement("button"), { type: "button", textContent: name });
    button.title = fillIn(strings.change, { name });
    button.addEventListener("click", () => {
      places[i] = labels[i] = null;
      update();
      fields.edit(i);
    });
    return button;
  });
  return [from, rightArrow(), to];
}

const rightArrow = () => {
  const icon = svg("svg", { viewBox: "0 0 18 18", "aria-hidden": "true" });
  icon.append(svg("path", { d: "M2 9h14M10.5 3.5 16 9l-5.5 5.5" }));
  return icon;
};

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
    map?.easeTo({ center: place, zoom: Math.max(map.getZoom(), 15.5), padding: room(), duration: calm.matches ? 0 : 500 });
  });
  const item = document.createElement("li");
  item.append(button);
  return item;
}

/** A road sign arrow: up to the junction, then off at an angle. */
function arrow({ turn, roundabout }) {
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
  // An arrow to one side is not symmetrical, so move the whole of it to the middle of the sign.
  const points = [[16, 27], centre, tip, barb(0.7), barb(-0.7), ...(roundabout ? [[11.5, 15], [20.5, 15], [16, 10.5]] : [])];
  const shift = [0, 1].map((axis) => {
    const values = points.map((point) => point[axis]);
    return 16 - (Math.min(...values) + Math.max(...values)) / 2;
  });
  const all = svg("g", { transform: `translate(${p(shift)})` });
  all.append(svg("path", { d: `${stem}M${p(from)}L${p(tip)}M${p(barb(0.7))}L${p(tip)}L${p(barb(-0.7))}` }));
  if (roundabout) all.append(svg("circle", { cx: centre[0], cy: centre[1], r: 4.5 }));
  icon.append(all);
  return icon;
}

$("clear").addEventListener("click", clear);
$("swap").addEventListener("click", () => {
  places.reverse();
  labels.reverse();
  update({ keepView: true });
});

/** Puts the texts of the page in place. */
function write() {
  const link = (href, text) => Object.assign(document.createElement("a"), { href, textContent: text });
  document.documentElement.lang = language;
  document.title = strings.page;
  $("title").textContent = fillIn(strings.title, { place: region.name[language] });
  $("explain").textContent = strings.intro;
  for (const [id, text] of [["from", fillIn(strings.from, pressing)], ["to", strings.destination]]) {
    $(id).placeholder = text;
    $(id).setAttribute("aria-label", text);
  }
  $("stop").textContent = strings.stop;
  for (const id of ["swap", "clear", "here"]) {
    $(id).title = strings[id];
    $(id).setAttribute("aria-label", strings[id]);
  }
  const kinds = Object.keys(region.roads);
  $("vehicles").hidden = kinds.length < 2;
  $("vehicles").setAttribute("aria-label", strings.vehicle);
  $("vehicles").replaceChildren(
    ...kinds.map((kind) => {
      const button = Object.assign(document.createElement("button"), { type: "button", value: kind, textContent: strings.vehicles[kind] });
      button.addEventListener("click", () => drive(kind));
      return button;
    }),
  );
  markVehicle();
  const credit = link("https://www.openstreetmap.org/copyright", strings.contributors);
  $("note").replaceChildren(strings.note, " ", ...parts(strings.source, { link: credit }), " ", link("https://github.com/thvtzy/roadfile", strings.code));
  $("examples").replaceChildren(
    ...region.examples.map((keys) => {
      const [from, to] = keys.map(example);
      const button = document.createElement("button");
      button.type = "button";
      button.setAttribute("aria-label", fillIn(strings.to, { from: from.name[language], to: to.name[language] }));
      const line = (kind, { name }) => Object.assign(document.createElement("span"), { className: kind, textContent: name[language] });
      button.append(line("from", from), line("to", to), rightArrow());
      button.addEventListener("click", () => go(from.point, to.point, [from.name[language], to.name[language]]));
      return button;
    }),
  );
  $("areas").replaceChildren(
    ...Object.entries(regions).map(([key, area]) => {
      const address = new URL(location.pathname, location.href);
      address.searchParams.set("region", key);
      if (new URLSearchParams(location.search).has("lang")) address.searchParams.set("lang", language);
      const tab = link(address.href, area.name[language]);
      if (area === region) tab.setAttribute("aria-current", "page");
      return tab;
    }),
  );
}

function go(from, to, names = [null, null]) {
  places.splice(0, 2, from, to);
  labels.splice(0, 2, ...names);
  update();
}

/** The two places in the address of the page, if it holds two real ones. */
function shared() {
  const pair = location.hash.slice(1).split(";").map((place) => place.split(",").map(Number));
  const real = ([lng, lat, ...rest]) => !rest.length && Math.abs(lng) <= 180 && Math.abs(lat) <= 90;
  return pair.length === 2 && pair.every(real) ? pair : undefined;
}

/** Opens the road file. After a failure, the next route tries again. */
function open() {
  const mine = vehicle;
  files[mine] ??= RoadFile.open(region.roads[mine], { onRead: (file, start, length) => squares.add(mine, start, length, file.size) }).then(
    (file) => {
      if (mine === vehicle) roads = file;
      offline.opened(mine, file.size);
      return file;
    },
    (error) => {
      delete files[mine];
      throw new Error(fillIn(strings.notOpened, { why: error.message.replace(/\.?$/, ".") }));
    },
  );
  return files[mine];
}

/** Opens the road file while nobody waits for a route yet. */
async function prepare() {
  const mine = vehicle;
  // A route may have been chosen meanwhile. It then says everything itself.
  const late = () => mine !== vehicle || (places[0] && places[1]);
  say(strings.opening);
  try {
    roads = await open();
  } catch (error) {
    if (late()) return;
    show("choose");
    return say(error.message, true);
  }
  squares.settle();
  if (late()) return;
  show("choose");
  say(places[0] ? fillIn(strings.next, pressing) : "");
}

/** Changes the vehicle and keeps the places. */
function drive(kind) {
  if (kind === vehicle) return;
  vehicle = kind;
  roads = undefined;
  showInAddress("by", kind);
  squares.show(kind);
  offline.use(kind);
  markVehicle();
  if (places[0] && places[1]) update({ keepView: true });
  else prepare();
}

function markVehicle() {
  for (const button of $("vehicles").children) button.setAttribute("aria-pressed", button.value === vehicle);
}

const fields = createFields({
  list: region.places,
  onPick(index, point, name) {
    places[index] = point;
    labels[index] = name;
    update();
  },
  onProblem: (text) => say(text, true),
  onMap(index) {
    wanted = index;
    say(fillIn(index ? strings.next : strings.nextStart, pressing));
  },
  near(index) {
    if (places[1 - index]) return places[1 - index];
    // Without another place, what the map shows counts, unless that is nearly everything.
    if (!map || map.getZoom() < 9) return undefined;
    const { lng, lat } = map.getCenter();
    return [lng, lat];
  },
  inside([lng, lat]) {
    if (!roads) return true;
    const [west, south, east, north] = roads.bounds;
    return lng >= west && lng <= east && lat >= south && lat <= north;
  },
});

const offline = createOffline({ region, vehicle, megabytes, say });

write();
squares.show(vehicle);
addMap();
const pair = shared();
if (pair) go(...pair);
else prepare();
// Somebody may paste another link into the same tab.
addEventListener("hashchange", () => {
  const pair = shared();
  if (pair) go(...pair);
});
