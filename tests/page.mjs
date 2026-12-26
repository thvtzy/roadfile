// Tests the demo page in a real browser, with a temporary profile.
//
//   node tests/page.mjs <address of the page> <folder for screenshots> [views | links | trouble]
//
// Without the last word it runs all three parts. They can also run at the same time.
//
// Needs Google Chrome or Chromium (set CHROME to its path) and nothing else.

import { spawn } from "node:child_process";
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const [address, shots, only] = process.argv.slice(2);
mkdirSync(shots, { recursive: true });
const profile = mkdtempSync(join(tmpdir(), "roadfile-chrome-"));
const chrome = spawn(process.env.CHROME ?? "google-chrome", [
  "--headless=new", `--user-data-dir=${profile}`, "--remote-debugging-port=0", "--no-first-run",
  "--no-default-browser-check", "--disable-extensions", "--use-angle=swiftshader", "--enable-unsafe-swiftshader", "about:blank",
], { stdio: ["ignore", "ignore", "pipe"] });

const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
let failures = 0;
function check(what, ok, detail = "") {
  if (!ok) failures++;
  console.log(`${ok ? "ok  " : "FAIL"} ${what}${detail ? ` (${detail})` : ""}`);
}

const endpoint = await new Promise((resolve, reject) => {
  let text = "";
  chrome.stderr.on("data", (data) => {
    text += data;
    const found = /DevTools listening on (ws:\S+)/.exec(text);
    if (found) resolve(found[1]);
  });
  chrome.on("exit", () => reject(new Error(`Chrome stopped: ${text}`)));
});

/** One browser tab, with everything it logged and requested. */
async function openTab(size, { dark = false, slow = 0, delay = 0, block = [] } = {}) {
  const base = endpoint.replace("ws:", "http:").replace(/\/devtools.*/, "");
  const target = await (await fetch(`${base}/json/new?about:blank`, { method: "PUT" })).json();
  const socket = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((resolve) => (socket.onopen = resolve));
  const tab = { problems: [], requests: [], base };
  const waiting = new Map();
  let id = 0;
  socket.onmessage = ({ data }) => {
    const message = JSON.parse(data);
    if (message.id) {
      const { resolve, reject } = waiting.get(message.id);
      waiting.delete(message.id);
      return message.error ? reject(new Error(message.error.message)) : resolve(message.result);
    }
    const { method, params } = message;
    if (method === "Runtime.exceptionThrown") tab.problems.push(params.exceptionDetails.exception?.description ?? params.exceptionDetails.text);
    if (method === "Log.entryAdded" && params.entry.level === "error") tab.problems.push(`${params.entry.text} ${params.entry.url ?? ""}`);
    if (method === "Runtime.consoleAPICalled" && params.type === "error") tab.problems.push(params.args.map((a) => a.value ?? a.description).join(" "));
    if (method === "Fetch.requestPaused") tab.onPaused(params);
    if (method === "Network.requestWillBeSent") tab.requests.push({ url: params.request.url, range: params.request.headers.Range });
  };
  tab.send = (method, params = {}) => new Promise((resolve, reject) => {
    waiting.set(++id, { resolve, reject });
    socket.send(JSON.stringify({ id, method, params }));
  });
  tab.run = async (expression) => {
    const { result, exceptionDetails } = await tab.send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
    return result.value;
  };
  tab.until = async (expression, limit = 20_000) => {
    const began = performance.now();
    while (performance.now() - began < limit) {
      if (await tab.run(expression).catch(() => false)) return performance.now() - began;
      await wait(20);
    }
    return Infinity;
  };
  tab.click = async (x, y) => {
    for (const type of ["mouseMoved", "mousePressed", "mouseReleased"]) {
      await tab.send("Input.dispatchMouseEvent", { type, x, y, button: type === "mouseMoved" ? "none" : "left", clickCount: 1 });
    }
  };
  tab.shot = async (name) => {
    const { data } = await tab.send("Page.captureScreenshot", { format: "png" });
    writeFileSync(join(shots, `${name}.png`), Buffer.from(data, "base64"));
  };
  /** Number of pixels in the colour of the route, outside the panel. */
  tab.blue = async () => {
    const clip = size.mobile ? { x: 0, y: 0, width: 330, height: 380, scale: 1 } : { x: 400, y: 0, width: 830, height: 740, scale: 1 };
    const { data } = await tab.send("Page.captureScreenshot", { format: "png", clip });
    return tab.run(`(async () => {
      const image = await createImageBitmap(new Blob([Uint8Array.from(atob("${data}"), (c) => c.charCodeAt(0))]));
      const canvas = new OffscreenCanvas(image.width, image.height).getContext("2d");
      canvas.drawImage(image, 0, 0);
      const { data } = canvas.getImageData(0, 0, image.width, image.height);
      const near = (i, [r, g, b]) => Math.abs(data[i] - r) + Math.abs(data[i + 1] - g) + Math.abs(data[i + 2] - b) < 30;
      let count = 0;
      for (let i = 0; i < data.length; i += 4) if (near(i, ${dark ? "[106, 176, 255]" : "[21, 101, 216]"})) count++;
      return count;
    })()`);
  };
  tab.close = () => fetch(`${base}/json/close/${target.id}`).then(() => socket.close());
  for (const domain of ["Page", "Runtime", "Log", "Network"]) await tab.send(`${domain}.enable`);
  await tab.send("Emulation.setDeviceMetricsOverride", { ...size, deviceScaleFactor: size.mobile ? 2 : 1 });
  await tab.send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: dark ? "dark" : "light" }, { name: "prefers-reduced-motion", value: "reduce" }] });
  if (slow) await tab.send("Emulation.setCPUThrottlingRate", { rate: slow });
  if (delay) await tab.send("Network.emulateNetworkConditions", { offline: false, latency: delay, downloadThroughput: 1.25e6, uploadThroughput: 1.25e6 });
  if (block.length) await tab.send("Network.setBlockedURLs", { urls: block });
  return tab;
}

