# The road file format, version 3

*This describes the current format. It may change before version 1.0, and every change raises the version number. The reader in [`crates/roadfile`](../crates/roadfile/src) is the reference.*

A road file holds the road network of one area as a [contraction hierarchy](https://en.wikipedia.org/wiki/Contraction_hierarchies). It is laid out so that a reader can find one route by fetching a few small byte ranges.

## Words

| Word | Meaning |
|---|---|
| **State** | A junction in the hierarchy. A junction with turn restrictions has several states, one for each way of arriving that limits where you may go next. |
| **Link** | An edge that leads from a state to a more important one. It stands for a stretch of road, often many streets long. Every link has a cost for each side of the search. |
| **Region** | All links that a trip starting or ending in one group of tiles may use. |
| **Line group** | Drawable lines and street lists for the links of consecutive states. |
| **Main streets** | Shapes and names of the streets that long routes use, stored in driving order. |
| **Tile** | All other streets of a small area. Tiles are also used to find the nearest road. |

## Layout

```
header | regions | line groups (lines, street lists) | main streets | tiles
```

- **First 16 bytes:** the magic `RFILE01\0`, the header length as a little-endian u32, and the format version as a little-endian u32.
- **Rest of the header:** deflate-compressed. It holds the size of every block and the bounding box of every tile, so that a reader can compute every byte range from the header alone. Regions in turn list where their line groups are.
- **Blocks:** each block is raw deflate. Inside it are several byte columns, each a list of LEB128 varints. Signed values are zigzag encoded, and lists are delta encoded.
- **Units:**
  - coordinates: 1/100,000 of a degree, latitude first;
  - costs and times: tenths of a second;
  - tile boxes: 1/1,000 of a degree.

## Finding a route

1. Read the header (normally the first 26,000 bytes).
2. Find the tiles near both ends, read them, and snap each end to the nearest street that a trip may start on. Read the regions of those tiles at the same time.
3. Search upwards from both ends inside their regions. The best route passes through the state with the lowest total cost that both searches reach. This is why each search reads only its own region.
4. Walk back down to the list of links. Read their line groups, which give the line immediately and, if directions are wanted, the street lists.
5. Read the streets in those lists, from main street blocks or tiles, for exact shapes, names, roundabouts, ramps and forks. Directions are made from these.

The reader joins neighbouring ranges and plans its requests so that a route stays within 40.

## Street hints

Every street carries one byte for the directions:

| Bit | Meaning |
|---|---|
| 0 | Roundabout |
| 1 | Link road, such as a ramp |
| 2–3 | Which branch of a fork this is, driving along the line: left, right or middle |
| 4–5 | The same, driving against the line |
| 6 | Part of a small network that is not connected to the main one |
