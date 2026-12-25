// Measures how long a visitor waits, in a real browser with nothing cached for any route.
//
//   node tests/speed.mjs <address of the page> <pairs.json> <region> [CPU slowdown]
//
// Start the server with a delay and a speed limit to imitate a slow connection.

import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const [address, file, region, slow = "1"] = process.argv.slice(2);
const pairs = JSON.parse(readFileSync(file))[region];
const profile = mkdtempSync(join(tmpdir(), "roadfile-chrome-"));
const chrome = spawn(
  process.env.CHROME ?? "google-chrome",
  ["--headless=new", `--user-data-dir=${profile}`, "--remote-debugging-port=0", "--no-first-run", "--disable-extensions", "about:blank"],
  { stdio: ["ignore", "ignore", "pipe"] },
);
const endpoint = await new Promise((resolve) => {
  let text = "";
  chrome.stderr.on("data", (data) => {
    text += data;
    const found = /DevTools listening on (ws:\S+)/.exec(text);
    if (found) resolve(found[1]);
  });
});
const base = endpoint.replace("ws:", "http:").replace(/\/devtools.*/, "");
const target = await (await fetch(`${base}/json/new?about:blank`, { method: "PUT" })).json();
const socket = new WebSocket(target.webSocketDebuggerUrl);
await new Promise((resolve) => (socket.onopen = resolve));
const waiting = new Map();
let id = 0;
socket.onmessage = ({ data }) => {
  const message = JSON.parse(data);
  if (message.id) waiting.get(message.id)(message);
};
const send = (method, params = {}) =>
  new Promise((resolve) => {
    waiting.set(++id, resolve);
    socket.send(JSON.stringify({ id, method, params }));
  });

/** Runs in the browser. */
async function measure(pairs, region) {
  const { RoadFile } = await import("/roadfile.js");
  const rows = [];
  for (const { group, from, to } of pairs) {
    try {
      const began = performance.now();
      const roads = await RoadFile.open(`/data/${region}.road`);
      const opened = performance.now();
      let line;
      const route = await roads.route(from, to, { onLine: () => (line ??= performance.now()) });
      const done = performance.now();
      // Everything is in memory now, so this is one round of pure computing.
      await roads.route(from, to);
      rows.push({
        group,
        open: opened - began,
        line: (line ?? done) - opened,
        full: done - opened,
        compute: performance.now() - done,
        reads: route.reads + 1,
        bytes: roads.bytes,
      });
    } catch (error) {
      rows.push({ group, error: String(error) });
    }
  }
  return rows;
}

try {
  // An empty page on the same host is enough: the background map is not part of this.
  await send("Page.navigate", { url: new URL("icon.svg", address).href });
  await new Promise((resolve) => setTimeout(resolve, 1500));
  await send("Emulation.setCPUThrottlingRate", { rate: Number(slow) });
  const expression = `(${measure})(${JSON.stringify(pairs)}, ${JSON.stringify(region)})`;
  const { result } = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
  if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description);
  const rows = result.result.value;
  const good = rows.filter((r) => !r.error);
  const median = (list) => list.toSorted((a, b) => a - b)[Math.floor(list.length / 2)];
  console.log(`${good.length} of ${rows.length} routes, CPU slowed ${slow}x. Seconds: median (worst)`);
  for (const group of [...new Set(good.map((r) => r.group)), "all"]) {
    const mine = good.filter((r) => group === "all" || r.group === group);
    const values = (key) => mine.map((r) => r[key]);
    const time = (key) => `${(median(values(key)) / 1000).toFixed(2)} (${(Math.max(...values(key)) / 1000).toFixed(2)})`;
    console.log(
      `${group.padEnd(10)} open file ${time("open")} | line ${time("line")} | directions ${time("full")} | computing ${time("compute")}` +
        ` | reads ${median(values("reads"))} (${Math.max(...values("reads"))}) | ${(median(values("bytes")) / 1e6).toFixed(2)} MB`,
    );
  }
  for (const r of rows.filter((r) => r.error)) console.log(r.group, r.error);
} finally {
  chrome.kill();
  await new Promise((resolve) => setTimeout(resolve, 500));
  rmSync(profile, { recursive: true, force: true });
}