const DESKTOP = { width: 1280, height: 800, mobile: false };
const PHONE = { width: 390, height: 844, mobile: true };
const ready = `document.getElementById("panel").dataset.state === "choose"`;
const done = `document.querySelectorAll("#legs li").length > 1 && !/^(Working|Menghitung)/.test(document.getElementById("status").textContent)`;
const text = (id) => `document.getElementById("${id}").textContent`;
const wide = `document.documentElement.scrollWidth > innerWidth`;

/** The page as people see it, on several screens. */
async function views() {
  for (const [name, size, dark, query] of [
    ["desktop", DESKTOP, false, "?lang=en"],
    ["phone", PHONE, false, "?lang=en"],
    ["dark", DESKTOP, true, "?lang=en"],
    ["kalimantan", DESKTOP, false, "?region=east-kalimantan&lang=id"],
    ["kalimantan-phone", PHONE, false, "?region=east-kalimantan&lang=id"],
  ]) {
    console.log(`\n${name}`);
    const tab = await openTab(size, { dark });
    await tab.send("Page.navigate", { url: address + query });
    check("opens the road file", (await tab.until(ready)) < Infinity);
    check("the map appears", (await tab.until(`!!document.querySelector("#map canvas")`)) < Infinity);
    await wait(2500);
    await tab.shot(`${name}-1-start`);
    check("nothing is wider than the screen", !(await tab.run(wide)));
    await tab.run(`document.querySelector(".examples button").click()`);
    check("example route appears", (await tab.until(done)) < Infinity, await tab.run(`${text("time")} + ", " + ${text("distance")}`));
    await wait(2500);
    await tab.shot(`${name}-2-route`);
    console.log(`     ${await tab.run(text("proof"))}`);
    check("nothing is wider than the screen", !(await tab.run(wide)));
    await tab.run(`document.querySelectorAll("#legs button")[2].click()`);
    await wait(2500);
    await tab.shot(`${name}-3-turn`);
    check("the route is clearly visible on the map", (await tab.blue()) > 1500, `${await tab.blue()} pixels in its colour`);
    await tab.run(`document.getElementById("clear").click()`);
    check("clear goes back to the start", await tab.run(ready));
    // Two clicks on the open part of the map.
    const [a, b] = size.mobile ? [[150, 200], [230, 330]] : [[760, 250], [820, 560]];
    await tab.click(...a);
    await tab.until(`${text("status")} !== ""`, 3000);
    check("asks for the second place", /^(Now click|Sekarang klik)/.test(await tab.run(text("status"))), await tab.run(text("status")));
    await tab.click(...b);
    check("two clicks give a route", (await tab.until(done)) < Infinity, await tab.run(`${text("time")} + ", " + ${text("distance")} + ", " + location.hash`));
    const hosts = [...new Set(tab.requests.map((r) => r.url).filter((u) => u.startsWith("http")).map((u) => new URL(u).host))];
    check("only its own host and the background map are contacted", hosts.every((h) => h === new URL(address).host || h === "tiles.openfreemap.org"), hosts.join(", "));
    check("no errors in the console", tab.problems.length === 0, tab.problems.slice(0, 3).join(" | "));
    await tab.close();
  }
}

