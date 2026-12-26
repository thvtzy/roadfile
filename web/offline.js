// Saves an area on the device, so that the page works there without internet. sw.js then answers
// from what is stored here. Its first lines list the caches.

import { load } from "./roadfile.js";
import { language, say as fillIn, strings } from "./strings.js";

const PART = 1_000_000;
const AT_ONCE = 3;
const MAP = "https://tiles.openfreemap.org/";
/** The overview of the background map gets as detailed as this many tiles allow. */
const MOST_TILES = 200;
const FARTHEST = 4;
/** Milliseconds after which saving goes on without the rest of the background map. */
const MAP_PATIENCE = 30_000;
const REMEMBERED = "roadfile-region";

/**
 * @param {object} options
 * @param {{ key: string, name: object, roads: object, places: string, view: number[][], extra: number }} options.region
 * @param {string} options.vehicle Each vehicle is saved separately.
 * @param {(bytes: number) => string} options.megabytes
 * @param {(text: string, problem?: boolean) => void} options.say
 */
export function createOffline({ region, vehicle, megabytes, say }) {
  if (!("serviceWorker" in navigator) || !("caches" in window)) return { opened() {}, use() {} };
  const areas = {};
  const area = (kind) => (areas[kind] ??= createArea({ region, vehicle: kind, megabytes, say, isShown: () => kind === vehicle }));
  area(vehicle).draw();
  return {
    /** Tells how big a road file is, once that is known. */
    opened(kind, bytes) {
      area(kind).opened(bytes);
    },
    /** Shows what is saved for another vehicle. */
    use(kind) {
      vehicle = kind;
      area(kind).draw();
    },
  };
}

