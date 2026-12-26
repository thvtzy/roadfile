// The areas this page can show. The first one is the default; choose another with ?region=…
// "extra" is how many bytes saving the area takes besides its road file, mostly for the map.
// Each vehicle has a road file of its own. The first one is the default; choose another with &by=…

const places = {
  porto: ["Porto", -8.6291, 41.1579],
  faro: ["Faro", -7.9304, 37.0194],
  lisbon: [{ en: "Lisbon", id: "Lisbon" }, -9.1393, 38.7223],
  sagres: ["Sagres", -8.9395, 37.0086],
  samarinda: ["Samarinda", 117.1482, -0.5022],
  balikpapan: ["Balikpapan", 116.8312, -1.2654],
  bontang: ["Bontang", 117.4985, 0.1337],
  tenggarong: ["Tenggarong", 116.9852, -0.4148],
};

export const regions = {
  portugal: {
    name: { en: "Portugal", id: "Portugal" },
    roads: { car: "data/portugal.road" },
    places: "places/portugal.txt",
    extra: 10.3e6,
    view: [[-9.6, 36.9], [-6.1, 42.2]],
    keepLeft: false,
    examples: [["porto", "faro"], ["lisbon", "sagres"]],
  },
  "east-kalimantan": {
    name: { en: "East Kalimantan", id: "Kalimantan Timur" },
    roads: { car: "data/east-kalimantan.road", motorcycle: "data/east-kalimantan-motorcycle.road" },
    places: "places/east-kalimantan.txt",
    extra: 3.4e6,
    view: [[115.6, -2.2], [118.0, 1.3]],
    keepLeft: true,
    examples: [["balikpapan", "samarinda"], ["tenggarong", "bontang"]],
  },
};

/** The area and the vehicle that were saved on this device, unless the address says something else. */
function saved() {
  try {
    // The places in a shared link belong to the first area, if it does not name one.
    return location.hash ? [] : (localStorage.getItem("roadfile-region") ?? "").split("/");
  } catch {
    return [];
  }
}

const address = new URL(location.href);
const [savedArea, savedVehicle] = saved();
const asked = address.searchParams.get("region") ?? savedArea ?? "";
const key = Object.hasOwn(regions, asked) ? asked : Object.keys(regions)[0];
export const region = regions[key];
region.key = key;
const vehicle = address.searchParams.get("by") ?? (key === savedArea ? savedVehicle : undefined) ?? "";
/** The vehicle to begin with. */
export const firstVehicle = Object.hasOwn(region.roads, vehicle) ? vehicle : Object.keys(region.roads)[0];
if (key === asked) showInAddress("region", key);
if (firstVehicle === vehicle) showInAddress("by", vehicle);

/** So that the address still leads to the same place when people share it. */
export function showInAddress(name, value) {
  const now = new URL(location.href);
  if (now.searchParams.get(name) === value) return;
  now.searchParams.set(name, value);
  history.replaceState(null, "", now);
}

/** Names per language and [longitude, latitude] of an example place. */
export function example(key) {
  const [name, lon, lat] = places[key];
  return { name: typeof name === "string" ? { en: name, id: name } : name, point: [lon, lat] };
}

/** The example places of this region. */
region.known = region.examples.flat().map(example);