/** Addresses that lead to a route, or to an explanation. */
async function links() {
  console.log("\nlinks");
  let tab = await openTab(DESKTOP, { block: ["*openfreemap*"] });
  await tab.send("Page.navigate", { url: `${address}?lang=en` });
  await tab.until(ready);
  await tab.run(`document.querySelector(".examples button").click()`);
  check("routes work without the background map", (await tab.until(done)) < Infinity);
  await wait(800);
  await tab.shot("no-background");
  await tab.close();

  for (const [what, hash, expected] of [
    ["a shared link opens its route", "#-8.61000,41.15000;-7.93000,37.02000", null],
    ["a place in the sea is explained", "#-12.50000,39.00000;-7.93000,37.02000", "no road near the start"],
    ["a place far from any road is pointed out", "#-8.99000,38.75000;-7.93000,37.02000", "nearest road is"],
    ["roads without a connection are pointed out", "#-8.20000,41.80000;-7.93000,37.02000", "not connected to the main road network"],
    ["an island is explained", "#-16.91000,32.65000;-7.93000,37.02000", "no way to drive"],
    ["a damaged link is ignored", "#hello;world", ""],
    ["a link to a place that cannot exist is ignored", "#-8.61000,95.00000;-7.93000,37.02000", ""],
  ]) {
    tab = await openTab(DESKTOP);
    await tab.send("Page.navigate", { url: `${address}?lang=en${hash}` });
    if (expected === null) check(what, (await tab.until(done)) < Infinity);
    else {
      await tab.until(`(${ready} || ${done}) && !${text("status")}.startsWith("Working")`);
      const status = await tab.run(text("status"));
      check(what, expected === "" ? status === "" : status.includes(expected), status);
    }
    await tab.close();
  }

  tab = await openTab(DESKTOP);
  await tab.send("Page.navigate", { url: `${address}?lang=en#-8.61000,41.15000;-7.93000,37.02000` });
  await tab.until(done);
  const first = await tab.run(text("time"));
  await tab.run(`location.hash = "#-9.13930,38.72230;-8.93950,37.00860"`);
  check("another link in the same tab opens its route", (await tab.until(`${done} && ${text("time")} !== "${first}"`)) < Infinity, `${first}, then ${await tab.run(text("time"))}`);
  await tab.send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: "dark" }] });
  await wait(3000);
  await tab.shot("switched-to-dark");
  check("the route stays when the page turns dark", (await tab.run(`document.querySelectorAll("#legs li").length`)) > 1 && tab.problems.length === 0, tab.problems.join(" | "));
  await tab.close();
}

