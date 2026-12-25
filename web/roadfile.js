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
      WebAssembly.instantiateStreaming(fetch(program)),
      roads.#read(0, FIRST_READ),
    ]);
    roads.#wasm = module.instance.exports;
    let header = first;
    let answer = roads.#open(header);
    if (answer.header) {
      const rest = await roads.#read(header.length, answer.header - header.length);
      const all = new Uint8Array(header.length + rest.length);
      all.set(header);
      all.set(rest, header.length);
      header = all;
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
    for (let attempt = 1; ; attempt++) {
      try {
        // Without "no-store", Chrome reads ranges of the same file one after the other.
        const response = await fetch(this.#url, {
          headers: { Range: `bytes=${start}-${start + length - 1}` },
          cache: "no-store",
          signal,
        });
        if (response.status === 200) {
          await response.body?.cancel();
          throw Object.assign(new Error("The host of the road file does not support byte ranges."), { final: true });
        }
        if (response.status !== 206) {
          const final = response.status < 500 && response.status !== 429;
          throw Object.assign(new Error(`The road file could not be read (HTTP ${response.status}).`), { final });
        }
        const total = Number(response.headers.get("Content-Range")?.split("/")[1]);
        if (total) {
          if (this.size && this.size !== total) {
            throw Object.assign(new Error("The road file changed while it was being read."), { final: true });
          }
          this.size = total;
        }
        const bytes = new Uint8Array(await response.arrayBuffer());
        // Only the first read may be longer than a small file.
        if (bytes.length !== length && start > 0) throw new Error("The road file could not be read completely.");
        this.bytes += bytes.length;
        this.reads += 1;
        this.#onRead(this, start, bytes.length);
        return bytes;
      } catch (error) {
        if (signal?.aborted || error.final || attempt === ATTEMPTS) throw error;
        await pause(300 * attempt);
      }
    }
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
