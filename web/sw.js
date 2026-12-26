// Keeps the page working without internet, for people who saved an area. offline.js registers this
// only then; nobody else gets it. All caches start with "roadfile-", because other pages of the
// same host share the storage:
//
//   roadfile-page-…   the files of the page itself
//   roadfile-roads-…  one saved area: its road file in parts, and its list of places
//   roadfile-map      an overview of the background map
//   roadfile-seen     parts of the background map that were looked at

const PAGE = [
  "./", "app.js", "fields.js", "look.js", "offline.js", "regions.js", "roadfile.js", "search.js", "squares.js", "strings.js",
  "roadfile.wasm", "style.css", "icon.svg", "icon-180.png", "icon-192.png", "icon-512.png", "manifest.webmanifest",
  "vendor/maplibre-gl.css", "vendor/maplibre-gl.mjs", "vendor/maplibre-gl-worker.mjs", "vendor/overpass-latin.woff2",
].map((file) => new URL(file, registration.scope).href);
const HOME = PAGE[0];
const MAP = "https://tiles.openfreemap.org/";
/** Milliseconds to wait for the background map before using what was saved. */
const PATIENCE = 4_000;
const MOST_SEEN = 1_000;

addEventListener("install", () => skipWaiting());
addEventListener("activate", (event) => event.waitUntil(clients.claim()));

addEventListener("message", (event) => {
  if (event.data !== "refresh") return;
  event.waitUntil(
    refresh().then(
      () => event.ports[0]?.postMessage({}),
      (error) => event.ports[0]?.postMessage({ error: error.message }),
    ),
  );
});

addEventListener("fetch", (event) => {
  const { request } = event;
  if (request.method !== "GET") return;
  const url = new URL(request.url);
  if (url.href.startsWith(MAP)) return event.respondWith(mapFile(event));
  if (request.mode === "navigate") {
    if (url.href.split(/[?#]/)[0].replace(/index\.html$/, "") === HOME) event.respondWith(pageFile(HOME, request));
    return;
  }
  // An address with a "?" is how offline.js asks for the newest version.
  if (!url.href.startsWith(HOME) || url.search) return;
  if (PAGE.includes(url.href)) event.respondWith(pageFile(url.href, request));
  else if (url.pathname.endsWith(".road")) event.respondWith(roadPiece(url.href, request));
  else if (url.pathname.includes("/places/")) event.respondWith(caches.match(url.href).then((saved) => saved ?? fetch(request)));
});

const cachesNamed = async (start) => (await caches.keys()).filter((name) => name.startsWith(start));

/** The newest complete set of page files. Its start page is stored last. */
async function newestPage() {
  for (const name of (await cachesNamed("roadfile-page-")).reverse()) {
    const cache = await caches.open(name);
    if (await cache.match(HOME)) return { name, cache };
  }
}

async function pageFile(href, request) {
  const page = await newestPage();
  return (await page?.cache.match(href)) ?? fetch(request);
}

/** What tells two versions of a file apart, if the host says so. */
const version = ({ headers }) => headers.get("ETag") ?? headers.get("Last-Modified");

/** Stores the newest version of the page: all of its files, or none. */
let refreshing;
function refresh() {
  refreshing ??= renew().finally(() => (refreshing = undefined));
  return refreshing;
}

async function renew() {
  const get = async (href, method = "GET") => {
    const response = await fetch(href, { method, cache: "no-cache" });
    if (!response.ok) throw new Error(`${href} could not be read (HTTP ${response.status}).`);
    return response;
  };
  const before = await newestPage();
  const newest = version(await get(HOME, "HEAD"));
  if (before && newest && version(await before.cache.match(HOME)) === newest) return;
  const name = `roadfile-page-${Date.now()}`;
  try {
    const cache = await caches.open(name);
    const files = await Promise.all(PAGE.map((href) => get(href)));
    // A new version may have been published in the middle of this.
    if (version(await get(HOME, "HEAD")) !== newest) throw new Error("The page changed while it was being saved.");
    await Promise.all(files.slice(1).map((file, i) => cache.put(PAGE[i + 1], file)));
    await cache.put(HOME, files[0]);
  } catch (error) {
    await caches.delete(name);
    throw error;
  }
  for (const old of await cachesNamed("roadfile-page-")) if (old !== name) await caches.delete(old);
}

/** Answers a read of a part of a road file from the saved parts, if there are any. */
async function roadPiece(href, request) {
  const range = /^bytes=(\d+)-(\d+)$/.exec(request.headers.get("Range") ?? "");
  if (range) {
    for (const name of (await cachesNamed("roadfile-roads-")).reverse()) {
      const cache = await caches.open(name);
      const info = await (await cache.match(`${href}?info`))?.json();
      if (!info) continue;
      const start = Number(range[1]);
      const end = Math.min(Number(range[2]) + 1, info.size);
      if (start >= end) break;
      const numbers = [];
      for (let i = Math.floor(start / info.part); i * info.part < end; i++) numbers.push(i);
      const parts = await Promise.all(
        numbers.map(async (i) => {
          const part = await (await cache.match(`${href}?part=${i}`))?.blob();
          return part?.slice(Math.max(0, start - i * info.part), end - i * info.part);
        }),
      );
      if (parts.includes(undefined)) break;
      return new Response(new Blob(parts), {
        status: 206,
        headers: { "Content-Range": `bytes ${start}-${end - 1}/${info.size}`, "Content-Length": String(end - start) },
      });
    }
  }
  return fetch(request);
}

/** The background map: from the network, or from what was saved if that fails or takes long. */
async function mapFile(event) {
  // The address of a tile has the date of the map data in it. Offline, any date will do.
  const key = event.request.url.replace(/\/planet\/[^/]+\/(?=\d)/, "/planet/");
  const network = fetch(event.request).then((response) => {
    if (response.ok) event.waitUntil(remember(key, response.clone()).catch(() => {}));
    return response;
  });
  network.catch(() => {});
  const saved =
    (await caches.match(key, { cacheName: "roadfile-seen" })) ?? (await caches.match(key, { cacheName: "roadfile-map" }));
  if (!saved) return network;
  const late = new Promise((resolve) => setTimeout(resolve, PATIENCE, saved));
  return Promise.race([network.then((response) => (response.ok ? response : saved)), late]).catch(() => saved);
}

let stored = 0;
async function remember(key, response) {
  // After people removed what they saved, this runs until the page is closed. Store nothing then.
  const wanted = async () => (await cachesNamed("roadfile-roads-")).length > 0;
  if (!(await wanted())) return;
  const name = (await caches.match(key, { cacheName: "roadfile-map" })) ? "roadfile-map" : "roadfile-seen";
  const cache = await caches.open(name);
  await cache.put(key, response);
  // They may have done so just now.
  if (!(await wanted())) return caches.delete(name);
  if (name === "roadfile-map" || stored++ % 50) return;
  const keys = await cache.keys();
  for (const old of keys.slice(0, Math.max(0, keys.length - MOST_SEEN))) await cache.delete(old);
}