/** Slow, missing and damaged things, and the keyboard. */
async function trouble() {
  console.log("\ntrouble");
  let tab = await openTab(DESKTOP, { block: ["*.road"] });
  await tab.send("Page.navigate", { url: `${address}?lang=en` });
  await tab.until(ready);
  check("a road file that cannot be read is explained", (await tab.run(text("status"))).includes("could not be opened"), await tab.run(text("status")));
  await tab.send("Network.setBlockedURLs", { urls: [] });
  await tab.run(`document.querySelector(".examples button").click()`);
  check("the next route tries to open it again", (await tab.until(done)) < Infinity);
  await tab.close();

  tab = await openTab(DESKTOP);
  let release;
  tab.onPaused = ({ requestId }) => (release = () => tab.send("Fetch.continueRequest", { requestId }));
  await tab.send("Fetch.enable", { patterns: [{ urlPattern: "*maplibre-gl.mjs" }] });
  await tab.send("Page.navigate", { url: `${address}?lang=en#-8.61000,41.15000;-7.93000,37.02000` });
  check("a route appears before the map library has arrived", (await tab.until(done)) < Infinity && !(await tab.run(`!!document.querySelector("#map canvas")`)));
  await release();
  await tab.until(`document.querySelectorAll(".pin").length === 2`);
  await wait(3000);
  check("the map then shows that route", (await tab.blue()) > 1500, `${await tab.blue()} pixels in its colour`);
  await tab.close();

  tab = await openTab(DESKTOP, { block: ["*maplibre-gl.mjs"] });
  await tab.send("Page.navigate", { url: `${address}?lang=en` });
  await tab.until(ready);
  await tab.run(`document.querySelector(".examples button").click()`);
  check("routes work when the map library cannot be loaded", (await tab.until(done)) < Infinity && (await tab.until(`${text("map")}.includes("could not be loaded")`)) < Infinity);
  await tab.close();

  for (const [name, size] of [["keyboard", DESKTOP], ["keyboard-narrow", { ...PHONE, mobile: false }]]) {
    tab = await openTab(size);
    await tab.send("Page.navigate", { url: `${address}?lang=en` });
    await tab.until(`${ready} && !!document.querySelector("#map canvas")`);
    await wait(2500);
    const key = async (key, code) => {
      for (const type of ["keyDown", "keyUp"]) await tab.send("Input.dispatchKeyEvent", { type, key, code: key, windowsVirtualKeyCode: code });
      await wait(400);
    };
    for (let i = 0; i < 20 && !(await tab.run(`document.activeElement.matches("#map canvas")`)); i++) await key("Tab", 9);
    check(`${name}: the cross appears`, await tab.run(`getComputedStyle(document.querySelector(".aim")).display === "block"`));
    await key("Enter", 13);
    await key("ArrowUp", 38);
    await tab.shot(name);
    await key("Enter", 13);
    check(`${name}: two places give a route`, (await tab.until(done)) < Infinity, await tab.run(`${text("time")} + ", " + location.hash`));
    await tab.close();
  }

  tab = await openTab(DESKTOP);
  let held = 0;
  // Two of the reads for the route never get an answer.
  tab.onPaused = ({ requestId, request }) => {
    if (!/=0-/.test(request.headers.Range) && held < 2 && ++held) return;
    tab.send("Fetch.continueRequest", { requestId });
  };
  await tab.send("Fetch.enable", { patterns: [{ urlPattern: "*.road" }] });
  await tab.send("Page.navigate", { url: `${address}?lang=en#-8.61000,41.15000;-7.93000,37.02000` });
  const waited = await tab.until(done, 30_000);
  check("reads that never get an answer are tried again", waited < Infinity && held === 2, `${(waited / 1000).toFixed(1)} s`);
  await tab.close();

  tab = await openTab(DESKTOP);
  await tab.send("Page.addScriptToEvaluateOnNewDocument", {
    source: `const get = HTMLCanvasElement.prototype.getContext;
      HTMLCanvasElement.prototype.getContext = function (kind, ...rest) { return /webgl/.test(kind) ? null : get.call(this, kind, ...rest); };`,
  });
  await tab.send("Page.navigate", { url: `${address}?lang=en` });
  await tab.until(ready);
  await tab.run(`document.querySelector(".examples button").click()`);
  check("routes work in a browser without WebGL", (await tab.until(done)) < Infinity && (await tab.until(`${text("map")}.includes("WebGL2")`)) < Infinity, await tab.run(text("map")));
  await tab.shot("no-webgl");
  await tab.close();
}

const all = { views, links, trouble };
try {
  if (only && !all[only]) throw new Error(`There is no part called ${only}.`);
  for (const part of only ? [all[only]] : Object.values(all)) await part();
} finally {
  chrome.kill();
  await wait(500);
  rmSync(profile, { recursive: true, force: true });
}
console.log(failures ? `\n${failures} checks failed` : "\nall checks passed");
process.exit(failures ? 1 : 0);