function createArea({ region, vehicle, megabytes, say, isShown }) {
  const box = document.getElementById("offline");
  const kinds = Object.keys(region.roads);
  const road = new URL(region.roads[vehicle], document.baseURI).href;
  const places = new URL(region.places, document.baseURI).href;
  const startOf = (kind) => `roadfile-roads-${kind === kinds[0] ? "" : `${kind}-`}${region.key}-`;
  const start = startOf(vehicle);
  const place = region.name[language] + (kinds.length > 1 ? ` (${strings.vehicles[vehicle].toLowerCase()})` : "");
  let size;
  let saving;
  let progress = 0;
  let words;
  let outdated = false;

  const mine = async () => (await caches.keys()).filter((name) => name.startsWith(start));

  /** The cache with the complete area, or how much of it is there. */
  async function state() {
    let share = 0;
    for (const name of await mine()) {
      const cache = await caches.open(name);
      if (await cache.match(`${road}?info`)) return { complete: cache };
      if (size) share = Math.max(share, ((await cache.keys()).length * PART) / size);
    }
    return { share: Math.min(share, 0.99) };
  }

  async function draw() {
    if (saving) return showProgress();
    const { complete, share } = await state();
    if (saving || !isShown()) return;
    const remove = [strings.remove, removeArea];
    if (complete) show(outdated ? strings.outdated : strings.saved, ...(outdated ? [[strings.renew, save]] : []), remove);
    else if (!size) box.hidden = true;
    else if (share) show(fillIn(strings.halfSaved, { share: percent(share) }), [strings.resume, save], remove);
    else show("", [fillIn(strings.save, { place, size: megabytes(size + region.extra) }), save]);
    box.classList.toggle("saved", !!complete && !outdated);
  }

  function showProgress(share = progress) {
    progress = share;
    if (!isShown()) return;
    const text = fillIn(strings.saving, { share: percent(share) });
    if (words?.isConnected) return void (words.textContent = text);
    box.classList.remove("saved");
    words = show(text, [strings.stop, () => saving.abort()]);
  }

  function show(text, ...buttons) {
    const focused = box.contains(document.activeElement);
    const line = Object.assign(document.createElement("span"), { textContent: text });
    box.replaceChildren(
      ...(text ? [line] : []),
      ...buttons.map(([textContent, act]) => {
        const button = Object.assign(document.createElement("button"), { type: "button", textContent });
        button.addEventListener("click", act);
        return button;
      }),
    );
    box.hidden = false;
    if (focused) box.querySelector("button")?.focus();
    return line;
  }

  async function save() {
    if (saving) return;
    const stop = (saving = new AbortController());
    say("");
    showProgress(0);
    // Asks the browser not to clear this when space runs low. It works without, so do not wait.
    navigator.storage?.persist?.().catch(() => {});
    try {
      await preparePage();
      await saveArea(stop.signal, showProgress);
      remember(region.key, vehicle);
      // The page still holds parts of the old file.
      if (outdated) return location.reload();
    } catch (error) {
      if (stop.signal.aborted) await clean();
      else {
        console.warn(error);
        // Browsers only say "Failed to fetch" or the like when there is no connection.
        const why = error instanceof TypeError ? strings.noConnection : error.message;
        say(error.name === "QuotaExceededError" ? strings.noSpace : fillIn(strings.notSaved, { why }), true);
      }
    } finally {
      saving = undefined;
    }
    await draw();
    // A message may have taken the place of the button.
    box.scrollIntoView({ block: "nearest" });
  }

  async function saveArea(signal, onProgress) {
    let changed;
    const read = (from, length) =>
      load(`${road}?fresh`, {
        headers: { Range: `bytes=${from}-${from + length - 1}` },
        cache: "no-store",
        signal,
        length,
        check: ({ status, headers }) => {
          const total = Number(headers.get("Content-Range")?.split("/")[1]);
          if (status !== 206 || !total) return new Error("The host of the road file does not support byte ranges.");
          const now = `${total}-${Date.parse(headers.get("Last-Modified")) || 0}`;
          changed ??= now;
          size = total;
          if (changed !== now) return new Error("The road file changed while it was being read.");
        },
      });
    await read(0, 1);
    const name = start + changed;
    // What is left of another version is of no use, unless it is complete and still the one in use.
    for (const old of await mine()) {
      if (old !== name && !(await (await caches.open(old)).match(`${road}?info`))) await caches.delete(old);
    }
    const cache = await caches.open(name);
    const there = new Set((await cache.keys()).map(({ url }) => url));
    const missing = [];
    const count = Math.ceil(size / PART);
    for (let i = 0; i < count; i++) if (!there.has(`${road}?part=${i}`)) missing.push(i);
    let done = count - missing.length;
    onProgress(done / count);
    const work = async () => {
      for (let i; (i = missing.shift()) !== undefined; ) {
        const bytes = await read(i * PART, Math.min(PART, size - i * PART));
        await cache.put(`${road}?part=${i}`, new Response(bytes));
        // The rest is the background map.
        onProgress((0.97 * ++done) / count);
      }
    };
    const works = Array.from({ length: AT_ONCE }, work);
    try {
      await Promise.all(works);
    } catch (error) {
      missing.length = 0;
      await Promise.allSettled(works);
      throw error;
    }
    await savePlaces(cache, signal);
    await saveMap(region.view, signal);
    signal.throwIfAborted();
    // This makes it count, so it comes last.
    await cache.put(`${road}?info`, Response.json({ size, part: PART }));
    for (const old of await mine()) if (old !== name) await caches.delete(old);
  }

  async function savePlaces(cache, signal) {
    const names = await load(`${places}?fresh`, { cache: "no-cache", signal });
    await cache.put(places, new Response(names, { headers: { "Content-Type": "text/plain; charset=utf-8" } }));
  }

  async function clean() {
    for (const name of await mine()) {
      if (!(await (await caches.open(name)).match(`${road}?info`))) await caches.delete(name);
    }
    await tidy();
  }

  async function removeArea() {
    for (const name of await mine()) await caches.delete(name);
    const names = await caches.keys();
    const other = kinds.find((kind) => names.some((name) => name.startsWith(startOf(kind))));
    if (other) remember(region.key, other);
    else forget(region.key);
    await tidy();
    if (outdated) return location.reload();
    await draw();
  }

  /** Without any saved area, nothing else has to stay either. */
  async function tidy() {
    const names = (await caches.keys()).filter((name) => name.startsWith("roadfile-"));
    if (names.some((name) => name.startsWith("roadfile-roads-"))) return;
    for (const name of names) await caches.delete(name);
    await (await navigator.serviceWorker.getRegistration())?.unregister();
  }

  /** Looks for a newer road file, and fetches newer versions of the page and the names for the next visit. */
  async function look() {
    const { complete } = await state();
    if (!complete) return;
    const registration = await navigator.serviceWorker.getRegistration();
    if (registration?.active) await refresh(registration.active);
    await savePlaces(complete);
    const info = await (await complete.match(`${road}?info`)).json();
    const saved = new Uint8Array(await (await complete.match(`${road}?part=0`)).arrayBuffer());
    let total;
    const check = ({ headers }) => void (total = Number(headers.get("Content-Range")?.split("/")[1]));
    const now = await load(`${road}?fresh`, { headers: { Range: "bytes=0-4095" }, cache: "no-store", check });
    outdated = total > 0 && (total !== info.size || now.some((byte, i) => byte !== saved[i]));
    if (outdated) await draw();
  }

  const quietly = (promise) => promise.catch((error) => console.warn(error));
  // Everything the visitor waits for goes first.
  setTimeout(() => navigator.onLine && !saving && quietly(look()), 8_000);

  return {
    draw: () => quietly(draw()),
    opened(bytes) {
      size = bytes;
      quietly(draw());
    },
  };
}

