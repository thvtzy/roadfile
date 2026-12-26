// Finds places by name in a list that `roadfile places` made. Nothing that people type leaves the browser.

/** Words that people use for a kind of place, even if its name does not have them. */
const SAME = {
  a: "airport bandara aeroporto",
  f: "ferry pelabuhan dermaga port cais",
  r: "station stasiun estacao",
  m: "hospital rs rumah sakit",
  u: "university universitas kampus universidade",
  g: "mall shopping",
  i: "masjid mosque mushola musala langgar",
  j: "gereja church igreja",
  w: "pura vihara kelenteng temple",
  e: "sekolah school",
  d: "klinik puskesmas clinic doctor dokter",
  q: "apotek apotik pharmacy",
  k: "pasar market",
  b: "toko shop",
  x: "makan restoran rumah warung kafe cafe restaurant",
  l: "hotel penginapan losmen",
  n: "bank atm",
  y: "spbu pom bensin pertamina petrol gas fuel station",
  p: "polisi police kantor",
  o: "kantor office",
  B: "terminal bus station",
  z: "wisata taman park",
  H: "perumahan komplek",
};

/** Small letters without accents, single spaces between the words, and "jl." written out. */
export const plain = (text) =>
  text
    .normalize("NFD").replace(/\p{M}/gu, "").toLowerCase().replace(/[^\p{L}\p{N}]+/gu, " ").trim()
    .replace(/\bjln?\b/g, "jalan").replace(/\bgg\b/g, "gang");

export function readPlaces(text) {
  return text.split("\n").filter(Boolean).map((line) => {
    const [kind, name, lon, lat, ...others] = line.split("\t");
    const names = [name, ...others].map(plain);
    return { kind, name, point: [Number(lon), Number(lat)], names, words: ` ${names.join(" ")} ${SAME[kind] ?? ""}` };
  });
}

/** Cities and airports come before other places, and those before streets, shops and the like. */
const importance = ({ kind }) => ("cta".includes(kind) ? 0 : "fmrvsugh".includes(kind) ? 1 : 2);

/** Distance in degrees of latitude, good enough to compare. */
const away = ([lon, lat], point) => Math.hypot((point[0] - lon) * Math.cos((lat * Math.PI) / 180), point[1] - lat);

/**
 * The best matches. Every word of the query must begin a word of the place. Of equally good
 * ones, those closest to `near` come first.
 */
export function find(places, query, most = 7, near) {
  const wanted = plain(query);
  if (!wanted) return [];
  const words = wanted.split(" ").map((word) => ` ${word}`);
  // 0 for the whole name or the kind of place, 1 for the beginning of it, 2 for anything else.
  const levels = [[], [], []];
  for (const place of places) {
    if (!words.every((word) => place.words.includes(word))) continue;
    // Who types "mosque" wants one that is close, not one that is called "Mosque".
    const isKind = words.every((word) => ` ${SAME[place.kind] ?? ""} `.includes(`${word} `));
    const level = isKind ? 0 : place.names.includes(wanted) ? 0 : place.names.some((name) => name.startsWith(wanted)) ? 1 : 2;
    levels[level].push({ place, order: isKind ? 0 : importance(place), far: near ? away(near, place.point) : 0 });
  }
  // Places that are equal in all of this stay in the order of the list.
  for (const level of levels) level.sort((a, b) => a.order - b.order || a.far - b.far);
  return levels.flat().slice(0, most).map(({ place }) => place);
}

/** What is close by, to tell places with the same name apart: a town, and for small places a village too. */
export function townNear(places, place) {
  const closest = (kinds, most) => {
    let best;
    let least = most;
    for (const town of places) {
      if (!kinds.includes(town.kind)) continue;
      const distance = away(place.point, town.point);
      if (distance < least) [best, least] = [town, distance];
    }
    return best?.name === place.name ? undefined : best?.name;
  };
  // About 60 and 6 kilometres. Farther than that, "near" would mislead.
  const town = closest("ct", 0.55);
  const village = importance(place) === 2 ? closest("vs", 0.055) : undefined;
  return [village, town === village ? undefined : town].filter(Boolean).join(", ") || undefined;
}
