// Computes driving routes in the browser from one static road file, read in small pieces.
//
//   import { RoadFile } from "./roadfile.js";
//   const roads = await RoadFile.open("portugal.road");
//   const route = await roads.route([-8.61, 41.15], [-7.93, 37.02]);
//   route.seconds, route.metres, route.coordinates, route.legs
//
// Points are [longitude, latitude].

const FIRST_READ = 26_000;
const ATTEMPTS = 3;
/** Milliseconds without any data before the first attempt is given up. */
const PATIENCE = 6_000;

/** No road near the start or the end, or no way to drive between them. */
export class NoRoute extends Error {
  constructor(message, end) {
    super(message);
    this.name = "NoRoute";
    /** 0 for the start, 1 for the end, undefined if both are fine but not connected. */
    this.end = end;
  }
}

const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/**
 * Fetches something completely. When nothing arrives for a while, the connection is given up
 * and a new one is tried, because a phone that changes networks can leave one hanging for ever.
 */
export async function load(url, { headers, cache, signal, length, check = () => {}, onBytes = () => {} } = {}) {
  for (let attempt = 1; ; attempt++) {
    const stop = new AbortController();
    const cancel = () => stop.abort(signal.reason);
    let timer;
    // A connection may also just be slow, so every attempt is more patient than the last.
    const wait = () => {
      clearTimeout(timer);
      timer = setTimeout(() => stop.abort(new Error("Nothing arrived for a while.")), PATIENCE * 2 ** (attempt - 1));
    };
    let hopeless = false;
    try {
      signal?.throwIfAborted();
      signal?.addEventListener("abort", cancel);
      wait();
      const response = await fetch(url, { headers, cache, signal: stop.signal });
      if (!response.ok) {
        hopeless = response.status < 500 && response.status !== 429;
        throw new Error(`${url} could not be read (HTTP ${response.status}).`);
      }
      const objection = check(response);
      if (objection) {
        hopeless = true;
        throw objection;
      }
      const parts = [];
      let size = 0;
      for (const reader = response.body.getReader(); ; ) {
        wait();
        const { done, value } = await reader.read();
        if (done) break;
        parts.push(value);
        size += value.length;
        onBytes(value.length);
      }
      if (length !== undefined && size !== length) throw new Error(`${url} could not be read completely.`);
      return join(parts, size);
    } catch (error) {
      stop.abort();
      if (signal?.aborted || hopeless || attempt === ATTEMPTS) throw error;
    } finally {
      clearTimeout(timer);
      signal?.removeEventListener("abort", cancel);
    }
    await pause(300 * attempt);
  }
}

function join(parts, size) {
  const all = new Uint8Array(size);
  let position = 0;
  for (const part of parts) {
    all.set(part, position);
    position += part.length;
  }
  return all;
}

export class RoadFile {
  #url;
  #wasm;
  #turn = Promise.resolve();
  #onRead;
  #damaged = false;
  /** Everything read so far, for this page view. */
  bytes = 0;
  reads = 0;
  /** Size of the whole file, known after the first read. */
  size = 0;
  /** West, south, east, north. */
  bounds;

  /**
   * @param {string | URL} url Address of the road file. Its host must support byte ranges.
   * @param {{ wasm?: string | URL, onRead?: (roads: RoadFile, start: number, length: number) => void }} [options]
   *   onRead is called after every read, with the part of the file that was read.
   */
  static async open(url, options = {}) {
    const roads = new RoadFile();
    roads.#url = String(url);
    roads.#onRead = options.onRead ?? (() => {});
    const program = options.wasm ?? new URL("roadfile.wasm", import.meta.url);
    const [module, first] = await Promise.all([
      load(program).then((code) => WebAssembly.instantiate(code)),
      roads.#read(0, FIRST_READ),
    ]);
    roads.#wasm = module.instance.exports;
    let header = first;
    let answer = roads.#open(header);
    if (answer.header) {
      const rest = await roads.#read(header.length, answer.header - header.length);
      header = join([header, rest], header.length + rest.length);
      answer = roads.#open(header);
    }
    if (answer.error) throw new Error(`${url}: ${answer.error}`);
    const [south, west, north, east] = answer.bounds;
    roads.bounds = [west, south, east, north];
    return roads;
  }

