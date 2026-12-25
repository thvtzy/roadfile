// The areas this page can show. The first one is the default; choose another with ?region=…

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
    roads: "data/portugal.road",
    view: [[-9.6, 36.9], [-6.1, 42.2]],
    keepLeft: false,
    examples: [["porto", "faro"], ["lisbon", "sagres"]],
  },
  "east-kalimantan": {
    name: { en: "East Kalimantan", id: "Kalimantan Timur" },
    roads: "data/east-kalimantan.road",
    view: [[115.6, -2.2], [118.0, 1.3]],
    keepLeft: true,
    examples: [["balikpapan", "samarinda"], ["tenggarong", "bontang"]],
  },
};

const asked = new URLSearchParams(location.search).get("region");
export const region = regions[Object.hasOwn(regions, asked ?? "") ? asked : "portugal"];

/** Names per language and [longitude, latitude] of an example place. */
export function example(key) {
  const [name, lon, lat] = places[key];
  return { name: typeof name === "string" ? { en: name, id: name } : name, point: [lon, lat] };
}

/** The example places of this region. */
region.known = region.examples.flat().map(example);