const percent = (share) => share.toLocaleString(language, { style: "percent" });

/** Remembers what to open when the address does not say. regions.js reads this. */
function remember(key, vehicle) {
  try {
    localStorage.setItem(REMEMBERED, `${key}/${vehicle}`);
  } catch {
    // Then people have to choose the area themselves.
  }
}

function forget(key) {
  try {
    if (localStorage.getItem(REMEMBERED)?.split("/")[0] === key) localStorage.removeItem(REMEMBERED);
  } catch {
    // Then nothing was remembered either.
  }
}

/** Starts sw.js and has it store the files of the page. */
async function preparePage() {
  const registration = await navigator.serviceWorker.register(new URL("sw.js", import.meta.url));
  const worker = registration.active ?? registration.waiting ?? registration.installing;
  await new Promise((resolve, reject) => {
    const look = () => {
      if (worker.state === "activated") resolve();
      if (worker.state === "redundant") reject(new Error("The browser did not start the offline part of this page."));
    };
    worker.addEventListener("statechange", look);
    look();
  });
  await refresh(worker);
}

function refresh(worker) {
  return new Promise((resolve, reject) => {
    const { port1, port2 } = new MessageChannel();
    port1.onmessage = ({ data }) => {
      port1.close();
      if (data.error) reject(new Error(data.error));
      else resolve();
    };
    worker.postMessage("refresh", [port2]);
  });
}

/** Saves an overview of the background map. Routes work without it, so parts of it may fail or take too long. */
async function saveMap(view, signal) {
  const limit = new AbortController();
  const cancel = () => limit.abort(signal.reason);
  signal.addEventListener("abort", cancel);
  const timer = setTimeout(() => limit.abort(new Error("The background map took too long.")), MAP_PATIENCE);
  const cache = await caches.open("roadfile-map");
  const get = async (url, key = url) => {
    const bytes = await load(url, { signal: limit.signal });
    await cache.put(key, new Response(bytes));
    return bytes;
  };
  const json = async (url) => JSON.parse(new TextDecoder().decode(await get(url)));
  try {
    const style = await json(`${MAP}styles/positron`);
    const wanted = [];
    for (const end of [".json", ".png", "@2x.json", "@2x.png"]) wanted.push([style.sprite + end]);
    const fonts = new Set(style.layers.flatMap((layer) => layer.layout?.["text-font"] ?? []));
    for (const font of fonts) {
      // Latin letters, and typographic quotes and dashes.
      for (const range of ["0-255", "256-511", "8192-8447"]) {
        wanted.push([style.glyphs.replace("{fontstack}", encodeURIComponent(font)).replace("{range}", range)]);
      }
    }
    for (const [name, source] of Object.entries(style.sources)) {
      if (!style.layers.some((layer) => layer.source === name)) continue;
      const { tiles, maxzoom } = source.tiles ? source : await json(source.url);
      for (const [z, x, y] of overview(view, maxzoom)) {
        const url = tiles[0].replace("{z}", z).replace("{x}", x).replace("{y}", y);
        // The same key as in sw.js.
        wanted.push([url, url.replace(/\/planet\/[^/]+\/(?=\d)/, "/planet/")]);
      }
    }
    const work = async () => {
      for (let next; (next = wanted.shift()); ) {
        limit.signal.throwIfAborted();
        await get(...next).catch((error) => console.warn(error));
      }
    };
    await Promise.all(Array.from({ length: 6 }, work));
  } catch (error) {
    if (signal.aborted) throw error;
    console.warn(error);
  } finally {
    clearTimeout(timer);
    signal.removeEventListener("abort", cancel);
  }
}

/** The tiles that cover an area, from far away down to where they become too many. */
function overview([[west, south], [east, north]], maxzoom) {
  const column = (lon, z) => Math.floor(((lon + 180) / 360) * 2 ** z);
  const row = (lat, z) => Math.floor(((1 - Math.asinh(Math.tan((lat * Math.PI) / 180)) / Math.PI) / 2) * 2 ** z);
  const all = [];
  for (let z = FARTHEST; z <= maxzoom; z++) {
    const level = [];
    for (let x = column(west, z); x <= column(east, z); x++) {
      for (let y = row(north, z); y <= row(south, z); y++) level.push([z, x, y]);
    }
    if (all.length + level.length > MOST_TILES) break;
    all.push(...level);
  }
  return all;
}
