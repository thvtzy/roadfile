// Colours for the background map. OpenFreeMap's "positron" style supplies the shapes; this
// repaints it so that water, woods and motorways can be told apart and the route stands out.

const LIGHT = {
  land: "#f4f2ec", town: "#e9e6dd", wood: "#dbe7d2", park: "#e0ebd8", water: "#b9d6e8", building: "#e2ded3",
  road: "#ffffff", roadEdge: "#d5d0c3", roadFar: "#dcd7ca", motorway: "#f9dc93", motorwayEdge: "#d9b04e",
  rail: "#cdc9bf", border: "#a59fb0", label: "#2f3b46", labelQuiet: "#5d6872", labelWater: "#3f6f8f", halo: "#fbfaf6",
};
const DARK = {
  land: "#1a2229", town: "#212b33", wood: "#1c2c28", park: "#1e302a", water: "#0c1a26", building: "#26313a",
  road: "#3a4753", roadEdge: "#141b21", roadFar: "#303c47", motorway: "#7d6a3a", motorwayEdge: "#141b21",
  rail: "#2c3741", border: "#5b5a6c", label: "#dbe3ea", labelQuiet: "#a0adb8", labelWater: "#7fa9c4", halo: "#141b21",
};

/** The colour of a layer, by what it shows. */
function colour(id, group, c) {
  if (group === "water" || group === "waterway") return c.water;
  if (group === "park") return c.park;
  if (group === "building") return c.building;
  if (group === "boundary") return c.border;
  if (group === "landuse") return c.town;
  if (group === "landcover") return id.includes("wood") ? c.wood : c.land;
  if (group === "aeroway") return id.includes("casing") ? c.roadEdge : c.town;
  if (id.includes("railway")) return id.includes("dashline") ? c.land : c.rail;
  // Seen from far away, the map data also calls ordinary main roads motorways.
  if (id.includes("subtle")) return c.roadFar;
  if (id.includes("motorway")) return id.includes("casing") ? c.motorwayEdge : c.motorway;
  if (group === "transportation") return id.includes("casing") ? c.roadEdge : c.road;
  return c.land;
}

/** Changes a map style in place and returns it. Labels use the given language where the map has it. */
export function repaint(style, dark, language) {
  const c = dark ? DARK : LIGHT;
  for (const layer of style.layers) {
    const paint = (layer.paint ??= {});
    const group = layer["source-layer"];
    if (layer.type === "background") paint["background-color"] = c.land;
    if (layer.type === "fill") {
      paint["fill-color"] = colour(layer.id, group, c);
      delete paint["fill-outline-color"];
    }
    if (layer.type === "line") paint["line-color"] = colour(layer.id, group, c);
    if (layer.type === "symbol") {
      const town = /city|town|capital|country/.test(layer.id);
      paint["text-color"] = /^water/.test(layer.id) ? c.labelWater : town ? c.label : c.labelQuiet;
      paint["text-halo-color"] = c.halo;
      const field = layer.layout?.["text-field"];
      // The style is in English already.
      if (language !== "en" && JSON.stringify(field ?? "").includes("name")) {
        layer.layout["text-field"] = ["coalesce", ["get", `name:${language}`], ["get", "name:latin"], ["get", "name"]];
      }
    }
  }
  return style;
}
