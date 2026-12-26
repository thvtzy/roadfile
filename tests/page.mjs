// Tests the demo page in a real browser, with a temporary profile.
//
//   node tests/page.mjs <address of the page> <folder for screenshots> [views | links | vehicles | trouble | search | offline | update | nomap]
//
// Without the last word it runs all parts. They can also run at the same time.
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
  await tab.send("Emulation.setFocusEmulationEnabled", { enabled: true });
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

/** Changing between car and motorbike. */
async function vehicles() {
  console.log("\nvehicles");
  const vehicle = (kind) => `document.querySelector('#vehicles [value="${kind}"]')`;
  const names = `[...document.querySelectorAll("#legs li")].map((li) => li.innerText).join(" ")`;
  for (const [name, size] of [["vehicles", DESKTOP], ["vehicles-phone", PHONE]]) {
    const tab = await openTab(size);
    await tab.send("Page.navigate", { url: `${address}?region=east-kalimantan&lang=id` });
    await tab.until(ready);
    check(`${name}: starts with the car`, await tab.run(`${vehicle("car")}.getAttribute("aria-pressed") === "true"`));
    await tab.run(`document.querySelector(".examples button").click()`);
    await tab.until(done);
    const car = await tab.run(text("time"));
    check(`${name}: the car takes the toll road`, /Jalan Tol/.test(await tab.run(names)), car);
    await tab.run(`${vehicle("motorcycle")}.click()`);
    check(`${name}: the motorbike gets a route of its own`, (await tab.until(`${done} && ${text("time")} !== "${car}"`)) < Infinity && !/Jalan Tol/.test(await tab.run(names)), await tab.run(`${text("time")} + ", " + ${text("ends")} + ", " + ${text("proof")}`));
    await wait(2000);
    await tab.shot(`${name}-route`);
    check(`${name}: nothing is wider than the screen`, !(await tab.run(wide)));
    check(`${name}: both names fit`, await tab.run(`[...document.querySelectorAll("#ends button")].every((button) => button.scrollWidth <= button.clientWidth)`));
    check(`${name}: the address says so`, await tab.run(`location.search.includes("by=motorcycle") && location.hash.length > 10`), await tab.run("location.href"));
    await tab.send("Page.reload");
    await tab.until(`!${text("time")}`, 2000);
    check(`${name}: the link leads to the same route`, (await tab.until(`${done} && !/Jalan Tol/.test(${names})`)) < Infinity && (await tab.run(`${vehicle("motorcycle")}.getAttribute("aria-pressed") === "true"`)));
    await tab.run(`${vehicle("car")}.click()`);
    check(`${name}: and back`, (await tab.until(`${done} && ${text("time")} === "${car}"`)) < Infinity);
    await tab.run(`document.getElementById("clear").click()`);
    await wait(500);
    await tab.shot(`${name}-start`);
    check(`${name}: no errors in the console`, tab.problems.length === 0, tab.problems.join(" | "));
    await tab.close();
  }
  const tab = await openTab(DESKTOP);
  await tab.send("Page.navigate", { url: `${address}?lang=en&by=motorcycle` });
  await tab.until(ready);
  check("an area with one vehicle has no choice", await tab.run(`document.getElementById("vehicles").hidden`));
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

/** Choosing places by name, and by where the visitor is. */
async function search() {
  console.log("\nsearch");
  const type = async (tab, words) => {
    await tab.send("Input.insertText", { text: words });
    await tab.until(`document.getElementById("panel").classList.contains("listing")`, 5000);
  };
  const press = async (tab, key, windowsVirtualKeyCode) => {
    for (const type of ["keyDown", "keyUp"]) await tab.send("Input.dispatchKeyEvent", { type, key, code: key, windowsVirtualKeyCode });
  };
  const options = `[...document.querySelectorAll("#found li")].map((li) => li.innerText.replace("\\n", ": ")).join(" | ")`;
  const focused = `document.activeElement.id`;
  for (const [name, size, dark] of [["search", DESKTOP, false], ["search-phone", PHONE, false], ["search-dark", PHONE, true]]) {
    const tab = await openTab(size, { dark });
    await tab.send("Page.navigate", { url: `${address}?region=east-kalimantan&lang=id` });
    await tab.until(ready);
    await tab.until(`!!document.querySelector("#map canvas")`);
    await wait(1500);
    await tab.shot(`${name}-1-start`);
    await tab.run(`document.getElementById("from").focus()`);
    await type(tab, "bandara sepinggan");
    check(`${name}: finds an airport by a common word`, /Sepinggan: Bandara dekat Balikpapan/.test(await tab.run(options)), await tab.run(options));
    await press(tab, "Enter", 13);
    check(`${name}: goes on to the destination`, (await tab.run(focused)) === "to");
    await type(tab, "sama");
    check(`${name}: lists a city first and once`, /^Samarinda: Kota \|/.test(await tab.run(options)) && !/\| Samarinda: Kota( |$)/.test(await tab.run(options)), await tab.run(options));
    await tab.shot(`${name}-2-list`);
    check(`${name}: nothing is wider than the screen`, !(await tab.run(wide)));
    const [x, y] = await tab.run(`(() => { const box = document.querySelector("#found li").getBoundingClientRect(); return [box.x + 60, box.y + 12]; })()`);
    await tab.click(x, y);
    check(`${name}: a click on a name gives the route`, (await tab.until(done)) < Infinity, await tab.run(`${text("time")} + ", " + ${text("ends")}`));
    await wait(1500);
    await tab.shot(`${name}-3-route`);
    await tab.run(`document.querySelectorAll("#ends button")[1].click()`);
    check(`${name}: the destination can be changed`, (await tab.run(focused)) === "to" && (await tab.run(`document.getElementById("from").value`)).includes("Sepinggan"));
    await type(tab, "xyzq");
    check(`${name}: an unknown name is explained`, /tidak ditemukan/.test(await tab.run(options)));
    await press(tab, "Escape", 27);
    check(`${name}: escape ends the search`, await tab.run(`document.getElementById("found").hidden && document.getElementById("to").value === ""`));
    check(`${name}: no errors in the console`, tab.problems.length === 0, tab.problems.join(" | "));
    await tab.close();
  }

  {
    const tab = await openTab(PHONE);
    await tab.send("Browser.grantPermissions", { permissions: ["geolocation"], origin: new URL(address).origin });
    await tab.send("Emulation.setGeolocationOverride", { latitude: -0.5, longitude: 117.15, accuracy: 20 });
    await tab.send("Page.navigate", { url: `${address}?region=east-kalimantan&lang=id` });
    await tab.until(`${ready} && !!document.querySelector("#map canvas")`);
    await tab.run(`document.getElementById("to").focus()`);
    await tab.until(`document.querySelectorAll("#found li").length === 2`, 3000);
    check("an empty field offers the location and the map", (await tab.run(options)) === "Pakai lokasiku sekarang | Pilih di peta", await tab.run(options));
    await tab.shot("search-ways");
    await tab.run(`document.querySelectorAll("#found li")[1].click()`);
    await wait(1500);
    await tab.click(150, 200);
    check("the map then sets the destination", (await tab.until(`document.getElementById("to").value === "Titik di peta" && !document.getElementById("from").value`)) < Infinity, await tab.run(text("status")));
    await tab.run(`document.getElementById("from").focus()`);
    await tab.until(`document.querySelectorAll("#found li").length === 2`, 3000);
    await tab.run(`document.querySelectorAll("#found li")[0].click()`);
    check("and the location the start", (await tab.until(done)) < Infinity, await tab.run(text("ends")));
    await tab.run(`document.querySelectorAll("#ends button")[1].click()`);
    for (const [words, expected] of [["masjid", /^(.*?: Masjid dekat [^|]*Samarinda( \| |$)){7}/], ["jl pahlawan", /^Jalan Pahlawan.*: Jalan dekat .*Samarinda/], ["spbu", /SPBU dekat .*Samarinda/], ["pasar", /^(.*?: Pasar dekat [^|]*Samarinda( \| |$)){7}/]]) {
      await tab.run(`document.getElementById("to").value = ""`);
      await type(tab, words);
      await wait(300);
      check(`"${words}" takes the place of the other choices`, !(await tab.run(options)).includes("Pilih di peta"));
      check(`"${words}" finds what is close to the start`, expected.test(await tab.run(options)), await tab.run(options));
      if (words === "masjid") await tab.shot("search-near");
    }
    check("no errors in the console", tab.problems.length === 0, tab.problems.join(" | "));
    await tab.close();
  }

  for (const [what, place, expected] of [
    ["the location of the visitor becomes the start", { latitude: -0.5, longitude: 117.15, accuracy: 20 }, `document.getElementById("from").value === "My location"`],
    ["a visitor who is somewhere else is told so", { latitude: 52, longitude: 13, accuracy: 20 }, `${text("status")}.includes("outside the area")`],
    ["a location that is not available is explained", undefined, `${text("status")}.includes("not available")`],
  ]) {
    const tab = await openTab(PHONE);
    if (place) await tab.send("Browser.grantPermissions", { permissions: ["geolocation"], origin: new URL(address).origin });
    else await tab.send("Browser.setPermission", { permission: { name: "geolocation" }, setting: "denied", origin: new URL(address).origin });
    if (place) await tab.send("Emulation.setGeolocationOverride", place);
    await tab.send("Page.navigate", { url: `${address}?region=east-kalimantan&lang=en` });
    await tab.until(ready);
    await tab.run(`document.getElementById("here").click()`);
    check(what, (await tab.until(expected, 18_000)) < Infinity);
    await tab.close();
  }

  const tab = await openTab(DESKTOP, { block: ["*places*"] });
  await tab.send("Page.navigate", { url: `${address}?lang=en` });
  await tab.until(ready);
  await tab.run(`document.getElementById("from").focus()`);
  check("missing names are explained", (await tab.until(`${text("status")}.includes("could not be loaded")`)) < Infinity);
  await tab.close();
}

// For the two parts about saving an area.
const box = `document.getElementById("offline").innerText.replace("\\n", " ")`;
const pressSave = (tab, i = 0) => tab.run(`document.querySelectorAll("#offline button")[${i}].click()`);
const stores = `caches.keys().then((names) => names.join(" "))`;
const parts = `caches.keys().then(async (names) => {
  let count = 0;
  for (const name of names.filter((name) => name.startsWith("roadfile-roads-"))) count += (await (await caches.open(name)).keys()).length;
  return count;
})`;
const query = "?region=east-kalimantan&lang=en";
/** Cuts off a tab, its workers and the service worker, which all have connections of their own. */
const cut = async (tab, off) => {
  const conditions = { offline: off, latency: 0, downloadThroughput: -1, uploadThroughput: -1 };
  // The browser stops service workers that have nothing to do, and one that is stopped cannot be cut off.
  await tab.run(`fetch("style.css").then(() => true)`);
  await tab.send("Network.emulateNetworkConditions", conditions);
  for (const target of await (await fetch(`${tab.base}/json/list`)).json()) {
    if (target.type !== "service_worker") continue;
    const socket = new WebSocket(target.webSocketDebuggerUrl);
    await new Promise((resolve) => (socket.onopen = resolve));
    const answered = new Promise((resolve) => (socket.onmessage = ({ data }) => JSON.parse(data).id === 2 && resolve()));
    socket.send(JSON.stringify({ id: 1, method: "Network.enable" }));
    socket.send(JSON.stringify({ id: 2, method: "Network.emulateNetworkConditions", params: conditions }));
    await answered;
    // The conditions end with the connection, so this one stays open.
  }
};
const drive = async (tab, what) => {
  await tab.run(`document.querySelector(".examples button").click()`);
  const took = await tab.until(done);
  check(what, took < Infinity, `${took.toFixed(0)} ms, ${await tab.run(`${text("time")} + ", " + ${text("status")}`)}`);
};

/** Saving an area, and using it without internet. */
async function offline() {
  console.log("\noffline");
  let tab = await openTab(PHONE);
  await tab.send("Page.navigate", { url: address + query });
  await tab.until(`${ready} && ${box} !== ""`);
  check("offers to save the area", /^Save East Kalimantan .*18 MB/.test(await tab.run(box)), await tab.run(box));
  check("stores nothing before that", (await tab.run(stores)) === "" && !(await tab.run(`navigator.serviceWorker.getRegistration().then(Boolean)`)));

  await tab.send("Network.emulateNetworkConditions", { offline: false, latency: 20, downloadThroughput: 1.5e6, uploadThroughput: 1.5e6 });
  await pressSave(tab);
  check("shows how far it is", (await tab.until(`/Saving… [1-9]/.test(${box})`)) < Infinity, await tab.run(box));
  await tab.shot("offline-1-saving");
  await pressSave(tab);
  check("cancelling leaves nothing behind", (await tab.until(`/^Save East/.test(${box})`)) < Infinity && (await tab.run(stores)) === "", await tab.run(stores));

  await pressSave(tab);
  await tab.until(`${parts}.then((count) => count >= 3)`);
  await tab.send("Network.setBlockedURLs", { urls: ["*.road*"] });
  check("an interruption is explained", (await tab.until(`${text("status")}.startsWith("Not saved completely")`)) < Infinity, `${await tab.run(text("status"))} / ${await tab.run(box)}`);
  await tab.shot("offline-2-interrupted");
  await tab.send("Network.setBlockedURLs", { urls: [] });
  await tab.send("Page.reload");
  check("the next visit can continue", (await tab.until(`/ is saved. Continue Remove/.test(${box}.replaceAll("\\n", " "))`)) < Infinity, await tab.run(box));
  const before = await tab.run(parts);
  await tab.send("Network.emulateNetworkConditions", { offline: false, latency: 0, downloadThroughput: -1, uploadThroughput: -1 });
  tab.requests.length = 0;
  await pressSave(tab);
  const took = await tab.until(`${box}.startsWith("Saved")`, 90_000);
  const loaded = tab.requests.filter(({ url }) => url.includes(".road?fresh")).length;
  check("it saves only what was missing", took < Infinity && before >= 3 && loaded === 1 + 15 - before, `${(took / 1000).toFixed(1)} s, ${before} parts before, ${loaded} reads`);
  await tab.shot("offline-3-saved");
  console.log(`     ${await tab.run(`navigator.storage.estimate().then(({ usage }) => (usage / 1e6).toFixed(1) + " MB on the device")`)}`);
  console.log(`     ${await tab.run(`caches.open("roadfile-map").then(async (c) => { const all = await c.keys(); let n = 0; for (const k of all) n += (await (await c.match(k)).blob()).size; return all.length + " map files, " + (n / 1e6).toFixed(1) + " MB"; })`)}`);
  await tab.close();

  tab = await openTab(PHONE);
  await tab.send("Page.navigate", { url: `${address}?lang=en` });
  await tab.until(ready);
  await cut(tab, true);
  check("there is no connection", await tab.run(`fetch("social.png").then(() => false, () => true)`));
  await tab.send("Page.navigate", { url: "about:blank" });
  await tab.send("Page.navigate", { url: address });
  check("the page opens without internet, with the saved area", (await tab.until(`${ready} && ${text("title")}.includes("East Kalimantan")`)) < Infinity, await tab.run("location.href"));
  check("it knows that the area is saved", (await tab.until(`${box}.startsWith("Saved")`)) < Infinity);
  await tab.until(`!!document.querySelector("#map canvas")`);
  await wait(3000);
  await tab.shot("offline-4-start");
  await drive(tab, "a route works without internet");
  await wait(3000);
  await tab.shot("offline-5-route");
  check("the map shows it", (await tab.blue()) > 1500, `${await tab.blue()} pixels in its colour`);
  await tab.run(`document.querySelectorAll("#legs button")[2].click()`);
  await wait(2500);
  await tab.shot("offline-6-turn");
  check("the map shows a turn", (await tab.blue()) > 1500, `${await tab.blue()} pixels in its colour`);
  await tab.run(`document.getElementById("clear").click(); document.getElementById("from").focus()`);
  await tab.send("Input.insertText", { text: "bontang" });
  check("names can be searched without internet", (await tab.until(`${text("found")}.startsWith("Bontang")`)) < Infinity);
  await tab.send("Page.navigate", { url: `${address}?region=portugal&lang=en` });
  check("an area that was not saved is explained", (await tab.until(`${text("status")}.includes("could not be opened")`, 30_000)) < Infinity);
  await tab.send("Page.navigate", { url: `${address}?lang=en#-8.61000,41.15000;-7.93000,37.02000` });
  check("a shared link without an area keeps its meaning", (await tab.until(`${text("title")}.includes("Portugal")`)) < Infinity);
  await tab.close();
}

/** Replacing a saved area by a newer one, and removing it. */
async function update() {
  console.log("\nupdate");
  const tab = await openTab(DESKTOP);
  await tab.send("Page.navigate", { url: address + query });
  await tab.until(`${box}.startsWith("Save East")`);
  await pressSave(tab);
  check("the area can be saved", (await tab.until(`${box}.startsWith("Saved")`, 90_000)) < Infinity);
  const choose = (kind) => tab.run(`document.querySelector('#vehicles [value="${kind}"]').click()`);
  await choose("motorcycle");
  check("the motorbike is saved separately", (await tab.until(`/^Save East Kalimantan .motorbike./.test(${box})`)) < Infinity, await tab.run(box));
  await pressSave(tab);
  await tab.until(`${box}.startsWith("Saving")`);
  await choose("car");
  check("saving goes on while the other one is shown", (await tab.until(`${box}.startsWith("Saved")`)) < Infinity);
  await choose("motorcycle");
  check("and shows up again", (await tab.until(`${box}.startsWith("Saved")`, 60_000)) < Infinity, await tab.run(stores));
  check("it is what opens next time", (await tab.run(`localStorage.getItem("roadfile-region")`)) === "east-kalimantan/motorcycle");
  await pressSave(tab);
  check("removing it keeps the car", (await tab.until(`/^Save East/.test(${box})`)) < Infinity && (await tab.run(`localStorage.getItem("roadfile-region")`)) === "east-kalimantan/car" && !(await tab.run(stores)).includes("motorcycle"));
  await choose("car");
  await tab.until(`${box}.startsWith("Saved")`);
  await tab.run(`caches.keys().then(async (names) => {
    const cache = await caches.open(names.find((name) => name.startsWith("roadfile-roads-")));
    const url = (await cache.keys()).find(({ url }) => url.endsWith("?part=0"));
    const bytes = new Uint8Array(await (await cache.match(url)).arrayBuffer());
    bytes[4000] ^= 1;
    await cache.put(url, new Response(bytes));
    await cache.put((await cache.keys()).find(({ url }) => url.endsWith(".txt")), new Response("old"));
  })`);
  await tab.send("Page.reload");
  await wait(1000);
  check("newer roads are offered", (await tab.until(`${box}.startsWith("Newer roads")`)) < Infinity, await tab.run(box));
  check("newer names come by themselves", await tab.run(`caches.match(new URL("places/east-kalimantan.txt", location.href).href).then((saved) => saved.text()).then((names) => names.length > 100000)`));
  await tab.shot("update-newer");
  await pressSave(tab);
  check("and can be loaded", (await tab.until(`${box}.startsWith("Saved") && ${ready}`, 90_000)) < Infinity, await tab.run(box));
  await pressSave(tab);
  check("removing deletes everything", (await tab.until(`/^Save East/.test(${box})`)) < Infinity && (await tab.run(stores)) === "" && !(await tab.run(`localStorage.getItem("roadfile-region")`)), await tab.run(stores));
  await drive(tab, "the page still works after that");
  await wait(1500);
  check("and stores nothing any more", (await tab.run(stores)) === "" && !(await tab.run(`navigator.serviceWorker.getRegistration().then(Boolean)`)), await tab.run(stores));
  await pressSave(tab);
  check("the area can be saved again", (await tab.until(`${box}.startsWith("Saved")`, 90_000)) < Infinity);
  await cut(tab, true);
  await tab.send("Page.reload");
  await tab.until(ready);
  await drive(tab, "and used without internet again");
  await tab.close();
}

/** Saving an area while the background map does not answer. */
async function nomap() {
  console.log("\nnomap");
  const tab = await openTab(PHONE);
  // Blocking requests from here would not reach those of the service worker.
  await tab.send("Page.addScriptToEvaluateOnNewDocument", {
    source: `const get = window.fetch;
      window.fetch = (url, options) => String(url).includes("openfreemap")
        ? new Promise((_, reject) => options?.signal?.addEventListener("abort", () => reject(options.signal.reason)))
        : get(url, options);`,
  });
  await tab.send("Page.navigate", { url: address + query });
  await tab.until(`${box}.startsWith("Save East")`);
  await pressSave(tab);
  const took = await tab.until(`${box}.startsWith("Saved")`, 80_000);
  check("an area can be saved without the background map", took > 25_000 && took < Infinity, `${(took / 1000).toFixed(0)} s`);
  await cut(tab, true);
  await tab.send("Page.reload");
  await tab.until(ready);
  await drive(tab, "and its routes work without internet");
  await tab.close();
}

const all = { views, links, vehicles, trouble, search, offline, update, nomap };
try {
  if (only && !all[only]) throw new Error(`There is no part called ${only}.`);
  for (const part of only ? [all[only]] : Object.values(all)) await part();
} finally {
  chrome.kill();
  await wait(500);
  rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
console.log(failures ? `\n${failures} checks failed` : "\nall checks passed");
process.exit(failures ? 1 : 0);
