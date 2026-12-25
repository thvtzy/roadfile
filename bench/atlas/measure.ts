// Cold routes with Atlas's own reader and router over real HTTP ranges on localhost. The server counts bytes and requests.
import { AtlasReader, HttpSource } from "/work/atlas-src/packages/format/src/reader";
import { profilePrefix } from "/work/atlas-src/packages/routing/src/index";
import { PagedRouter, readRoutingCell } from "/work/atlas-src/packages/routing/src/paged";
import init from "/work/atlas-src/packages/routing/pkg/atlas_routing_wasm";
const [region, mode, only] = Bun.argv.slice(2) as [string, string, string?];
const wasm = await Bun.file("/work/atlas-src/packages/routing/pkg/atlas_routing_wasm_bg.wasm").arrayBuffer();
await init({ module_or_path: wasm });
const file = Bun.file(`/work/out/${region}.atlas`), total = file.size;
let bytes = 0, requests = 0, open = 0, peak = 0;
const server = Bun.serve({ port: 0, hostname: "127.0.0.1", async fetch(r) {
  requests++; peak = Math.max(peak, ++open);
  try {
    const h = { "accept-ranges": "bytes", etag: '"bench"', "cache-control": "max-age=600", "access-control-allow-origin": "*" };
    if (r.method === "HEAD") return new Response(null, { headers: { ...h, "content-length": String(total) } });
    const m = /^bytes=(\d+)-(\d*)$/.exec(r.headers.get("range") ?? "");
    if (!m) { bytes += total; return new Response(file, { headers: h }); }
    const a = +m[1]!, b = Math.min(total, m[2] ? +m[2] + 1 : total); bytes += b - a;
    return new Response(await file.slice(a, b).arrayBuffer(), { status: 206, headers: { ...h, "content-range": `bytes ${a}-${b - 1}/${total}` } });
  } finally { open--; }
} });
const pairs = (await Bun.file("/pairs.json").json())[region].filter((p: any) => !only || p.id === only);
const out: any[] = [];
for (const p of pairs) {
  let row: any;
  for (const snap of [150, 500, 2000]) {
    bytes = requests = peak = 0;
    const source = new HttpSource(`http://127.0.0.1:${server.port}/a.atlas`, undefined, mode === "least" ? { maxGapBytes: 0 } : {});
    const reader = new AtlasReader(source); await reader.open();
    const directory = { bytes, requests };
    const router = new PagedRouter(reader.index.manifest.snapshot, (k) => readRoutingCell(reader, k), () => {}, async () => {}, { cellBytes: 256 * 1048576, searchStates: 2_000_000 });
    const t = performance.now();
    const r: any = await router.route(p.from, p.to, "driving", profilePrefix(reader, "driving"), { snapLimitMeters: snap });
    const cells = (r.cells?.cells ?? []).reduce((o: any, c: any) => { const z = /cells\/(\d+)\//.exec(c.key)?.[1] ?? "?"; o[z] = (o[z] ?? 0) + 1; return o; }, {});
    row = { id: p.id, group: p.group, status: r.status, snap, bytes, requests, peak, open_bytes: directory.bytes, open_requests: directory.requests, seconds: r.seconds, meters: r.meters, points: r.coordinates?.length, turns: r.maneuvers?.length, visited: r.visited, cells, ms: Math.round(performance.now() - t) };
    router.destroy(); reader.dispose();
    if (r.status !== "unsnappable") break;
  }
  out.push(row); console.log(JSON.stringify(row));
}
await Bun.write(`/work/out/cold_${region}_${mode}.json`, JSON.stringify(out, null, 1));
server.stop(true);