  /**
   * @param {[number, number]} from
   * @param {[number, number]} to
   * @param {{ directions?: boolean, onLine?: (route: object) => void, signal?: AbortSignal }} [options]
   *   onLine is called early, with a simplified line, while the directions are still loading.
   */
  route(from, to, options = {}) {
    // The reader works on one route at a time.
    const result = this.#turn.then(() => this.#route(from, to, options));
    this.#turn = result.catch(() => {});
    return result;
  }

  async #route(from, to, options) {
    if (!this.#damaged) {
      try {
        return await this.#work(from, to, options);
      } catch (error) {
        if (!(error instanceof WebAssembly.RuntimeError)) throw error;
        // The reader stops at data that cannot be right, and cannot be used after that.
        this.#damaged = true;
      }
    }
    throw new Error("The road file is damaged.");
  }

  async #work(from, to, { directions = true, onLine, signal }) {
    const before = { bytes: this.bytes, reads: this.reads };
    let shown = false;
    for (;;) {
      signal?.throwIfAborted();
      const length = this.#wasm.route(from[0], from[1], to[0], to[1], directions ? 1 : 0);
      const answer = this.#answer(length);
      if (answer.error) throw new Error(answer.error);
      if (answer.noRoute) throw new NoRoute("There is no way to drive between these places.");
      if (answer.noRoadNear !== undefined) {
        throw new NoRoute("There is no road near this place.", answer.noRoadNear);
      }
      const route = answer.route && this.#finish(answer.route, before);
      if (!answer.need) return route;
      if (route && !shown) {
        shown = true;
        onLine?.(route);
      }
      const parts = await Promise.all(answer.need.map((r) => this.#read(...r, signal)));
      this.#put(parts);
      if (!this.#wasm.supply()) throw new Error("The road file changed while it was being read.");
    }
  }

  #finish(route, before) {
    const coordinates = new Array(route.line.length / 2);
    let lat = 0;
    let lon = 0;
    for (let i = 0; i < coordinates.length; i++) {
      lat += route.line[2 * i];
      lon += route.line[2 * i + 1];
      coordinates[i] = [lon / 1e5, lat / 1e5];
    }
    const { line, ...rest } = route;
    return {
      ...rest,
      coordinates,
      bytes: this.bytes - before.bytes,
      reads: this.reads - before.reads,
    };
  }

  async #read(start, length, signal) {
    const bytes = await load(this.#url, {
      headers: { Range: `bytes=${start}-${start + length - 1}` },
      // Without this, Chrome reads ranges of the same file one after the other.
      cache: "no-store",
      signal,
      // Only the first read may be longer than a small file.
      length: start > 0 ? length : undefined,
      check: (response) => {
        if (response.status === 200) return new Error("The host of the road file does not support byte ranges.");
        const total = Number(response.headers.get("Content-Range")?.split("/")[1]);
        if (total && this.size && this.size !== total) return new Error("The road file changed while it was being read.");
        if (total) this.size = total;
      },
      onBytes: (count) => (this.bytes += count),
    });
    this.reads += 1;
    this.#onRead(this, start, bytes.length);
    return bytes;
  }

  #open(header) {
    try {
      this.#put([header]);
      return this.#answer(this.#wasm.open_file());
    } catch (error) {
      if (error instanceof WebAssembly.RuntimeError) return { error: "The road file is damaged." };
      throw error;
    }
  }

  #put(parts) {
    const length = parts.reduce((sum, part) => sum + part.length, 0);
    let position = this.#wasm.buffer(length);
    const memory = new Uint8Array(this.#wasm.memory.buffer);
    for (const part of parts) {
      memory.set(part, position);
      position += part.length;
    }
  }

  #answer(length) {
    const bytes = new Uint8Array(this.#wasm.memory.buffer, this.#wasm.answer(), length);
    return JSON.parse(new TextDecoder().decode(bytes));
  }
}
