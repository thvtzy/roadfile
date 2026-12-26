# RoadFile

**Driving directions for a whole country from one static file.** Put the file on any static host. The browser reads only the few hundred kilobytes a route needs and works out the drive itself. There is no routing server, no API key and no bill.

**[Try it: Portugal](https://thvtzy.github.io/roadfile/)** · **[East Kalimantan, Indonesia](https://thvtzy.github.io/roadfile/?region=east-kalimantan)**

![Porto to Faro: 554 km, worked out in the browser after reading 0.72 MB of a 105 MB file](docs/screenshot.png)

| | Portugal | East Kalimantan |
|---|---|---|
| Road file | 104.5 MB | 14.4 MB for cars, 14.6 MB for motorbikes |
| Read for one route (median) | 0.39 MB | 0.29 MB |
| HTTP requests for one route | median 27, worst 39 of 16,000 | median 19, worst 31 of 2,000 |
| Route with directions, 100 ms per request | median 0.84 s | median 0.65 s |
| Route with directions, 300 ms per request | median 2.0 s | median 1.8 s |
| Browser code | 84 KB gzipped, plus the map library | same |

The times were measured in Chrome against a local server that adds the delay to every request, with an empty cache for each route. They do not include setting up the connection. There were 40 fixed routes per area ([`bench/pairs.json`](bench/pairs.json)); in East Kalimantan 4 of them have no road between the two places on the map, and the times are for the other 36.

## How it works

1. **Ahead of time**, `roadfile build` turns an OpenStreetMap extract into a [contraction hierarchy](https://en.wikipedia.org/wiki/Contraction_hierarchies), the technique behind fast routing engines such as OSRM. It then lays the result out so that what one trip needs sits close together, in small compressed blocks.
2. **In the browser**, a WebAssembly reader fetches the header once. For each route it then fetches four kinds of blocks with HTTP range requests:
   - the area around both ends, to find the nearest road;
   - the precomputed shortcuts for those areas;
   - simplified lines, to draw the route at once;
   - the streets, for names and turn-by-turn directions.

   A route usually needs four rounds of waiting. The reader joins neighbouring ranges and plans its requests to stay within 40.

The reader does no input or output itself, so the same Rust code runs in the browser, in tests and on the command line. The format is described in [docs/format.md](docs/format.md).

## How good are the routes?

- **The engine:** with equal speeds, 99.68% of 9,996 random routes in Portugal were within 1% of [OSRM](https://github.com/Project-OSRM/osrm-backend)'s travel time.
- **The shipped file:** against OSRM's standard car profile, the median difference is 0.23%. In 0.34% of routes it is more than 5%, mostly because turn costs are simplified to keep the file small.
- **Directions:** compared with OSRM's steps on 248 routes, roundabouts and motorway exits match in about 97% of cases, clear turns in 89% and forks in 60%.

Travel times assume free-flowing traffic at usual speeds. Portugal uses OSRM's speed table. Indonesia uses its own table ([`profile.rs`](crates/roadfile-cli/src/build/profile.rs)), based on the average 2.15 hours per 100 km that the Ministry of Public Works reports for national roads. Speeds on smaller roads there are estimates, and motorbikes use the same table.

**Motorbikes** have a road file of their own, because Indonesian toll roads are closed to them. From Balikpapan to Samarinda that means 121 km on the old road instead of 110 km on the toll road. Alleys and paths count only where OpenStreetMap says that motorbikes may use them.

## Without internet

People can save an area on their device with one button: 18 MB for East Kalimantan by car or by motorbike, 115 MB for Portugal. After that the page opens, finds places and works out routes there without any connection. An interrupted download continues where it stopped.

The saved background map is only an overview with towns and main roads. Smaller streets show up where the map was looked at before, but routes and directions always cover every street. Visitors who do not press the button get no service worker, and nothing is stored on their device. Browsers may clear saved data when space runs low. The code is in [`web/offline.js`](web/offline.js) and [`web/sw.js`](web/sw.js).

## Compared with other routers that run without a server

These open projects also route from files in a browser. The comparison used the same 40 routes in Portugal, with nothing cached. Each engine read the routing data for one complete route; program code is not counted.

| Route length | RoadFile | [Atlas](https://github.com/zeSchlausKwab/atlas) | [Valhalla](https://github.com/valhalla/valhalla) in the browser, gzipped tiles |
|---|---|---|---|
| 2–10 km | 0.27 MB | 0.97 MB | 16.9 MB |
| 20–60 km | 0.36 MB | 5.6 MB | 20.9 MB |
| 100–250 km | 0.39 MB | 18.0 MB | 31.6 MB |
| 350 km and more | 0.59 MB | 32.3 MB | 33.8 MB |

Both do much more than RoadFile, including walking, cycling and reachable areas, and this compares only one thing. Method, versions and raw numbers are in [docs/benchmark.md](docs/benchmark.md).

## Limits

- Cars and motorbikes only, at usual speeds. There is no traffic, no road works, no choice to avoid tolls by car and no voice guidance. **Do not rely on it in an emergency.**
- The routes are only as good as [OpenStreetMap](https://www.openstreetmap.org)'s data, and missing roads are missing.
- A new map means a new file, and visitors read whole blocks of it.
- Portugal is the largest area tried so far. Git on GitHub rejects files over 100 MiB, so this demo keeps its road files in a [release](https://github.com/thvtzy/roadfile/releases/tag/data) and copies them to GitHub Pages, where a whole site may take up 1 GB.

## Use it on your own site

Run `./build-web.sh` (it needs Rust with the `wasm32-unknown-unknown` target), then copy `web/roadfile.js` and `web/roadfile.wasm`. Put a `.road` file on any host that answers HTTP range requests.

```js
import { RoadFile } from "./roadfile.js";

const roads = await RoadFile.open("portugal.road");
const route = await roads.route([-8.6291, 41.1579], [-7.9304, 37.0194]); // [longitude, latitude]

route.seconds;     // 21452
route.metres;      // 553980
route.coordinates; // [[lon, lat], …], ready for MapLibre or Leaflet
route.legs;        // [{ turn: "right", name: "Rua …", number: "A 1", metres, seconds, roundabout, ramp }, …]
```

If the file is on another domain, that host must allow cross-origin requests, as GitHub Pages does. [`web/app.js`](web/app.js) is a complete example with a map.

## Make a file for your own area

You need [Rust](https://rustup.rs) and an extract, for example from [Geofabrik](https://download.geofabrik.de).

```sh
cargo run --release -p roadfile-cli --bin roadfile -- build portugal-latest.osm.pbf portugal.road
cargo run --release -p roadfile-cli --bin roadfile -- build east-kalimantan.osm.pbf east-kalimantan.road --drive left --speeds indonesia
cargo run --release -p roadfile-cli --bin roadfile -- build east-kalimantan.osm.pbf east-kalimantan-motorcycle.road --drive left --speeds indonesia --vehicle motorcycle
```

Portugal takes about two minutes and 1.6 GB of memory.

The search box uses a list of towns, hospitals, airports and other named places. With `--detailed` it also has streets, shops, schools, places of worship and more, as in East Kalimantan (24,000 names, 300 KB gzipped); for Portugal that list would be too big. It is a text file that the browser loads when somebody starts typing, so what people type stays on their device:

```sh
cargo run --release -p roadfile-cli --bin roadfile -- places portugal-latest.osm.pbf web/places/portugal.txt
```

To see the result, put the road file in `web/data/`, add both files to [`web/regions.js`](web/regions.js), and run `./build-web.sh` and `./try.sh <region>`.

## License

- **Code:** MIT or Apache 2.0, at your option.
- **`.road` files and the lists in `web/places`:** these are derived from OpenStreetMap data, © OpenStreetMap contributors, and are available under the [Open Database License](https://opendatacommons.org/licenses/odbl/). Anyone who shows routes from them must credit OpenStreetMap.
- **Demo:** the background map comes from [OpenFreeMap](https://openfreemap.org) and is drawn with [MapLibre GL JS](https://maplibre.org) (BSD-3-Clause). The lettering is [Overpass](https://github.com/RedHatOfficial/Overpass) (SIL Open Font License).
