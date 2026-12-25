# Benchmark: data per route

*Measured on one laptop, on 25 December 2026 for Atlas and Valhalla and on 26 December for RoadFile. Every number comes from a run. None is an estimate.*

## Question

How much routing data does a browser have to download for one complete route when the map is a static file and nothing is cached?

## Setup

- **Map:** `portugal-latest.osm.pbf` from download.openstreetmap.fr, dated 23 December 2026.
- **Routes:** 40 fixed pairs of named places on the mainland ([`bench/pairs.json`](../bench/pairs.json)): 10 short (2–10 km), 10 medium (20–60 km), 10 long (100–250 km) and 10 very long (350 km and more). They were drawn with a fixed seed before any engine was measured. No pair was replaced.
- **Rule:** each route starts with an empty cache in a fresh client. Every byte of routing data counts, including headers, indexes and the lookup of the nearest road. Program code does not count. For Atlas and Valhalla, a local server logged bytes and requests. For RoadFile, `roadfile check` counted them, and the page in Chrome read the same amounts.
- **Engines:**
  - **RoadFile:** this repository, with the 104.5 MB `portugal.road` from the [`data` release](https://github.com/thvtzy/roadfile/releases/tag/data).
  - **Atlas:** commit `445db16` (12 December 2026). Its own partitioned build ran with driving only, in the current routing format with upper-level cells (RCL4 + MLD1). Routes came from its own reader and router (`AtlasReader`, `HttpSource`, `PagedRouter`) with default settings. A setting that joins fewer reads gave the same numbers. The scripts are in [`bench/atlas`](../bench/atlas).
  - **Valhalla:** the official image, 3.8.3, at the exact revision that `valhalla-browser` 0.2.1 uses. It read car-only tiles over HTTP from one `graph.tar`, with a fresh process for every route and the package's largest tile cache of 128 MB. The browser package itself was not run. The table shows the generous case of tiles stored gzipped. As raw tiles, which is how the browser package reads them, the medians are 42.4, 51.8, 78.8 and 83.5 MB.

## Results

Median megabytes per complete route, with street names and the full line:

| Routes | RoadFile | Atlas | Valhalla, gzipped tiles |
|---|---|---|---|
| short | 0.27 | 0.97 | 16.9 |
| medium | 0.36 | 5.63 | 20.9 |
| long | 0.39 | 18.0 | 31.6 |
| very long | 0.59 | 32.3 | 33.8 |

- **Atlas** found 38 of the 40 routes. Its two misses start on roads that are not connected to the rest of its network. RoadFile's medians in this table use the same 38 routes. For individual short routes the difference was as small as 1.4 times.
- **Valhalla** found 39 of the 40.
- **Requests per route:** RoadFile median 27 (at most 36), Atlas median 124 for medium routes, Valhalla median 15.

## What this does not say

- **One measure only.** Atlas and Valhalla do far more than RoadFile, such as walking, cycling, reachable areas and matrices. Valhalla needs fewer requests per route.
- **No warm cache.** Later routes in the same area need less data in every engine.
- **Not run:** Wayfarer was not measured. RouteWasm is commercial and was not measured; its own documentation gives 9.0 MB for a cold 584 km car route.
- **Corrected on 26 December:** the first version of this page and of the README showed RoadFile numbers from an older, larger road file (0.18, 0.24, 0.31 and 0.64 MB). The published file reads more on all but the longest routes.

## Accuracy

Travel times were compared with [OSRM](https://github.com/Project-OSRM/osrm-backend) v26.11.0 on 9,996 random routes between points near named places:

| Comparison | Result |
|---|---|
| Same speeds and no turn costs in both | 99.68% within 1%; median difference 0.05% |
| OSRM's standard car profile | median difference 0.23%; 0.34% of routes more than 5% off |

The routes were also checked against the raw OpenStreetMap data: none was disconnected, drove against a one-way street, used a road closed to cars or passed a barrier.
