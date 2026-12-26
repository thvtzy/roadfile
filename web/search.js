// Finds places by name in a list that `roadfile places` made. Nothing that people type leaves the browser.

/** Words that people use for a kind of place, even if its name does not have them. */
const SAME = {
  a: "airport bandara aeroporto",
  f: "ferry pelabuhan dermaga port cais",
  r: "station stasiun estacao",
  m: "hospital rs rumah sakit",
  u: "university universitas kampus universidade",
  g: "mall shopping",
};

/** Small letters without accents, and single spaces between the words. */
export const plain = (text) =>
  text.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase().replace(/[^\p{L}\p{N}]+/gu, " ").trim();

export function readPlaces(text) {
  return text.split("\n").filter(Boolean).map((line) => {
    const [kind, name, lon, lat, ...others] = line.split("\t");
    const names = [name, ...others].map(plain);
    return { kind, name, point: [Number(lon), Number(lat)], names, words: ` ${names.join(" ")} ${SAME[kind] ?? ""}` };
  });
}

/** The best matches. Every word of the query must begin a word of the place. */
export function find(places, query, most = 7) {
  const wanted = plain(query);
  if (!wanted) return [];
  const words = wanted.split(" ").map((word) => ` ${word}`);
  // 0 for the whole name, 1 for the beginning of it, 2 for anything else. Within these, the
  // order of the list stays, which has cities first.
  const levels = [[], [], []];
  for (const place of places) {
    if (!words.every((word) => place.words.includes(word))) continue;
    const level = place.names.includes(wanted) ? 0 : place.names.some((name) => name.startsWith(wanted)) ? 1 : 2;
    if (levels[level].length < most) levels[level].push(place);
  }
  return levels.flat().slice(0, most);
}

/** The closest city or town, to tell places with the same name apart. */
export function townNear(places, { point: [lon, lat], name }) {
  const shrink = Math.cos((lat * Math.PI) / 180);
  let best;
  let least = Infinity;
  for (const town of places) {
    if (town.kind !== "c" && town.kind !== "t") break;
    const distance = Math.hypot((town.point[0] - lon) * shrink, town.point[1] - lat);
    if (distance < least) [best, least] = [town, distance];
  }
  // About 60 kilometres. Farther than that, "near" would mislead.
  return least < 0.55 && best.name !== name ? best.name : undefined;
}
