// Draws a road file as a grid of squares and colours the ones that were read.

const SQUARE = 4;
const STEP = SQUARE + 1;

export class Squares {
  #canvas;
  /** Per file: its size, and its reads as [first byte, byte after the last, read for the current route?]. */
  #files = {};
  #shown = "";
  #waiting = false;

  /** @param {HTMLCanvasElement} canvas Its CSS size decides how many squares there are. */
  constructor(canvas) {
    this.#canvas = canvas;
    new ResizeObserver(() => this.draw()).observe(canvas);
  }

  /** Bytes per square, or 0 while that is unknown. */
  get each() {
    const { columns, rows } = this.#grid();
    return columns * rows ? this.#file(this.#shown).size / (columns * rows) : 0;
  }

  #file(name) {
    return (this.#files[name] ??= { size: 0, reads: [] });
  }

  add(name, start, length, size) {
    const file = this.#file(name);
    file.size = size;
    file.reads.push([start, start + length, true]);
    this.draw();
  }

  /** Changes which file is drawn. */
  show(name) {
    this.#shown = name;
    this.draw();
  }

  /** Everything read until now belongs to the past. */
  settle() {
    for (const { reads } of Object.values(this.#files)) for (const read of reads) read[2] = false;
    this.draw();
  }

  draw() {
    if (this.#waiting) return;
    this.#waiting = true;
    requestAnimationFrame(() => {
      this.#waiting = false;
      this.#paint();
    });
  }

  #grid() {
    const { clientWidth, clientHeight } = this.#canvas;
    return { columns: Math.floor((clientWidth + 1) / STEP), rows: Math.floor((clientHeight + 1) / STEP) };
  }

  #paint() {
    const { columns, rows } = this.#grid();
    const count = columns * rows;
    if (!count) return;
    const state = new Uint8Array(count);
    const { size, reads } = this.#file(this.#shown);
    if (size) {
      for (const [start, end, now] of reads) {
        const last = Math.min(count - 1, Math.floor(((end - 1) / size) * count));
        for (let i = Math.floor((start / size) * count); i <= last; i++) state[i] = Math.max(state[i], now ? 2 : 1);
      }
    }
    const scale = devicePixelRatio || 1;
    this.#canvas.width = Math.round(this.#canvas.clientWidth * scale);
    this.#canvas.height = Math.round(this.#canvas.clientHeight * scale);
    const style = getComputedStyle(this.#canvas);
    const colours = ["--unread", "--before", "--now"].map((name) => style.getPropertyValue(name));
    const context = this.#canvas.getContext("2d");
    context.scale(scale, scale);
    state.forEach((kind, i) => {
      context.fillStyle = colours[kind];
      context.fillRect((i % columns) * STEP, Math.floor(i / columns) * STEP, SQUARE, SQUARE);
    });
  }
}
