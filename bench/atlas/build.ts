// Builds a driving-only Atlas archive through Atlas's own partitioned compiler (RCL4 + MLD1).
import { compilePartitioned } from "/work/atlas-src/packages/cli/src/partitioned";
import { validatePolygon } from "/work/atlas-src/packages/offline/src/geometry";
const [region, w, s, e, n] = [Bun.argv[2]!, ...Bun.argv.slice(3, 7).map(Number)] as [string, number, number, number, number];
const polygon = [[w, s], [e, s], [e, n], [w, n]] as [number, number][];
validatePolygon(polygon);
await compilePartitioned({
  input: `/data/${region}.osm.pbf`, output: `/work/out/${region}.atlas`, work: `/work/out/${region}.work`, workers: 4,
  selection: { snapshot: "bench", name: region, polygon, minZoom: 9, maxZoom: 14, layers: [], profiles: ["driving"], placeNames: false, streetNames: false, pois: false, search: false, reverse: false, peaks: false, featureKinds: [], paddingCells: 1, maxBytes: 4_000_000_000 },
  progress: (m) => { if (!m.startsWith("ATLAS_PROGRESS")) console.log(m); },
});
console.log("bytes", Bun.file(`/work/out/${region}.atlas`).size);
