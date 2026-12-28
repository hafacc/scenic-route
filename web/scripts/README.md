# The tree-cover pipeline

This is the reference: what each stage does and what every artifact contains. The reasoning behind
the design — the alternatives that were measured and rejected, and the traps — is in DESIGN.md.

Commands run from `web/`; `data/`, `crates/` and the Cargo workspace sit one level up, at the
repository root, and paths in this file are relative to whichever of the two holds them.

Two scripts, run in order:

```sh
bun run build-tree-data   # sources -> data/**/*.bin + src/tree-cover/manifest.json
bun run build-tiles       # those -> public/tiles/ + public/streets/
bun run build-tiles:half  # the same, on half the cores
bun run build-tiles:graph # half the cores, and only the graph pass
bun run build-tiles:shade # half the cores, and only the shade pyramid
```

`build-tree-data` is the slow one (a few minutes of paging, mostly network) and only
needs re-running when the sources are refreshed; its binaries are committed. `build-tiles`
is the expensive one in CPU, its output is gitignored, and `bun dev` / `bun export` run it
automatically. **It does only the work its inputs imply**: freshness is decided a pass at a time
(and, inside the two most expensive passes, a sun bin at a time) over what that pass actually reads,
so a re-run with nothing moved is seconds and a re-ingested source costs the passes that read it and
no others. Only a first build, or one after an edit to the tiler, pays for everything — see *The
build plan* for what that is and *Where the tile build spends its time* for what it costs.

It renders on every core it can find, which leaves the machine it is running on unusable for as long
as that takes. `build-tiles:half` passes `--jobs half` to size rayon's pool at half the cores
instead; `--jobs <n>` takes a count, and the tiler reports which it settled on before the first
stage. Nothing about the output moves with the thread count. `build-tiles:{graph,shade}` are the two
passes worth naming on their own, each on half the cores — see *Building one pass:* `--only` *and*
`--force`.

## Who does what: TypeScript fetches, Rust computes

**All of the model math lives in `crates/tiler`**, a Rust binary with four subcommands. The
scripts fetch and encode; they compute nothing about trees, and they orchestrate nothing — **no
TypeScript spawns cargo**, anywhere. package.json sequences every cargo run there is, and the
scripts either side of one hand their work over as files.

| | |
| --- | --- |
| `scripts/` | Socrata paging, the Overpass mirror rotation, the disk cache, the `.bin` encoders, and the manifest |
| `crates/tiler` | the canopy convolution and the cover it yields, the sidewalk offsets and their cover, the Monte-Carlo cover distribution, the per-polygon canopy heights, the genus field, the tile pyramids, the WebPs, the street and caster chunks, and the routing graph |

```sh
tiler build --plan <file.json> [--jobs <count|half>]          # the nine passes that make a tile build, in one process
            [--only <pass>[:<city>],…] [--force]              # …or only some of them, stamps ignored or not
tiler ingest --params <file.json> --report <file.json>        # fills the canopy crown heights and the street & path density blobs, in place
tiler key-probe --report <file.json>                          # the graph pipeline over a fixture, for the durable key hash the shed gate stamps
tiler graph-inputs --plan <file.json> --report <file.json>    # the other half of that gate: each city's sources decision and the bytes it names, stamped per city
```

There were ten. Seven of them were argv wrappers over the module function `tiler build` already
calls directly, so they are gone: what this document calls the chunks, caster-chunks, shade,
elevation, canopy, genus-field and graph **passes** are those functions, called in order inside
`build`. Running one on its own is `build --only <pass>`, so it is still the driver that decides
what a pass reads and what it records. The commercial pass is not among them — it was a script
run by hand, which no build invoked, and it became a pass rather than losing a subcommand. `heights` and `densities` merged into `ingest`,
which is the order they always ran in over one city. `key-probe`'s fixture paths and its throwaway
`--out` default, so the package.json line carries only where to leave the report.

`cargo run --release` no-ops once the binary is built, so `bun dev` and `bun export` need no extra
step. **The shed gate's two commands alone run on the debug profile**: `key-probe` and
`graph-inputs` run on every push and pull request rather than on a deploy, the release profile is
lto + one codegen unit and takes minutes to link, and between them they read a 268 KB fixture and
sha256 six files, so the optimizer buys them nothing. Both profiles give that fixture the same key hash — nothing on the key path is float-derived
in a way rustc is free to reassociate — and the recorded stamp and the checked one are computed the
same way regardless. `bun lint` and `bun fmt` cover the crate too.

The split is not only for speed. The Gaussian kernel, its 3σ truncation and the
renormalization constant are the *model*; if the tiler were ported and the ingest were not,
they would live in two languages and have to be kept in step. One home.

Two things cross the boundary in the other direction, and both are deliberate:

- **The manifest carries the per-city structure the tiler reads with serde** — each city's
  bounds and which layer files and overlays it has, which the canopy, genus-field and
  chunks passes read. The numeric model constants (σ_fill, σ_tight, the sidewalk inset, the
  cover sample count and seed) ride to `tiler ingest` in its params JSON instead: the ingest
  runs *before* the manifest is finished — it is what *reports* the cover distribution that goes
  into it — so it cannot read them back from it. The crown allometry stays in the ingest, baked
  into each tree's crown byte, and the canopy's seasonal opacity stays in the client
  (`src/shade/phenology.ts`, applied when the shade overlay composites the two shadow pyramids), so
  the tiler does geometry, not botany.
- **The color ramp stays in TypeScript**, and it no longer reaches the tiler at all. Every
  raster overlay ships **values, not colors** — the canopy pyramid carries the covered fraction
  itself in alpha, the terrain pyramid carries height, relief and land cover in three channels —
  and the client applies the ramp to those bytes in a shader. So the block fill and the street
  lines are still one color function, now because the same module paints both at render time
  rather than because a lookup table was baked into the tiles.

Because the estimator now sits *behind* the encoders, it reads the coordinates that actually
ship: the cover at a street vertex is sampled at the quantized position in
`data/streets/<id>.bin`, not at the raw source coordinate 0.05 m away, and the canopy the cover
convolves is read from the polygons in `data/canopy/<id>.bin` rather than from the floats they
were rounded from.

## The model

The map shows **one quantity: the fraction of ground under tree canopy** — not a tree count and
not a score per road. It is the **measured 2017 LiDAR tree canopy**, lightly blurred; it lives in
[0, 1] *by construction*, so there is nothing to clip and no saturation constant to fit. Both
overlays — the block fill and the street lines — are that same field at two scales, which is what
lets them be read against each other, and the router walks on it too.

**Why a fraction, not a count.** A tree count has no natural ceiling, so turning it into a color
needs a saturation constant — and any constant tight enough to show a nice street pins a
spectacular one at the same maximum green, because a leafy block already carries far more trees
than the constant allows for. A covered fraction has none to saturate against: 40% under canopy is
40%, and full green is kept for ground that is genuinely near-closed. And because the source is the
*measured* LiDAR canopy — every tree the airborne scan saw, park and backyard included — the field
carries no holes where a street-tree register would have them.

**How.** The canopy is published as polygons (the `CNPY` source, below); treat them as a **0/1
ground indicator** — a point is under canopy or it is not. Convolve that indicator with a
normalized Gaussian and the value at a point is the Gaussian-weighted fraction of its
neighborhood that is wooded: a weighted average of 0s and 1s, so it is in [0, 1] with nothing to
normalize against. The work happens in a local meter space with the city's bounding-box center as
the origin (one reference latitude for the whole city — across NYC's 0.42° of span that costs about
0.7% in the east-west scale). The convolution is a Gauss quadrature: the indicator is rasterized
onto a grid of nodes spaced σ/4 apart out to **±2.5σ** on each axis, and the covered nodes'
weights — normalized to sum to one — are added up. No crowns and no tuning: the field *is* the
measurement, blurred.

Two scales, the same field:

- **fill** (isotropic, σ = 15 m) — the block fill, the map's background green.
- **street** — what a given *sidewalk* is lined with, from an oriented anisotropic kernel
  evaluated at both sidewalks of every street vertex; see below.

The mean cover over land is reported in the manifest (`meanCoverOverLand`), estimated over the
seeded million-point land sample the fill's percentiles are drawn from. For NYC it lands at
**~22%** — the LiDAR all-canopy figure, as it must, since the field simply *is* that canopy.

### The streets: two sidewalks, and a kernel that knows which way the road runs

Nobody walks down the middle of the road, and a street has *two* sidewalks, which can differ
completely: a block with a full canopy on the north side and bare pavement on the south is not
one averaged line. So the street cover is sampled **twice per vertex**, once either side.

The two sidewalks are only ~14 m apart, so telling them apart wants a kernel that is not too wide
across the street; but a kernel tight in every direction makes the color lurch from patch to
patch along the road. The demands conflict only if the kernel is isotropic, so the street uses an
**oriented anisotropic Gaussian**, aligned to the local street bearing θ — broad *along* the road
so the line runs smooth, tight *across* it so the two sides stay distinct:

    u =  dx·cosθ + dy·sinθ                       // along the road,  σ = 15 m
    v = -dx·sinθ + dy·cosθ                       // across it,       σ =  4 m
    cover(p) = Σ_nodes  w(u) · w(v) · canopy(p + node)      // normalized weights, Σ w = 1

The same σ/4 quadrature as the fill, stretched to σ_along × σ_across and rotated to θ; it reaches
±2.5σ on each axis, and because the weights are normalized the street value lands on the very same
[0, 1] scale as the fill. The tight across-street σ (4 m) is what keeps a one-sided street honest:
a park-bounding avenue holds its dark park side and its pale building side rather than blurring to
their mean, which a wider kernel would.

The **bearing** at a vertex is the central difference of its neighbors (one-sided at the ends);
the geometry is densified to ≤ 25 m, so that is a good local tangent.

**Where the sidewalks are.** Derived by offsetting the centerline — *no usable sidewalk dataset
exists*. NYC's "Sidewalk Centerline" layer is interior paths only (parks, NYCHA, campuses) and
explicitly excludes the ones in the street ROW; the planimetric sidewalk polygons carry no street
linkage and wrap around block corners. `streetwidth` (curb to curb, feet) is populated on 98% of
streets and alleys, so

    offsetMeters = streetwidth · 0.3048 / 2 + sidewalkInsetMeters      // inset 2 m, curb to sidewalk center

either side, falling back to the 30 ft median where the width is missing. **Boardwalks, paths,
step streets and non-vehicular bridge/tunnel decks are not offset**: they *are* the walking
surface, so they are sampled once, on the line, and both their sides carry that one value. A
*vehicular* bridge or tunnel does have sidewalks, so it is offset by its width like a street.
Left and right follow the digitization direction
(left = 90° CCW), which is CSCL's own `l_`/`r_` convention.

The two sidewalks are ~14 m apart, which at z13 is a single pixel — so the client draws the
offset in **pixels**, floored at a stroke width and dissolving into the true geometry as the map
zooms in. It is never baked into the data.

### The allometry: trunk to crown

The cover field is measured, not inferred from the tree points — but the points are still drawn, as
the **genus overlay**'s dots (`components/tree-dots-layer.svelte`, over the wash of
`components/genus-layer.svelte`): each tree a disc colored by its genus and *sized by its crown*. That
crown radius comes from a **published** relation, not an invented one: **McPherson, van Doorn &
Peper 2016, *Urban Tree Database and Allometric Equations*, USDA Forest Service GTR-PSW-253** (data
archive RDS-2016-0005). Its "NoEast"
reference city is Queens, so this is literally NYC street-tree data; the **London planetree**
log-log curve — the city's most abundant street species, R² 0.94 — stands in for every species,
since the ingest does not read species. With dbh in cm and diameter in meters,

    crown_diameter = exp( -0.752 + 2.414·ln(ln(dbh_cm + 1)) + 0.00988 )
    crown_radius   = crown_diameter / 2

At the NYC median dbh (~10 in) this is an ~8.4 m crown; at the mean (~11.7 in) ~9.4 m. The curve
is **not** fitted to any target — it only sets how big a tree's dot draws, so a mature London
plane reads as a broad disc and a sapling as a speck.

Two inputs are cleaned before the curve sees them, in `scripts/tree-data-fetch.ts`:

- **Outliers.** `max(dbh)` is 2427 in, nonsense. Trunks past **60 in** (already a very large
  street tree) are clamped there; ~200 rows are affected. The ingest logs the count.
- **Missing dbh.** ~740 trees carry `dbh = 0`. They are given the **median (9 in)** rather than
  a zero crown. The ingest logs that count too, and the manifest records both.

The allometry lives only in the ingest: it writes a **crown-radius byte per tree** (decimeters,
0–25.5 m) into the `TREE` file, and the genus overlay reads it back as the radius to draw each dot
at — clamped to [1.5, 16] px so a distant crown still shows and a lone giant does not swell into a
blob. So the model constant sits in one place, and the renderer does geometry, not botany.

### Anti-aliasing the fill

A canopy polygon has a hard edge — 1 under it, 0 outside — and the fill pyramid (the canopy pass)
turns those polygons into a smooth green in two steps. First the polygon fill is **supersampled
4×**: each pixel is rasterized as a 4 × 4 block of sub-pixels and averaged back down, so a pixel
half under canopy reads 0.5 rather than a jagged 0/1 boundary. Then the fraction is **convolved
with an isotropic Gaussian at σ = 15 m** — the same blur, at the same σ, the sidewalk sampler
uses — because raw polygon coverage is too concentrated to read as shade (a hard 1 under a crown,
0 in the gap between two) and because shade physically reaches a little past a crown's edge.

The blur runs in pixel space, so its width is `σ_pixels = 15 m / (ground meters per pixel at that
tile's zoom and latitude)`. That shrinks as the map zooms out: at z15 (`p` ≈ 3.6 m) it is ~4 px
and does real work; at z9 (`p` ≈ 232 m) it is ~0.06 px, below the **half-pixel floor** at which it
is skipped entirely — a 15 m kernel has nothing left to say through a 232 m pixel, and the
supersample average already *is* the field there. So the fill antialiases at every zoom but only
blurs where the blur is visible.

Because the kernel truncates at 3σ, a tile blurred at its own edge would lose mass and seam against
its neighbor, so each tile is rendered with a **halo** of ⌈3·σ_pixels⌉ pixels of surrounding
canopy that is cropped off afterwards. The result is clipped to the land mask so no green bleeds
over water. A sidewalk, sampled at a single point rather than over a raster, is convolved directly
and needs neither the supersample nor the halo.

### The cover distribution, by Monte Carlo

There is no saturation constant to estimate anymore — cover is bounded by construction — but the
manifest still records **what the cover actually is** over the city, so the ramp can be tuned
against a real distribution and the mean can be sanity-checked. It is measured from a million
points drawn uniformly over the city's *ground area*: longitude uniform, latitude uniform in
`sin(lat)` (a degree of latitude at the top of the city is not worth more than one at the
bottom), rejected against the land polygons, and the isotropic fill cover (σ = 15 m) evaluated
exactly at each one that lands. The draw is seeded from a fixed constant, so the reported mean does
not churn between runs; the manifest records the sample count, the seed, the mean and the full set
of percentiles.

Point-in-polygon against a shoreline of ~200k edges, a million times over, needs an index:
every edge is bucketed into the horizontal bands it spans, and a query only tests the edges
in its own band.

## The sources

| what | source | notes |
| --- | --- | --- |
| trees | **NYC**: ForMS "Forestry Tree Points", Socrata `hn5i-inap`. **SF**: Public Works street trees, DataSF `tkzw-k3nq`. **East Bay**: the Oakland Public Tree Inventory (ArcGIS, live) and Berkeley's Arborwell survey (a committed copy, see below) **St. Louis**: the city's `CITY_TREES.geojson` register (genus from its free-typed common name, `scripts/stl-genus.ts`) the Forest Park inventory (`FORESTRY/FORESTRY_TREES/MapServer/4`, a real genus field), Tower Grove Park's (`TowerGroveParkTreesAll_WFL` layers 0-3, a genus field), the Missouri Botanical Garden's plant records (`MBG/MBG_Plants_view_only/FeatureServer/0`, trees only, genus from the Latin name) and Olivette's street trees (`Street_Tree_Inventory/FeatureServer/0`, genus from the Latin name); the rest of the county and East St. Louis get OSM's trees only | standing trees only — no stumps, empty pits or planting sites; a trunk diameter in inches is read to size each crown, and the species to give it a genus. Drives the genus overlay ONLY: cover and shade come from the canopy polygons |
| streets | NYC CSCL street centerline, Socrata `inkn-q76z`. **St. Louis**: the city's `BASEMAP/MapServer/0`, St. Louis County's `OpenData/FeatureServer/1` outside the city, and IDOT's functional-class roads in East St. Louis (`scripts/stl.ts`) | `rw_type` in 1, 5, 6, 7, 10 = street, boardwalk, path/trail, step street, alley, plus pedestrian bridges/tunnels (3, 4) where `nonped != 'V'` |
| land | **NYC**: borough boundaries (water areas excluded), Socrata `gthc-hcne`. **Bay Area**: SF's analysis neighborhoods, DataSF `j2bu-swwd`, unioned with seven Alameda County city limits (`Administrative_Boundaries/2`) and the ridge parkland above Oakland (CPAD `cpad_2024a_holdingsgdb`), less the Census TIGER tidal water that legal boundary runs out into **St. Louis**: the city limits, the county's central-corridor municipalities (centroid 38.56–38.69 N, east of -90.43, plus Beverly Hills, Uplands Park and the two Veldas on its north edge) with every enclosed hole filled, and East St. Louis (TIGER place `1722255`), less TIGER's river polygons | the population the cover distribution is taken over, and the clip that drops New Jersey — and, in the Bay Area, the bay itself and southern Marin |
| canopy | **NYC**: the 2017 LiDAR tree canopy, ArcGIS `TreeCanopy2017_Simplified_1ft`. **SF**: the 2013 Urban Forest Plan canopy analysis, DataSF `ni2e-vpbg`. **East Bay**: the Alameda / Contra Costa 1 m lidar canopy height model, thresholded and vectorized here (`scripts/alcc.ts` + `scripts/canopy-raster.ts`) **St. Louis**: EPA EnviroAtlas's 1 m land cover `SLMO_MULC` (classes 40 tree and 91 woody wetland), traced the East Bay way | the *measured* canopy footprint the cover field is blurred from, a committed source, magic `CNPY` — feeds the density blobs and, through them, routing; see below |
| canopy heights | **NYC**: the 1 m LiDAR canopy height model of Ma et al. 2023, figshare doi `10.6084/m9.figshare.20522895` (`NY_CHM_10Int260m.tif`, CC BY 4.0). **SF**: band 2 of the same 3DEP tiles the terrain overlay reads. **East Bay**: the Alameda / Contra Costa 1 m lidar CHM, the same raster its canopy cover is traced from **St. Louis**: Meta and WRI's global 1 m canopy height map, tile `023111311` (CC BY 4.0, web mercator), resampled into UTM 15N float32 tiles under `.cache/stl-chm/` | rasters cached but never committed; `tiler ingest` samples each per canopy polygon and writes the result *into* the `CNPY` file — a region may name several, and a polygon keeps the reading of whichever covered it — see below |
| paths | OSM pedestrian/park ways (footway/path/pedestrian/steps/cycleway/bridleway/track) plus park drives (roads closed to through motor traffic) and cemetery lanes, via Overpass | the park, greenway and car-free-drive network CSCL lacks; a separate committed source, magic `PATH` — see below and "Binary layouts" |
| sidewalks | OSM `footway=sidewalk`/`crossing`/`traffic_island` ways via Overpass; the city's own survey — NYC's planimetric SIDEWALK polygons, Socrata `52n9-sdep` (`sub_code` 380000 = street right-of-way), or SF's 2014 Sidewalk Widths study; and the `sidewalk`/`sidewalk:left`/`sidewalk:right`/`sidewalk:both` tags OSM puts on the **road** **St. Louis**: MSD's public sidewalk lines (`IGDS_LAYER='PUBSIDEWALK'`), probed per side — see "St. Louis" under "Adding a city" | the ways are a committed source, magic `SWLK`; the three together settle the four per-side sidewalk bits of every offsetted `STRT` record, and the ways themselves are the walking network wherever they exist — see below and "Binary layouts" |
| ferries | the two NYC ferry GTFS feeds — Staten Island Ferry (NYC DOT) and NYC Ferry (Hornblower, via Connexionz) | consolidated to a time-independent ferry graph, a committed source, magic `FERR` — OSM- and canopy-independent, read by a later phase's routing graph, not the cover pipeline; see below and "Binary layouts" |
| subway | the MTA's subway GTFS feed, `https://rrgtfsfeeds.s3.amazonaws.com/gtfs_subway.zip` | the 29 routes as 91 polylines (every shape variant the feed runs that draws track nothing else does) and the 496 stations, with the colors and names the MTA publishes for each route and, per station, the set of routes that genuinely serve it and the complex `transfers.txt` puts it in; a committed source, magic `SBWY` — **display only**, it enters no routing input (the rail a route rides comes from `TRNS`); see below and "Binary layouts" |
| transit (Bay Area) | SFMTA's Muni GTFS, `https://muni-gtfs.apps.sfmta.com/data/muni_gtfs-current.zip`, and BART's, `https://www.bart.gov/dev/schedules/google_transit.zip` — both keyless | Muni's rail (the six Metro lines, the F streetcar, the three cable cars) and **all six BART lines**, as 49 polylines drawn whole rather than cut at the region, and the 310 stations (no complexes: neither feed publishes a transfer between two of its stations), in the **same `SBWY`** blob New York's subway ships as; **display only**, it enters no routing input. Muni is San Francisco's alone; BART is what makes this a regional layer rather than a city one; see below |
| legacy | SF Legacy Business Registry (ArcGIS, Office of Small Business) and NY State Historic Business Preservation Registry (ArcGIS, State Parks) | businesses trading 50+ years, at their register's own point; a committed POI source, magic `LGCY` — overlay only, no per-edge byte; see "Binary layouts" |
| landmarks | **NYC**: LPC Individual Landmark Sites, Socrata `buis-pvji`. **SF**: Planning's Article 10 landmarks, `rzic-39gi`. **East Bay**: the California OHP's Built Environment Resource Directory for Alameda County, geocoded against the county's address points and parcels (`scripts/alameda.ts`). **St. Louis**: the city's `PDA/Historic_Landmarks/FeatureServer/3`, St. Louis County's `County_Landmarks` (demolished rows out) and the National Park Service's National Register points for East St. Louis (`scripts/stl-heritage.ts`) | designated historic/touristy sites as points — ~1.5k in New York, 458 in the Bay Area, 551 in St. Louis; a committed POI source, magic `LMRK` — fanned out into a per-edge routing discount, not the cover pipeline. **The East Bay's are a different kind of designation from the other two** — federal and state, not a local register, because neither Oakland's nor Berkeley's is published as data; see "Binary layouts" |
| art | **NYC**: PDC Outdoor Public Art Inventory (Socrata `2pg3-gcaa`). **SF**: the Civic Art Collection, the 1% Art Program and the StreetSmArts murals. **St. Louis**: the Regional Arts Commission's murals, `CDA/RAC_Murals/MapServer/14`. Everywhere: OSM `tourism=artwork` via Overpass | public art and murals (OSM carries the murals a city inventory is thin on), deduped by proximity; a committed POI source, magic `ARTW` — its own routing discount, distinct scenery from landmarks. The East Bay has no city inventory worth reading — Oakland's Socrata set is frozen at 2013 and 59 of its 90 rows share one placeholder coordinate — so its 371 works are OSM's, which the region-wide Overpass query already returns; see "Binary layouts" |
| highways | OSM big roads (`motorway`, `trunk`, `primary`, `secondary`, `tertiary`, each with its `_link` ramps folded in) and above-ground rail (surface, open cut, or elevated — anything not `tunnel`), via Overpass; tunneled roads are excluded too. **NYC** adds FHWA HPMS 2024 for New York (ArcGIS, `geo.dot.gov/.../HPMS_FULL_NY_2024/FeatureServer/0`), whose per-segment AADT matches NYSDOT's counts (`scripts/hpms.ts`) | the lines walking near is unpleasant, as polylines, each with a class byte and a severity byte; a committed source, magic `HWAY` — proximity to it is a per-edge routing *penalty* scaled by that severity; never itself routed; see "Binary layouts" |
| buildings | **NYC**: NYC Building Footprints, Socrata `5zhs-2jue` (`feature_code=2100` with a positive `height_roof`, feet→meters). **SF**: DataSF `ynuv-fyni`, whose rows carry their own LiDAR height (`hgt_median_m`) and ground (`gnd_min_m`). **East Bay**: Overture's footprints (ODbL) with the heights `tiler ndsm` measures off the 2021 county LiDAR, merged by `scripts/overture-buildings.ts`. **St. Louis**: the city's `BASEMAP/MapServer/3` footprints (`BLDGHEIGHT` feet→meters), the county corridor's and East St. Louis's from Overture, all measured off the 2017 Missouri and 2019 Illinois LiDAR and merged by `scripts/stl-buildings.ts` | 867,920 footprints in New York, 426,509 in the Bay Area and 181,344 in St. Louis, each with its roof height; a committed source, magic `BLDG` — the walls the **building-shade** factor raises to cast shadows, for both the shade overlay pyramid and the signed per-edge shade routing bake; see "Binary layouts" and "The LiDAR building surface" |
| landuse | NYC PLUTO, Socrata `64uk-42ks` (lots with `landuse` 1..5) | 788,591 tax lots, each with a land-use class byte; a committed source, magic `PLUT` — the commercial-vs-residential signal for the **commercial-area** overlay; see "Binary layouts" |
| industrial | **NYC**: PLUTO's tax-lot polygons, DCP's MAPPLUTO ArcGIS FeatureServer (`services5.arcgis.com/.../MAPPLUTO/FeatureServer/0`), `LandUse = '06'`. **SF**: DataSF Land Use `c5ge-t6pj` + Zoning `3i4a-hu95`, the rule in `scripts/sf.ts`. **East Bay**: Alameda County's assessor parcels (`services5.arcgis.com/.../Parcels/FeatureServer/0`), `UseCode` in the 4xxx industrial band, plus MTC/SFEI Existing Land Use 2020 for the tax-exempt land no roll carries (`scripts/alameda.ts`) | industrial land as **polygons** — 9,295 lots in New York and 6,269 parcels in the Bay Area (2,573 in San Francisco, 3,696 in the East Bay); a committed source, magic `INDL` — drawn as an overlay so the region's industrial land can be seen, and sampled per edge into the graph's industrial-frontage penalty (the GRPH industrial column). New York's geometry has to come from ArcGIS: the Socrata copy of PLUTO is lot centroids and its `geom` column is null on every row. See "Binary layouts" |
| historic | **NYC**: LPC **Historic Districts** ArcGIS FeatureServer (`services5.arcgis.com/Oos4pNA2538iVFA1/.../Historic_Districts/FeatureServer/0`). **SF**: DataSF **Historic Districts** `63x5-g3m4`, filtered to `a10='Listed' OR a11='Listed'`. **East Bay**: Oakland's `HistoricDistrict_API_shp` and the S-7/S-20 preservation combining zones (`services.arcgis.com/9tC74aDHuml0x5Yz`); Berkeley publishes none. **St. Louis**: the city's `PDA/Historic_Districts/MapServer/0` (National Register, local, certified local and landmark districts) and St. Louis County's `County_Landmarks_-_Districts_and_Subdivisions` | the designated historic districts as **polygons** — whole landmarked neighborhoods (Park Slope, Brooklyn Heights, Greenwich Village …; Jackson Square, Telegraph Hill, Alamo Square …; Old Oakland, Preservation Park, the Lake Merritt shore …), not the individual buildings `landmarks` carries; 159 districts in New York, 89 in the Bay Area (23 in San Francisco, 66 in the East Bay), 125 in St. Louis; a committed source, magic `HDST` — drawn as an overlay, and sampled per edge into the graph's historic-district discount (the GRPH historic column). Each place's obvious copy is a decoy: see "Binary layouts" |
| dining | NYC Dining Out `fpeh-f7ci` + OSM `outdoor_seating` via Overpass | outdoor-dining points; a committed source, magic `DINE` — a "cute" signal for the commercial overlay |
| openstreets | NYC DOT Open Streets `uiay-nctu` (non-school), sampled every ~10 m | Open Streets corridor points; a committed source, magic `OSTR` — a "cute" signal for the commercial overlay |

The commercial overlay's per-segment signals are then precomputed at **build time** by the commercial pass (run after the chunks pass): it snaps `landuse`/`buildings`/`dining`/`openstreets` onto each street segment by *frontage* (perpendicular, projection in-span) and writes `public/commercial/{x}/{y}.bin` (magic `CMRC`, 3 bytes/segment: commercial fraction, median roof height, flags for open-street/seating), one file per `STCK` chunk, gitignored. The overlay reads those and applies the gate (>50% commercial AND low-rise AND (open-street OR seating)) client-side, so its thresholds stay tunable without a rebuild. The **same gate** also runs at build time to emit the qualifying blocks' centerlines as `public/commercial-lines/<id>.bin` (magic `CMLN`, the `HWAY` single-ring-polygon layout without its class and severity bytes, gitignored), which the graph pass proximity-bakes into the per-edge commercial routing discount (the GRPH commercial column).

Only walkable road types are kept. Highways, ramps, driveways, ferry routes, u-turns and
non-physical segments are not part of the network a person walks. Bridges and tunnels come in
only when they carry pedestrians (`rw_type` 3/4 with `nonped != 'V'`) — that is what restores the
East River crossings — and every kept row is flagged (record byte 23) so a router can drop the
vehicular-only streets the overlay still draws.

A few CSCL segments pass every one of those rules and are still no street anyone should be routed
along. `CSCL_NOT_STREETS` in `scripts/streets.ts` lists them by `physicalid`, each with its reason,
and the ingest drops them whole, so they are neither drawn nor routed. The one entry today is
`133944`, an unnamed 2.5 km "street" that is Floyd Bennett Field's abandoned runway 06/24. Dropping
it strands, on purpose, the ~337 m of OSM paths that lead only onto it — way `418636922` (22 m) and
ways `418636926` and `418636929` (315 m) — which the island drop takes out of the graph and
`stranded.bin` out of the overlay; way `418637742` stays anchored. A general rule was measured and
not taken: every NYC segment lying along an OSM runway
(`aeroway=runway` or `abandoned:aeroway=runway`) is that runway plus Aviation Road (`133945`,
`167382`, `167383`), the park's open road laid on runway 15/33, which must stay; San Francisco and
the East Bay have none. Runway 12/30 enters from no source. If a CSCL release drops a listed
`physicalid`, the fetch fails and names it, so a stale entry cannot linger unnoticed.

### The measured LiDAR canopy (`CNPY` v2)

The map's cover is the **measured 2017 LiDAR tree canopy**, lightly blurred — not a point-KDE
inferred from the ForMS register. NYC Parks publishes the canopy as ~1.08 M simplified polygons on
a public ArcGIS feature service (`TreeCanopy2017_Simplified_1ft`), which `scripts/canopy.ts` pages
(2000 rows a page, ordered by `OBJECTID` so the `resultOffset` paging is stable) into lon/lat
rings, each page disk-cached like every other source read. It is land-clipped against the borough
polygons (the same ring-midpoint test the paths use, though the service is NYC-only and spills
essentially nothing), and encoded to `data/canopy/<id>.bin` in the **shared polygon byte-format**
(the `LAND` polygon header and varint-delta rings, see "Binary layouts") — `encodePolygons`'
layout, streamed from packed pages by `polygonChunks`, under its own magic **`CNPY`** so a canopy
blob self-identifies rather than masquerading as another polygon source. `binfmt.rs::read_polygons`
is already generic over the magic, so nothing in the tiler changes to read it.

This is the **cover source itself**: `tiler ingest` convolves the canopy indicator with a Gaussian
and samples it at each sidewalk offset, so the byte in every street and path density blob — and,
through them, the graph pass and the routing cost — is the blurred measured canopy. There is no
separate point-KDE lifting park interiors; the ForMS points now drive only the genus overlay (see
`crates/tiler/src/genus_field.rs`), not the cover field. Its area on land is ~a fifth of the city
(the published all-canopy figure is ~22%), recorded in the manifest as `field.canopy.squareKm`.

The canopy pass renders it into the cover **fill pyramid**, `public/tiles/canopy/{z}/{x}/{y}.webp`,
over the z9–z15 plan. The tile is a **value, not a picture**: each pixel's covered fraction is
quantized to a byte and written into **alpha**, with RGB left at zero, and the client colors it
with the shared ramp — canopy is a covered fraction in [0, 1), the very quantity the ramp is
defined over. The quantization is the one the baked LUT used (`round(cover × 255)`), so the shaded
tile is the old painted one pixel for pixel. The encode stays **lossy** WebP: its alpha plane is
compressed losslessly, so the cover byte survives exactly, and the constant zero RGB costs nothing.
A coarse grid over the ~1.08 M polygons
(CSR-style, like the tree index) hands each tile only the polygons it touches; each pixel's canopy
fraction is a 4× supersampled even-odd polygon fill averaged back down (so multipolygon holes
punch through and edges antialias), clipped to the land mask so nothing bleeds over water. A tile
with no canopy is the shared blank WebP. The client draws it with `components/canopy-layer.svelte`, a
bare `TileLayer` with no street-line companion — canopy is areal, not per-street.
`tiler build` runs it after the `chunks` pass; the pyramid is gitignored build output
like the rest of `public/tiles/`, rebuilt by `bun dev`/`bun export`.

**License:** NYC-public (NYC OTI / NYC Parks, 2017 LiDAR) — no ODbL entanglement, unlike the OSM
sources. Attribution: "Tree canopy © NYC OTI / NYC Parks (2017 LiDAR)". The authoritative 6-inch
land-cover raster (`he6d-2qns`, 1.33 GB, class 1 = Tree Canopy) is the documented fallback if the
polygon service disappears; the GeoTIFF crate it needs is now in the tree for the height model
below, so what keeps the polygon service preferred is only that it is the far smaller read.

#### Where nobody publishes polygons: the East Bay, and the raster→polygon step

New York and San Francisco are each handed canopy polygons by their city. **No Bay Area county
publishes any.** What Alameda and Contra Costa publish — jointly, from one unified point cloud — is a
**1 m canopy height model in feet** (AGOL item `7b57097b6b274419951ed51d0f6f20f4`), and beside it a
canopy-cover mask that is that model cut at 15 feet. So both of the pipeline's canopy inputs come out
of the one raster: `scripts/alcc.ts` reads it, thresholds it, and hands the mask to
`scripts/canopy-raster.ts`, which is the county-agnostic half — give it a binary mask and its grid
and it gives back lon/lat rings. The county's own cover product is not fetched: it would be the same
threshold of the same cells, arriving as a second 200 MB download that could only ever disagree.

The **height floor is the publisher's own**, 15 ft ≈ 4.6 m: "pixels that contain a lidar return
greater than or equal to 15 feet above the ground". Taking it rather than inventing one means the
polygons here *are* the county's published canopy cover, and it is also the number that separates a
tree from the shrubs and the parked cars a point cloud sees. It has a cost worth stating: a young
street tree is not canopy until it clears the floor, where New York's and San Francisco's sources
have no floor at all — so the three cities' cover figures are not like for like.

The raster is read through the publisher's **tiled image service** rather than the 7.1 GB zip its
item also offers: the service caches it lossless (LERC, `maxZError` 0) on its OWN grid — NAD83(2011)
UTM zone 10N, 1 m cells, no resampling — so a region's window costs the tiles it covers instead of
two counties, and the bytes are the published bytes. (The zip is a single 5.9 GB member compressed
with Deflate64, which neither Bun, macOS's `unzip` nor libarchive can read.) The grid, the zoom level
whose cells are the raster's own meter, the cell type and the CRS are all **checked against the
service on every run**, because a cache rebuilt on a different origin would shift every crown by a
fraction of a tile rather than fail.

Tracing runs **per 256-cell raster tile**, so no polygon spans more than 256 m. That is a deliberate
cut: the East Bay hills carry canopy in single components kilometers across, and one polygon that
wide would be scanned in full by every map tile and every band of the height sampler it touches.
It costs the seams — two abutting polygons where there was one — and the cover field cannot tell the
difference, because the union of the pieces is the same set of cells.

The tracer walks the lattice of **cell corners**, not the cells, so every ring lands exactly on a
cell boundary and the union of what comes out is the mask itself rather than an approximation of it.
Diagonal neighbors are read 4-connected (two squares, never a bowtie), holes are nested into the
smallest outer ring that contains them, rings are simplified with Douglas-Peucker at **0.75 m**, and
components under **4 m²** are dropped as lidar specks — the transmission lines the publisher warns
are mapped as vegetation are the commonest kind.

Measured over the East Bay (8,505 raster tiles, 5,950 of them holding canopy): **469,286 polygons,
10.39 M vertices, 98.5 km² of canopy**, with 816,688 specks dropped holding 1.11 km², 1.1% of the
area. Simplifying at 0.75 m is most of what keeps that vertex count down: the rings trace
38,245,168 vertices and keep 9,733,115, for 0.37% more area. The download is 809 MB of LERC tiles
cached once, about four minutes on a warm connection.

**License:** public domain. Pacific Veg Map, which publishes it, states verbatim: "All of the map
data accessible via this site is in the public domain and is freely accessible to all". The item's
own license field carries a warranty disclaimer and no restriction. Attribution — a courtesy, not an
obligation — is "Canopy © EBRPD / CAL FIRE / Tukman Geospatial (ALCC 1 m LiDAR)".

#### The East Bay's two registers, one of them frozen

Oakland publishes an "Oakland Public Tree Inventory" that is maintained and answers today —
**70,420 rows, 68,281 of them standing trees** once the 2,139 stumps and empty plantings are
dropped, a trunk diameter on 100% of them (median 8 in) and a real genus on 99.8%. It is read live
and disk-cached like every other source. Its `Species___genus` values all carry a trailing space,
which is the sort of thing that silently splits a legend in two if nothing trims it.

Berkeley's is not maintained. The service the city's own hub links is token-protected, the Socrata
copy was delisted, and the only public copy left is a layer literally named **`Trees_Test`**, last
edited **2022-02-09**. Depending on that endpoint at build time would be depending on someone else's
staging table, so what the build reads is a **committed copy** of it,
`data/trees/berkeley-trees.json.gz` — 46,732 rows, 745 KiB gzipped, four values each (longitude,
latitude, species, trunk diameter), plus the service it came from and when. That is the same
treatment the raw ferry GTFS feeds get. `bun run scripts/east-bay-trees.ts --snapshot` rewrites it,
reading the layer straight rather than through the disk cache — a copy served from the cache would
carry today's date on the last copy's rows. Nothing in a build ever touches the live layer. Of its
rows **35,585 are standing trees**, once the 10,620 vacant planting sites, the 526 stumps and one
`#VALUE!` are dropped — a trunk on 97.7% (median 6.5 in) and a genus on 100%.

Berkeley's `GENUS` column is empty on every row, so the genus is parsed out of `SPECIES`, which holds
the scientific binomial. A named hybrid between two genera is written `x Cupressocyparis leylandii`
or `× Chitalpa tashkentensis`, so the marker is stripped before the first word is taken.

Five of the seven East Bay municipalities — Albany, Emeryville, Piedmont, Alameda and San Leandro —
publish no register at all. The genus overlay simply thins out over them; the cover field and the
shade do not, because neither reads these points.

Neither city states a license. Oakland's sits on its open-data hub with no terms; Berkeley's layer
credits Arborwell and the city's Parks and IT departments and states no restriction. Both are
credited in the About dialog as a courtesy.

#### How tall each polygon is

The polygons are a footprint — flat. Their **crown height** comes from a second, independent LiDAR
product: the 1 m canopy height model of Ma et al. 2023 (figshare doi `10.6084/m9.figshare.20522895`,
CC BY 4.0), a 47008 × 47697 uint16 GeoTIFF of **decimeters** over NAD83(2011) UTM 18N.
`scripts/chm.ts` downloads it once into `.cache/` (243 MiB, checksum-verified, never committed) and
`tiler ingest` reads it off disk: it projects every polygon vertex into the raster's UTM grid with
Snyder's transverse Mercator series (a round trip measures 0.06 mm, and a ±4 m registration sweep
peaks at no offset), fills each polygon even-odd at cell centers, and stores the **75th percentile**
of the cells it caught, in decimeters, in the file's trailing height region. It rewrites the `.bin`
in place, exactly as the density pass that follows it fills the density blobs — one `tiler ingest`
run does both, over the files scripts/tree-data-fetch.ts has just written.

Its LiDAR was flown in **August 2013**, behind a 2010 land-cover mask — so the heights are *older
than the 2017 footprint they are sampled onto*, and a tree planted or felled between the two is a
crown of the wrong height or a height with no crown. Recorded here because the vintage is nowhere
in the product's own name and it is the kind of thing a reader assumes matches its neighbor. New
York State publishes an open 2021 point cloud that would fix it, but as 1,749 raw `.las` tiles on
the order of 300-500 GB with no staged raster, so it is a pipeline rather than a swap.

The East Bay is the one part of the Bay Area that needs neither of the compromises below: the ALCC
CHM above **is** a canopy height model, of New York's kind rather than San Francisco's. Its publisher
zeroes every building footprint and every water body before shipping it, so the masking this pass
does is a second guard on it rather than the only one, and it could in principle be read unmasked.
`scripts/alcc.ts` cuts the tiles it fetched into single-strip float32 GeoTIFFs of **meters** as it
traces them — the one raster format the mosaic reader takes — so the cover polygons and the heights
under them are the same cells by construction. Nothing new was needed in the tiler to read them.
Verified against the product's own description rather than assumed: "Pixel values represent the
height of vegetation in feet", NAD83 (2011) UTM Zone 10, buildings and water set to 0.

San Francisco has no equivalent product, and takes its heights from **band 2 of the same 3DEP
topographic tiles the terrain overlay is built from** — the surface model less the terrain model,
which is height above ground. Same pass, two differences: the tiles are a *mosaic* of 651 separate
rasters rather than one file, so `ingest.json`'s `chm` names the list and its band and the tiler
lays a single virtual grid over their union (they share a projection, 1 m cells, and whole-meter
origins, all three checked rather than assumed); and the band is not a canopy product at all. It
measures whatever stood there — the Salesforce Tower reads 324 m in it. What makes it a crown height
is the masking, and only the masking: the polygons are measured canopy, so a cell is read only where
a tree was already mapped. **Never sample that band unmasked.** Cells still reading above 65 m,
taller than any tree in either city, are dropped rather than clamped — a clamp would keep a 200 m
tower and call it a 65 m tree — so a polygon straying onto a roof falls back to its real crown
cells, and one with none keeps the 0 that means unknown. Measured: that rejects 0.05% of the city's
canopy area, all of it downtown and along roof edges, and the run reports the upper tail
(p95/p99/max and the share above the cut) for exactly this reason.

Two rules under that ceiling belong to the mosaic path alone — New York's raster ships decimeters
already and is read untouched. A cell's meters round to the **nearest** decimeter rather than
truncating, because a published 21.3 m arrives as the float32 21.299999 and truncation loses the
tenth on about 5% of cells. And a cell under **half a meter** is dropped as ground rather than kept
as a low crown: a mapped canopy polygon is 4.57 m tall at the least, so a reading that low is street
or roof the ring simplification swept inside the crown, and a few of them pull a small crown's
percentile down by meters.

The two cities' numbers are not comparable as like for like, and the difference is the product, not
the trees: New York measures 46% of its polygons, median 15.2 m, IQR 8.2 m; San Francisco measures
75% of them, median 16.6 m, IQR 16.9 m. A crown-core threshold drops low canopy, which lifts the
floor and tightens the spread; a raw height-above-ground inside a polygon keeps the shrubs.

The CHM is a **thresholded crown-core product, not a canopy surface**: 95% of its cells are nodata
and its lowest real reading is 2.1 m, because everything shorter (and everything taller than 60 m,
to keep buildings out) was masked away. So a polygon can be real canopy and still catch no cell —
1.98% of them cover no cell center at all, and the thin fringes of a crown are masked. Those keep a
height of **0, meaning unknown**, which no real reading can collide with given that 2.1 m floor; a
reader must treat 0 as "no measurement", not as "flat". For NYC 46.15% of polygons carry a measured
height; because the ones that miss are overwhelmingly the tiny ones, those 46% are **96.56% of the
canopy area**. Area-weighted, the measured height runs 11.2–19.4 m across the interquartile range
with a median of 15.2 m, and 21.8% of the canopy area stands above 20 m.

372 of the raster's 137,264 internal tiles carry an LZW stream that will not decode; they sit in the
last 32-pixel column, east of the city, and hold no polygon cell at all, so the pass reports the
count and carries on rather than failing the build.

#### What the heights are for: the tree-shadow pyramid, and routing

**Everything under a bin index is per city.** A bin's key is `(declination band, hour angle)`, which
is latitude-free — that is what makes a clock scrub jitter-free — but the sun position that key
resolves to is not, and neither is the sunrise cut deciding which keys exist at all: a city further
south has winter bins a northern one does not. So the shade pass renders one city at a time, and the
pyramids, `buckets.json` and the `SHDB` directory all carry the city in their path. Two cities can
share neither a bin index nor a file.

The shade pass reads them alongside the building footprints and bakes a **second shadow pyramid**,
`public/tiles/tree-shade/<city>/<bin>/{z}/{x}/{y}.webp`, mirroring the building one
(`public/tiles/shade/<city>/<bin>/{z}/{x}/{y}.webp`) tile for tile: the same bin indices off the same
`buckets.json`, the same z9–z15 plan, the same lossless WebP of one flat slate where only alpha
varies, the same `MAX_SHADE_ALPHA * intensity * fraction` scale and 8-step quantization, and a tile
with nothing painted in it is not written at all — the client reads the 404 as transparent.

Two things differ from a building. A crown **floats in the air**, so no wall connects it to the ground
and its shadow is not a swept footprint but the union of its own **slices**, each swept between two
airborne cross-sections of itself. The crown is a spheroid spanning `CROWN_BASE_FRACTION * height` to
the full height — a point at the trunk, widest at the middle of that span, a point at the top — so
slice `j`, the outline inset by `j / 4` of the crown radius, is swept between the ground displacements
of the two heights where the crown draws in to that radius (each clipped to the same 500 m). Those
heights straddle the widest section, so the union comes out a lens: the shadow narrows at the end
nearest the tree as well as at its tip. The **0.4** is the crown BASE, an assumption anchored on crown
ratio (0.39–0.60 for hardwoods, Russell & Weiskittel 2011 Table 1) — crown length over tree height,
which is the quantity that means it. Where the crown is WIDEST inside that span is the unsourced half:
the published height-to-largest-crown-width work is all conifer, so the midpoint is taken. Casting the
whole crown from the polygon's own height instead would model it as a flat sheet at the top of the tree
and throw the shadow about a crown radius too far — far enough at a low sun to detach it from its tree.
`src/tiles/sweep.ts` cuts the same slices, or the client's swept
tiles and the baked pyramid would disagree at the handoff. And it is cast from the bin's **center
sun-disk sample alone**: a 10 m crown's
penumbra is ~5 cm against a 3.6 m pixel at z15, so the other five samples would paint the same
picture at six times the cost. Building footprints are punched out of the tree shadow exactly as they
are out of their own — shade landing on a roof is not ground shade — but canopy footprints are **not**
punched out of theirs, because the ground under a tree is where you stand and the shadiest place
there is. A polygon carrying the 0 unknown-height sentinel casts nothing, which leaves 3.44% of the
canopy area throwing no shadow.

The pyramid is **pure geometry**: no leaf-on/leaf-off opacity is baked into it. How much light a crown
stops is seasonal, and only the client knows the date, so the shade overlay's tile worker fetches both
pyramids for a tile and composites them per pixel,
`alpha_b + tau*alpha_t - tau*alpha_b*alpha_t/(MAX_SHADE_ALPHA*intensity)` — which is
`MAX*intensity*(1 - (1 - b)(1 - tau*t))`, the light that gets past a building AND past a crown, in
baked-alpha terms — with tau from `src/shade/phenology.ts` (0.814 in leaf, 0.40 leaf-off, ramped
across April and across October–November in a city that has a winter, and 0.814 all year in one whose
`City.evergreen` is set, the Bay Area). Drawing them as two stacked map layers would
source-over instead, which double-scales the cross term and comes out ~25% too dark where both fall.

The same crowns cast the same shadows across the **routing** edges, in the SHDB artifact below, and
the client composites them there with the same tau — so a shade-seeking route walks the tree line,
not just the north side of the street.

### The LiDAR building surface (`tiler ndsm`, the East Bay's roof heights)

Oakland and Berkeley publish no building heights worth the name. Overture carries a height for 59%
of downtown Oakland's footprints and 71% of Berkeley's, and where that height came from a
machine-learning model rather than an OSM tag it caps out at 32.5 m — every mid-rise flattened, and
Berkeley's Evans Hall given 25.5 m against a real ~40. Everything else enumerated (both cities' and
the county's own GIS, the assessor's roll, USA Structures, NGA 2012) is either collapsed the same
way or has no footprints at all. So the heights are **measured from the 2021 county LiDAR**, which
means building the surface product nobody staged.

`scripts/lidar.ts` fetches two things and reads neither. The **point cloud** comes from the Entwine
Point Tile indexes of `CA_AlamedaCo_{1,2,3}_2021` on `s3://usgs-lidar-public` — an octree of small
LAZ nodes addressed `depth-x-y-z`, walked from the root over the city's window, descending only into
nodes whose cube reaches it and stopping at the level whose point spacing is 1.83 m. Each level is a
spatially unbiased subsample of the whole cube rather than a tier of a pyramid, so truncating the
walk is a resolution cut and not a spatial one, and the levels above the last one are fetched too:
the rasterizer takes their union. One level finer costs 3.8x the bytes and moves a per-building
height by 0.74 m mean absolute, which no shade computation can see. All three subprojects are
queried and unioned — their index cubes overlap and their point coverage does not, so a window
inside subproject 2's stated bounds can hold none of its points and all of subproject 3's, which is
exactly what happens over Evans Hall. The **ground** comes from the staged 1 m bare-earth DEM of
`CA_AlamedaCounty_2021_B21`, picked by 10 km tile out of the project's own link list, from the
`prd-tnm` S3 mirror rather than rockyweb (24 MB/s against under 1). Both are US-government public
domain; every node and every tile is its own permanent `.cache/` entry, so an interrupted run
resumes where it stopped. The survey stages nothing for three of the region's twelve 10 km squares —
the bay-dominated southwest — and the flight's own ground-classified returns stand in for the DEM
cell by cell rather than square by square, which is also what a block lying across the seam between
two staged tiles needs: the output grid is snapped to the 500 m tile the mosaic is written in, so
every block in this region touches two to four staged tiles and none of them holds one whole.

`tiler ndsm --params .build/ndsm.json` does the rest, and reads only files. It decodes the nodes,
keeps the returns of **class 1** (the source's `surfaceClasses`) — this flight carries no building or vegetation class at all, so
roofs, walls, trees and rooftop plant are one class, and ground, water and noise are the ones that
leave — projects them onto the DEM's own UTM 10N grid, and bins them to **1 m cells holding the
highest return**. Subtracting the DEM cell for cell turns that into height above ground: the exact
shape of San Francisco's band 2, so the polygon sampler in `crates/tiler/src/heights.rs` reads it
with nothing changed but the ceiling that drops a cell (65 m is a defect for a crown and the Clorox
building for a roof). A footprint's height is then the same **75th percentile** a crown's is.

The **ground** mosaic goes through the same sampler for each footprint's base elevation, and it is
where "nothing changed" stops: an elevation is a different quantity from a height above ground, so
the sampler is told which it is reading. A height above ground is nothing at all at ground level and
never negative, and its floor says so at 5 cm; an elevation there is the tide line, which is exactly
where Alameda, Bay Farm Island and the ground around Oakland airport sit. Its floor is a nodata
cutoff instead, and its readings are counted from below sea level rather than from it.

The percentile is the whole trick, and cell-max binning is what lets it work unaided. A wall return
shares its cell with the roof edge above it and the maximum keeps the roof, so no footprint erosion
is needed; masts and antennas are real returns (one downtown roof of 84 m carries one at 126.7 m)
which is why the maximum itself is not taken; and the median reads the podium of a merged
tower-plus-podium footprint — Overture gives the Kaiser Center one polygon, whose median is 63 m
against its 119 m tower. Measured over the 32 downtown-Oakland buildings whose height is an OSM
tag: median error **-3.2 m**, mean absolute **5.5 m**, and 343 of the 345 footprints in the test
window get a height at all (the two that miss are sheds under 6 m2). Two towers read far under
their tags — 1900 Broadway at 10.7 m against 120.4, Forma at 3.0 m against 73 — because they were
building sites when the flight happened; that is the one failure the merge rule below has to catch.

`scripts/overture-buildings.ts` joins the readings back to the footprints they were taken under.
The footprints are **Overture's**, ODbL, read out of its GeoParquet the way `scripts/places.ts`
reads the places theme and clipped to the seven municipalities' own Overture outlines — 253,948 of
them. The merge is one rule: **the measurement wins**; an **OSM-sourced** published height replaces
it where the measurement lands under **70%** of the tag; a **machine-learned** height never
overrides a measurement at all. The threshold separates the one thing the flight cannot see from
everything else — 278 buildings take the tag, and they are the sites that were still going up in
2021 (1900 Broadway measures 9.7 m against its tagged 120.4, Forma 1.4 against 73), while the
lowest real tower measures at 0.85 of its tag. Evans Hall comes out at 49 m rather than the model's
25 because an ML height is never believed over a reading. A footprint with neither is dropped by the
positive-height filter every city's buildings go through: 1,385 of them, sheds of a few square
meters.

What that buys, measured over the whole region: **250,055 of 253,948 footprints get a measured
height, 98.5%**, against the **66.2%** Overture published one for at all, and 99.5% end up with a
height from one source or the other. Against the 5,605 footprints whose published height is an OSM
tag the reading is **+0.2 m median, 1.6 m mean absolute** — the citywide set is mostly houses, where
a roof plane is unambiguous; the ±5 m of the downtown table above is the towers, where a merged
tower-and-podium footprint has no single answer. The Ordway Building, the region's tallest, comes
out **123.3 m against a published 123.0**.

The costs, for the record: 26,610 cached point-cloud nodes and 9 staged ground tiles, 9.3 GB in
`.cache/`; 1.20 billion points binned into 1,542 tiles of surface and ground, 2.2 GB in `.build/`;
**32 minutes** of the tiler on half a laptop's cores, against the method's estimate of 3–5. The fetch
that fills the cache is another ~20, once. The estimate was made over Oakland and Berkeley alone;
the seven municipalities and the water between them are four times that ground.

### St. Louis's roof heights (the same pass, three more areas)

St. Louis runs the same two scripts as the East Bay, as three more entries in their per-area tables:
`AREAS` in `scripts/lidar.ts` (flight, window, and the part of the window the walk may enter) and
`FOOTPRINT_AREAS` in `scripts/overture-buildings.ts` (whose footprints, and how they merge). Each
area writes its own `.build/<area>-footprints.geojson` and `.build/<area>-heights.json`, and `bun run
build-stl-heights` runs all three. The walk is narrowed to the area's own land on a 100 m grid rather
than the window's whole box, which halves the county corridor's download.

- **The city** (`stl-city`): the city's own `BASEMAP/MapServer/3` layer, 101,000 rows paged by object
  id. `BLDGHEIGHT` is feet; 1,437 rows have none, 18 read under 2 m or over 200 m, 16 carry a
  demolition date and 6 are the same polygon twice, and all of those leave — 99,540 footprints. The
  city's heights agree with the 2017 flight (75th percentile **-0.56 m** median, 1.17 m mean
  absolute over 99,452 of them), except on a block-sized footprint holding a tower, where the city
  wrote the podium: One Metropolitan Square is 30.5 m in the layer and 171.5 m measured, One AT&T
  Center 68.6 against 177.6. So a footprint of **1,000 m²** or more that the city puts under **70%**
  of the measurement takes the measurement — 103 of them. Smaller ones are left alone: 565 of the 634
  that read 10 m over the city are garages under trees.
- **The county corridor** (`stl-county`): Overture's footprints (release `2026-11-18.0`) whose middle
  is on the land, outside the city and outside East St. Louis — 72,703. Same flight, same merge as the
  East Bay: 72,621 measured, 1,386 patched by an OSM tag. The flight is classified (class 1, ground,
  noise, water, bridge deck), and class 1 is still everything above ground. A tag over **130 m**
  patches nothing: one Clayton footprint is tagged 175 m and measures 0.7, and the corridor's tallest,
  the Plaza in Clayton, measures 112. Against 61,884 OSM-tagged heights: **+1.66 m** median, 2.58 m
  mean absolute.
- **East St. Louis** (`east-st-louis`): Overture's again — 9,135 — off the Illinois flight
  `IL_HicksDome_FluorsparDist_3_2019`, whose DEM is staged on zone 15 along its west edge. The
  delivery is in US feet, but EPT's z is meters: its ground returns sit on the DEM within 0.2 m. That
  flight has vegetation classes and no building class, and roofs land in classes 3-5 as often as in
  1; class 1 alone reads houses 3 m under their tags, so the surface is classes **1, 3, 4 and 5**:
  **+1.21 m** median, 1.74 m mean absolute against 6,969 tags.

A county or East St. Louis footprint whose middle falls inside a city footprint is dropped (22 of
them): the city's line runs through buildings. The result: 181,344 footprints, median 6.9 m, p99
18.6 m, tallest 177.6 m. The Gateway Arch is in no source.

The costs: 5,666 point-cloud nodes, 2.8 GB, and 15 staged ground tiles in `.cache/` (the ground tiles
are the ones `scripts/elevation.ts` already fetches for St. Louis, plus two off-land squares in the
city's box); about a minute of the tiler per area on four threads, 2.4 GB at most. The Overture read
takes four minutes once.

### The pedestrian and park paths (`PATH` v1)

CSCL is a *street* centerline: it carries almost none of the interior of a park. Central Park is
21 km of CSCL path against 89 km in OSM; Prospect Park is 1.3 km against 51 km — the router
cannot enter their interiors at all. So OSM's pedestrian and park ways are ingested as a second
committed network, `data/paths/nyc.bin`, magic `PATH`. Its byte layout is **STRT's exactly**,
so `binfmt.rs` reads it with the same code (`read_paths`) and `tiler ingest` samples it with
the same loop; only a few record fields are reinterpreted (see "Binary layouts").

The Overpass filter is a union of two kinds of clause, the walking net and park drives, and a
second query adds a third kind, cemetery lanes.

The **walking net** is the dedicated foot and park ways:

    way["highway"~"^(footway|path|pedestrian|steps|cycleway|bridleway|track)$"]
       ["footway"!~"^(sidewalk|crossing|traffic_island)$"]["access"!~"^(no|private)$"]
       ["area"!="yes"]["indoor"!="yes"]["foot"!~"^(no|private)$"]

`footway`/`path`/`pedestrian`/`steps` are the core; `cycleway` brings the greenways (a bike-only
segment carries `foot=no` and drops out); `bridleway` is the Central Park bridle path; `track` is
park maintenance road. Bridge and tunnel promenades already ride in here — the East River bridges'
paths are `footway`/`cycleway`, so Brooklyn/Manhattan/Williamsburg/Queensboro are captured (the
Verrazzano is not: every one of its ways is `highway=motorway`, `foot=no`, `bicycle=no` — there is
no shared-use path on it in OSM). **`footway=sidewalk`/`crossing`/`traffic_island` are excluded here**
and fetched as their own extract instead (`SWLK`, below), because the graph reads them under a
different rule — they are the sidewalk network, not walks beside it, so none of the dedup bands the
paths go through may touch them. `area=yes` (plazas) is not an edge; `access`/`foot` `no`/`private`
and `indoor=yes` are not walkable.

**Park drives** are roads open on foot but closed to through motor traffic — Central Park's East /
West / Terrace Drives, Prospect Park's loop. The signal is `motor_vehicle`=`no`|`private` on an
ordinary road class (`unclassified`/`service`/`residential`/`tertiary`/`living_street`), minus
`service`=`driveway` and its kin (the private stubs). A merely-`private` road must also carry an
affirmative pedestrian signal — a `foot`=`yes`|`designated` grant, or a `name` — so gated driveways
lacking one stay out. This is why `highway=service` is not excluded wholesale: West Drive is a
`service` road. Whatever still leaks through and coincides with a real street is deduped against
CSCL by the graph conflation, so double-counting a named residential block is self-correcting.

**Cemetery lanes** are the avenues a cemetery's footpaths hang from. They are plain
`highway=service` — Green-Wood's "Sassafras Avenue" and "Summit Avenue" carry `access=permissive`,
Mount Lebanon's `access=unknown`, and Oakland's Mountain View names none of its lanes — so neither
clause above admits them, and the footpath networks ending on them were dropped whole as islands.
A second query (`overpass-cemetery-lanes`) fetches every `landuse=cemetery`/`amenity=grave_yard`
way and relation in the box with its geometry, plus the `service` ways touching one of those areas;
`cemeteryLanes` then keeps a way only when at least 80% of its length lies inside a cemetery
polygon (so a lane through the gate keeps its stub outside the fence, and a public road along the
wall does not qualify), and applies the same exclusions as a park drive: no `service`=`driveway`
or its kin, no `access`/`foot` `no`/`private`, no `area=yes` or `indoor=yes`. No name is required;
the polygon is the guard. Opening hours are not modeled: a cemetery lane routes at any hour.

**Golf courses' own paths are dropped** as each way is read (`pathWayOf`, so the cemetery lanes
cannot bring one back): any way tagged `golf=cartpath` or `golf=path`, whatever its `foot` tag says.
On a course `foot=designated` means golfers — 96 of New York's 100 stranded `golf=path` ways carry
it, at LaTourette, Silver Lake, Douglaston, Forest Park and Van Cortlandt — so it grants the public
nothing. A public path that merely crosses a course, like Van Cortlandt's greenway, carries no
`golf` tag and stays. `golf_cart=yes` alone only lets carts share a path, and no polygon test is
run: the untagged ways inside course boundaries are few and include exactly those public crossings.
On the 2026-09-25 build the two tags account for every golf way the island drop stranded but 2
(0.1 km): 139 ways, 38.2 km in New York and 68 ways, 29.2 km in San Francisco. They also take out
cart paths the graph routes today, where one touches the network: about 34 ways (17 km) in New York
and 166 (46 km) in San Francisco.

The ways are land-clipped against the borough polygons — a
way is kept if its midpoint or either endpoint is on land, which drops the New Jersey and
Westchester spill the bounding box reaches — densified to 25 m, degenerate ways under a meter
dropped, and their names **uppercased** so the client's prettifier renders "BOW BRIDGE" as "Bow
Bridge". `tiler ingest` fills their density blob from the same canopy field the streets use: a
path is its own walking surface, so it is sampled once on its line and that one value stands for
both sides.

The paths carry honest cover and are conflated into the network: the graph pass reads them into the
GRPH routing graph and the chunks pass appends their segments to the street chunks the client draws,
so a route can follow a greenway or step street rather than only the CSCL centerlines.

Overpass — which fetches both the paths and the OSM trees — is the flakiest thing in the pipeline:
the query rotates over three mirrors, backs off in minutes rather than seconds, and must send a
`User-Agent` (an anonymous client gets a 429 on sight). Everything is cached, so this is a one-time
cost.

### The sidewalks (`SWLK` v1)

The clause above's exact complement, fetched as a fourth committed network,
`data/sidewalks/nyc.bin`, magic `SWLK` — the same highway classes and the same walkability
filters, keeping the three `footway` values the walking net drops:

    way["highway"~"^(footway|path|pedestrian|steps|cycleway|bridleway|track)$"]
       ["footway"~"^(sidewalk|crossing|traffic_island)$"]["access"!~"^(no|private)$"]
       ["area"!="yes"]["indoor"!="yes"]["foot"!~"^(no|private)$"]

Traffic islands come along because crossings chain through them: leave the islands out and every
median crossing is cut in two. Clipping, densification and name-uppercasing are the paths'
exactly, and the layout is STRT's, so one reader serves it.

The extract does two jobs. It is what the **per-side STRT bits** are matched from (a side counts as
mapped when a sidewalk runs alongside it over most of the block), beside the second source those bits
carry — the city's own **survey**, which in New York is the planimetric **SIDEWALK polygons**
(`52n9-sdep`, `sub_code` 380000 = street right-of-way), probed at the derived sidewalk position to
say whether the city drew a sidewalk there. The sibling *"Sidewalk Centerline"* layer (`a9xv-vek9`)
is **not** that source and is not read: its capture rules take interior-campus walkways and
explicitly exclude right-of-way sidewalks, so it cannot answer the sidedness question at all. And it
is the geometry itself: the graph pass makes these ways the walking network wherever they exist
("the sidewalk network", below), which is why the extract is committed and frozen rather than four
bits derived from it.

Measured over the 10,521 km of offsetted CSCL centerline the bits cover: OSM maps sidewalks on
both sides of 70.0% of it, one side of 13.4%, neither of 16.6% — but that is far from uniform
(Brooklyn 7.6% unmapped against the Bronx's 40.5%, in contiguous neighborhoods that do have
sidewalks), which is exactly why the survey bit is carried alongside rather than OSM's absence
being read as absence: OSM's silence is ambiguous — a mapping gap or no sidewalk — where the
survey's is authoritative. The survey draws both sides of 72.3%, one of 16.2%, neither of 11.5%.

**The survey probe's stations are the centers of equal pieces of the segment**, not every 15 m from
its start: a CSCL segment ends at a junction, so a station on an end vertex probes across the cross
street's roadway, and a segment under one step is decided by that one station alone. **And the fan
at each station is wider where CSCL records no `streetwidth`**, since the offset it fans around is
then the 30 ft citywide median standing in for an unknown rather than a measured width. Neither
makes the probe's false negatives uniform — DESIGN.md, "Whether there is pavement at all", carries
what is left of them by segment length and by whether a width was recorded.

### The sidewalk tags on the road itself

OSM records a pavement two ways, and the extract above is only one of them. The other is a tag on the
**road**: `sidewalk=both|left|right|yes|no|none`, or the per-side `sidewalk:left`, `sidewalk:right`
and `sidewalk:both`. It says on the centerline what a drawn footway says by being drawn, and which
form a city uses is a mapping culture rather than a fact about its streets — San Francisco and New
York draw the ways, the East Bay largely tags the roads. A pipeline that reads only the ways
therefore sees a fraction of what OSM knows in a city that tags. Fetched by the four keys, over the
road classes a city centerline can be (motorways excluded — no centerline here is one, so a tagged
motorway could only match the frontage road beside it):

    way["highway"~"^(trunk|primary|secondary|tertiary)(_link)?$|
        ^(unclassified|residential|living_street|service|road|busway)$"]["sidewalk"]   (and the three
                                                                                       sided keys)

**Three states, not two.** `sidewalk=no` and `sidewalk=none` are a mapper saying the curb is bare,
which is *not* what an untagged road says — that one says nothing at all, and the difference is the
whole reason two sources are needed in the first place. So a side is `paved`, `bare` or `unstated`.
`sidewalk=left` states the left curb paved and the right one **bare**, since the value means "on the
left side only". `sidewalk=yes` predates the sided values and the wiki deprecates it in their favor;
it asserts a pavement without naming a curb, and both sides is the only reading that keeps the
assertion. `sidewalk=separate` states **nothing**: it says the pavement is drawn as its own way,
which is the question the mapped bits already answer, and it says nothing at all where the way it
points at was never drawn. The side-specific keys override the generic one, which is the convention a
mapper refining `sidewalk=both` into `sidewalk:left=no` relies on. Only `paved` sets a STRT bit — the
bits hold presence and the gate is an OR over them — so a stated bare and an unstated side leave the
same four bits, and they are held apart anyway because a region that is largely unstated is missing
*data* where one that is largely bare is missing *pavement*.

**Matched to the centerline, not added to the network.** A tag is a statement about a road this
pipeline already has from the city, so it is read against it: at each station every 20 m, the nearest
tagged OSM road running the same way within **12 m** is that street (the two datasets draw it within
a meter or two of each other, and the grid puts the next parallel road most of a block away), and its
two curbs are read off it — **turned round** where OSM digitized the street the other way, since the
tag's left and right are the way's own. Only the nearest piece at a station is read, so a tagged
service spur that grazes the radius cannot outvote the road the station stands on, and a side is
decided by the same "half the stations, not one lucky point" rule the other two sources are read
under, over *all* the segment's stations: a tag on a fifth of a block is not a statement about the
block.

**The city's own survey answers first, and the tags only fill the sides it leaves unstated.** The two
are deliberately not unioned and the order is not a preference between equals: a municipal survey is
one trace of the whole city where a tag is one mapper's note on one way, and a city that already has
a survey must not have its numbers moved by a source it never used. New York's polygon probe answers
every side of every street — where it draws no polygon the curb is bare, which is what makes it
authoritative — so New York never reaches the tags at all, and its `STRT` record table came back
byte-for-byte identical when they were added. San Francisco's widths study answers the segments that
carry a row and leaves the ~6% that do not unstated, which the tags then fill. **The East Bay has no
survey, so the tags are the whole of its answer.**

Measured over the Bay Area box: 24,309 roads carry one of the four keys and 18,913 state a side.
Over the East Bay's 2,709 km of offsettable centerline — 5,418 km of side — the tags state 2,050 km
of side paved (37.8%), 600 km bare (11.1%) and leave 2,767 km (51.1%) unstated. Across the whole
region they added 2,195 km of paved side and 695 km of stated-bare side on sides the survey was
silent on. New York's 35,991 tagged roads (13,700 of them stating a side) add nothing, by
construction.

### The ferry network (`FERR` v2)

CSCL and OSM carry the *piers*, but not the crossings over the water between them, so a route can
walk to a terminal and no further. The two NYC ferry GTFS feeds fill that in as a third committed
network, `data/ferries/nyc.bin`, magic `FERR`. This is a data-ingest step only: it neither snaps
stops to the routing graph nor touches the tree-cover manifest — a later phase reads it into the
graph and prices the crossings.

The feeds (`scripts/gtfs.ts` downloads and parses them, `scripts/ferries.ts` consolidates and
encodes):

- **Staten Island Ferry**, NYC DOT — `https://www.nyc.gov/html/dot/downloads/misc/siferry-gtfs.zip`.
  Its Akamai edge 403s a non-browser client, so the fetch sends a browser `User-Agent`; its files
  are nested under a `siferry-gtfs_<version>/` folder, matched by basename.
- **NYC Ferry** (Hornblower), served through Connexionz —
  `https://nycferry.connexionz.net/rtt/public/utility/gtfs.aspx`.

`scripts/gtfs.ts` is dependency-light: it parses the zip's central directory by hand and inflates
each entry with `node:zlib`, and parses the CSV tables (RFC 4180 quoting, CRLF, a stripped BOM)
itself — no zip or csv package. Each download is disk-cached (base64, keyed on the URL) like every
other source read, but **expires after a week**: an agency posts a new zip every few weeks and the
calendar in the old one runs out, so a cached feed that never expired would go on building a
timetable nobody runs (a Muni feed of 2026-08-17 was still in use a month later). A stale entry
prints one line and is downloaded again; `--offline` (or `OFFLINE=1`) takes the cached copy whatever
its age and fails if there is none. The ingest also **freezes the two raw feed zips** under `data/ferries/`
(`siferry-gtfs.zip`, `nycferry-gtfs.zip`, both LFS-tracked) so a future time-of-day pass can
re-derive from the exact feeds a build read.

**Time-independent consolidation.** The whole schedule collapses to one representative value per
segment:

- **Active services only.** A `service_id` counts if `calendar.txt`'s date range covers the build
  date *and* it runs at least one regular weekday — which drops an expired feed and the all-zero-mask
  services (SI Ferry's `holiday`/`threeboat`) that `calendar_dates.txt` only substitutes in on
  specific dates. `calendar_dates.txt` is read to confirm it adds no otherwise-inactive regular
  service (for both current feeds it does not); `frequencies.txt` is honored if present, but SI
  Ferry's is empty and NYC Ferry ships none.
- **Ferries only.** Only `route_type` 4 (ferry) trips are kept; the NYC Ferry feed also carries its
  free shuttle-bus routes (`route_type` 3, the Rockaway East/West shuttles), whose street-corner
  stops are not crossings and are dropped. The **Rockaway** ferry terminal is also excluded for now
  — the peninsula is not connected to the routable walking network, so a ferry-only stub there would
  route nowhere; revisit once that connection is modeled.
- **Segments.** Every active trip is cut into consecutive-stop pairs (stop *i* → *i+1* by
  `stop_sequence`), keyed by the *unordered* pair (so both directions fold together). Stops from the
  two feeds are namespaced by feed, so the two St. George berths are **not** fused — that
  cross-feed conflation is the routing graph's job.
- **Route name.** Each segment records the display name of its **primary route** — the `route_id`
  serving the most of its trips (ties broken deterministically), read as `route_long_name` (else
  `route_short_name`). Both feeds put the real name in `route_long_name` ("Staten Island Ferry",
  "East River"; `route_short_name` is the bare code "AS"/"ER" or empty). A later phase labels a
  ferry maneuver with it ("Take the East River ferry to Wall St/Pier 11").
- **Crossing time** = the median over all trips of (arrival at the next stop − departure at this
  one).
- **Headway** = the median gap between successive departures serving the segment. Gaps are taken
  *within* one service and one direction (a weekday gap is never differenced against a weekend one),
  then pooled across both. A segment served only by single trips has no gap, so its wait falls to the
  cap.
- **`rawTimeSeconds = medianCrossing + min(headway/2, 600)`** — the crossing plus half a headway of
  expected wait, capped at ten minutes. This single combined value is the only time the artifact
  carries; a later phase's discount multiplies it whole.

**Geometry.** Each segment carries the ferry path polyline for drawing: the sub-path of the trip's
`shapes.txt` shape between the two stops. `shape_dist_traveled` is empty in both feeds, so each stop
is projected to its nearest shape vertex (forced monotonic along the trip) and the shape slice
between them is taken, capped by the two stop coordinates; a segment with no shape falls back to a
straight line (no stored geometry). Stops stay in geographic lng/lat with their GTFS name.

One berthing maneuver is trimmed by hand. A published shape includes the boat's move into its
berth, and at **Wall St/Pier 11** four of the seven shapes calling there run 186 m north-west past
the slip, reverse (178.9-179.9 degrees) and come back the last 70 m into the pier — which draws as a
spike over South Street. Those four vertices are dropped, so the line runs from its last approach
vertex (115 m out) straight into the pier; the polyline still begins and ends at its two stop
coordinates, which the graph pass depends on. This is one named place, not a rule: the sharpest
genuine course change near a terminal anywhere in either feed is 127.5 degrees at 100 m out (the
East River line swinging into Dumbo/Fulton Ferry), so a threshold would have little room and could
trim a route that doubles back to serve two piers on one shore. The next pier that draws badly gets
its own line.

### The subway route lines and stations (`SBWY` v3)

`scripts/subway.ts` (`bun run build-subway`) reads the MTA's one subway GTFS zip — 5.3 MiB, cached
by `cachedFile` on the same week-long expiry as every other feed — and writes `data/subway/nyc.bin`, the route geometry and the station markers the
map draws the system with. **Display only.** Nothing here reaches the routing graph, the key space or the tile build: the
rail a route actually rides is baked from the same feed by `scripts/transit.ts` (`TRNS`), which is a
different artifact. `serve-sources.ts` copies it to
`public/subway/<id>.bin` for the client, and it is not in the manifest — the same place `FERR`,
`LMRK`, `ARTW` and `HWAY` sit, all of them committed sources that no cover-pipeline layer owns.

**Colors and names come from `routes.txt` and nowhere else.** `route_color` is the hex the MTA
publishes and it is *not* the palette people remember: at the 2026-05-26 feed the 1/2/3 are
`D82233`, not the old `EE352E`, and the A/C/E are `0062CF`, not `0039A6`. The file also carries
`route_text_color` (the color of the letter inside the bullet), `route_short_name` (the "1", "A",
"S" a rider says) and `route_long_name` (the corridor). All three shuttles are short-named `S`, so
only the long name — "42 St Shuttle", "Franklin Avenue Shuttle", "Rockaway Park Shuttle" —
distinguishes them.

**Which services.** `route_type` 1 is the subway, 28 routes. The feed also carries the Staten Island
Railway as `route_type` 2, and it is **kept**: it is drawn on the MTA's own subway map, it is inside
the fare system, and this map covers Staten Island, so leaving it out would blank a whole borough
while every other borough drew its lines. That makes 29 routes. The diamond expresses (`6X`, `7X`,
`FX`) and the `Z` are separate routes in the feed and stay separate here — they retrace their
parent's track, so a renderer that wants one line per corridor can skip them by short name.

**The stations.** GTFS models a station as a *parent* stop (`location_type` 1) with one child
platform per direction sitting at the same coordinate, so the parents are what a marker wants:
drawing the platforms would put two markers a few meters apart at every station. That gives **496
stations** — 475 subway plus the SIR's 21 — and this feed leaves none of its 992 platforms
parentless, so the fall-back to a platform standing in for itself has never fired. Each station
carries the set of routes serving it, taken from the trips of a kept route that stop at it, in both
directions and on every shape variant — which routes call at a station is a fact about the schedule,
not about what got drawn.

**A route that runs once is not a route that serves the station.** A raw count of callers labels 96
St-2 Av with three routes, as though the N and the R belonged there beside the Q, when the schedule
says Q 859 trips, N 12, R **one trip in the whole feed**. So a route enters a station's mask only
when it clears a floor on the *share of that route's trips* that stop there. The 2026-05-26 feed
splits the two kinds of service apart cleanly: of the 1,028 station-route pairs, **956 stand at
10.09% of the route's trips or more and the other 72 at 3.38% or less, with nothing in between**.
Any floor from 3.4% to 10.1% therefore keeps exactly the same 956 pairs; the constant, `5.8%`, is the
geometric middle of that empty band. What it removes is rush-hour put-ins and reroutes: the W's 24
Brooklyn stations, 2–5 trips each, from DeKalb Av down Fourth Avenue and out the Sea Beach and West
End lines; the 5's 10 in Brooklyn (1–24 trips) and 9 up White Plains Rd (22–27); the 2's 10 to New
Lots Av (9); the R's 7, one trip apiece, four of them the Second Avenue stations; the A's 4 to
Rockaway Park (10); the E's 4 out to 179 St (2–14); and the N's 4 up Second Avenue (12). No station
loses every route, so the count stays at 496; the widest mask drops from six routes to five (DeKalb
Av loses the W's five trips) and 199 stations are left with a single route.

**Which stations are one place: the MTA's own answer, not ours.** The map draws one marker per
*complex*, not per station record — Times Sq is one marker, not five — and which records make a
complex comes from `transfers.txt`, the table the agency uses to say a rider may walk from one stop
to another. The 2026-05-26 feed carries **613 rows: 463 of them a station to itself** (its in-station
transfer time, which says nothing about complexes) and **150 between two different stations**, which
after resolving both ends to their parent station — the rows are keyed on stop ids that may be
platforms — are **75 distinct pairs**. Their connected components are the complexes: **444 over the
496 stations**, 35 of them holding more than one station and the largest holding five (the four Times
Sq records plus 42 St-Port Authority Bus Terminal). Each station record carries its component's id,
numbered from 1; `0` means the feed published no station-to-station transfer at all.

The client merges on that id and on nothing else where it is set (`src/subway/format.ts`), which
changes 17 places against the distance-and-name rule it replaces:

- **It splits Rector St.** The 1's station (`139`) and the N/R/W's (`R26`) are **49.5 m apart under
  one name with no passage between them**, and no transfer row pairs them. Nothing else in the file
  could tell that pair from Fulton St, and the old rule merged it.
- **It joins sixteen complexes the geometry could not reach**, because a complex is a passage, not a
  distance: Cortlandt St, World Trade Center, Park Place and Chambers St as one marker over **435 m**;
  Times Sq-42 St to 42 St-Port Authority Bus Terminal (386 m); 59 St, Lexington Av/59 St and
  Lexington Av/63 St; 14 St, 6 Av and the L's own 14 St; Court St to Borough Hall; Court Sq to Court
  Sq-23 St; Broadway-Lafayette St to Bleecker St; Lorimer St to Metropolitan Av; 5 Av to 42
  St-Bryant Pk; 51 St to Lexington Av/53 St; Brooklyn Bridge-City Hall to Chambers St; Botanic Garden
  to Franklin Av-Medgar Evers College; New Utrecht Av to 62 St; Livonia Av to Junius St.

That is **463 markers before and 444 after**, and it leaves Fulton St (four records), Times Sq, and
Jackson Hts-Roosevelt Av with 74 St-Broadway one marker each, and the three Canal St stations — the
J/N/Q/R/W/Z/6 complex, the 1 at Varick St and the A/C/E at Sixth Av — the three separate stations
they were.

**The floor is on the masks and nothing else.** Every shape a route runs is still drawn, so a line
that passes through a station whose mask no longer names that route is correct and expected: the
track is there, the service is not.

**Every station sits on a line of every route that serves it.** The check measures the whole
geometry — the true perpendicular distance from the station to the nearest segment of any drawn line
of that route — and all **956 pairs are within 8.5 m**, all but one within 4.3 m. The one is 96 St-2
Av on the Q: all nine of the MTA's Q shapes stop 103 m short of the terminal platform, so no variant
of the route reaches it and none can be swapped in. Instead both drawn Q lines are **run on 103 m
along the heading their own last segment arrives on**, up Second Avenue, which leaves the platform
8.5 m off the axis (that heading is 4.6° off the bearing to the platform). That is the only
extension in the file, and the rule that made it is deliberately narrow: at most 250 m of run-on, at
most 25 m of offset, and the station must lie *ahead* of the line's end. Anything else is reported
and left alone — track that bends toward a marker is invented track.

Stations are sorted south to north, then west to east, then by name — the order the point sources
are written in.

**Which shapes — all of them.** A route runs up to 35 shape variants (35 for the 5 alone): each
direction, express and late-night patterns, rush-hour put-ins, reroutes. **Every one is drawn.** A
variant is real service on real track, and thinning them to a representative set is a rendering
decision the ingest has no business making — several variants of a route sharing a trunk is the
renderer's problem, solved with an offset, and it cannot be solved at all with data that was thrown
away. Two things are dropped, and only two:

- **Exact duplicates.** A variant whose vertices are identical to one already taken adds nothing a
  renderer can see. Variants that merely *share* track are all kept.
- **Reverse-direction variants that retrace.** Every `direction_id` 0 shape is taken first; a
  `direction_id` 1 shape is then taken only if it covers track no shape of that route already
  covers. Coverage is measured on a ~30 m grid dilated by one cell — deliberately coarser than the
  two rails of a track are apart, so a shape running the opposite rail of one already drawn reads as
  covered — and the shape must add at least **20 cells, about 600 m**. That is above the few meters
  the two directions wobble apart at terminals and relay tracks and far below a branch, so a variant
  that shares a whole trunk and branches once is kept for the branch. Anything from 5 to 30 cells
  selects the same shapes out of this feed, so the number sits in the middle of a wide plateau
  rather than on an edge that decides anything.

Over the 2026-05-26 feed that is 133 direction-0 shapes, of which 42 are byte-identical duplicates,
plus **2 of the 124 direction-1 shapes** — the R's and W's West End line patterns, which run
southbound only and which nothing else in the file draws. That leaves **93 lines and 54,908
vertices** — 54,906 from the feed's shapes plus the one vertex each of the two Q lines gains from
the terminal extension above. Within a route they are ordered forward-direction first and busiest-first within a
direction, so a renderer that wants a single representative line can take the first of a route's
run.

#### San Francisco: Muni and BART (`SBWY` again, not a new format)

`scripts/subway-gtfs.ts sf` (`bun run build-subway:sf`) writes `data/subway/sf.bin` in the **same SBWY v3
layout** — same magic, same tables, no field added — from two feeds rather than one, because Muni and
BART are two agencies. The encoder, the variant selection and the transfer reading all live in
`scripts/subway-format.ts`, which both ingests write through.

| feed | url | key |
| --- | --- | --- |
| Muni | `https://muni-gtfs.apps.sfmta.com/data/muni_gtfs-current.zip` | none — the zip SFMTA's own GTFS page links, 10.0 MiB, feed of 2026-07-23 |
| BART | `https://www.bart.gov/dev/schedules/google_transit.zip` | none — 0.9 MiB, redirects to whichever dated zip is current (`google_transit_20260810-20270108_v02.zip` at the last read), so the cache key is on the stable URL |

**No key, deliberately.** 511.org's regional feed carries both agencies in one file and is the
obvious thing to reach for, but it needs an API key this pipeline does not hold — the same wall that
keeps San Francisco's ferries unbuilt — so the two publishers' own feeds are read directly. BART's
*other* endpoint, `api.bart.gov/gtfs/google_transit.zip`, is keyless too and serves a **2013** feed;
it is not used.

**What Muni contributes.** Its rail, and only its rail. `route_type` 0 is the six Metro lines (J, K,
L, M, N, T) plus the **F historic streetcar**, which runs the same Market Street rails and is on
Muni's own system map; `route_type` 5 is the three **cable car** lines (Powell-Hyde, Powell-Mason,
California St), kept for the same reason — scheduled rail service with published colors and shapes,
and a San Francisco transit map without the cable cars is not one. The feed's other 58 routes are
buses, which are not drawn here any more than they are in New York, and which alone would overflow
the station mask's 32 routes. That is **10 Muni routes**.

**What BART contributes.** The feed splits every line into two `route_id`s — `Yellow-S` (route 1) and
`Yellow-N` (route 2) — which are the two directions of one line down one pair of rails. They are
folded into one route per color, named by that color, exactly as `direction_id` 0 and 1 are folded
within a Muni route: the lower-numbered `route_id`'s shapes are the primary ones and the other's have
to reach track they do not already cover. Drawing them apart would put every BART line on the map
twice, in one color, under two names no station sign uses.

**Nothing here is clipped to the region.** This is the one source in the pipeline that is not, and
the exception is the point: every other one is cut at the land mask because every other one is walked
on, and ground outside the mask is ground the router would have to answer for. Rail is display only.
The Transbay Tube runs 5.8 km under the bay, which is not land; BART's lines run out to Antioch and
Berryessa; half its stations stand in towns the mask has never heard of. Cutting the shapes at the
shoreline severed the tube in the middle of the water, ended four lines on the bounding rectangle in
the Berkeley hills and at South San Francisco, and wrote **22 of BART's 50 stations**. What the feeds
hold is the network, so the network is what is drawn — all **16 routes**, both agencies whole.

The client half matches: `components/subway-layer.svelte` is the one overlay that passes its source no
`bounds`, since the region's rectangle is not this layer's extent and nothing in the manifest
describes what is. The worker's spatial index holds only what the file holds, so a tile past the
network draws nothing.

The extent still governs **search**, because a result is a destination and the graph can only route
to ground it was built over: `scripts/search-index.ts` keeps the stations that stand on the region's
land. That is the land and not the rectangle, which would still offer Daly City, Colma, Orinda,
Lafayette and El Cerrito Plaza.

**Colors, names and order.** All from `routes.txt`: Muni publishes a color and text color per
route (the Metro lines' own hues, `B49A36` for the F and all three cable cars) and long names in caps
("JUDAH", "MARKET & WHARVES"); BART's colors are the line colors, and a merged line takes its
primary route's long name ("Antioch to SF Int'l Airport SFO/Millbrae"). Neither feed publishes
`route_sort_order`, so the display order is built here and recorded in that field: Muni's rail and
the F, then the cable cars, alphabetically within each, then BART's lines in BART's own `route_id`
order (Yellow, Green, Red, Blue).

**The stations.** Muni's feed has no `parent_station` column *at all* — the column New York's ingest
collapses a station's platforms with — and it publishes one stop per curb, so an intersection served
both ways is two stops of the same name a median apart. Stops that **share a name and lie within
100 m** of one another therefore become one marker at their centroid carrying every route that calls
at any of them: 149 of the 152 same-named rail pairs are inside 100 m (76 inside 25 m), and the three
left out are genuinely different stops sharing a name (19th Ave & Randolph St is three stops spread
over 245 m). The rule runs over both agencies together; BART's own `parent_station` collapse happens
first, and its entrances (`location_type` 2) never appear in `stop_times` and so never reach it.
That is **310 stations** — 260 Muni, all in San Francisco, and all **50 of BART's**, from Richmond and
Antioch to Berryessa, Dublin/Pleasanton and Millbrae. Twenty-two of them stand on the region's own
land (eight in the city, fourteen in the East Bay); the other twenty-eight are drawn where the
network goes and are the ones search leaves out.

**Neither feed publishes a complex.** Muni ships no `transfers.txt` at all, and BART's 40 rows are
all platform-to-platform *inside* one station (`K10-1` to `K10-2` at MacArthur), so neither agency
says anywhere that two of its stations are one place. The complexes San Francisco's records carry
are the routing ingest's name joins ("Transfer complexes" under `TRNS`); a record in none carries
**0**, and the client merges markers on the geometric rule either way: records within 60 m, or
within 160 m under the same canonical name, unless both carry different non-zero ids.
That is 310 records down to **259 markers**, unchanged by the transfer work: the East Bay and
outer-branch stations are kilometers from anything and merge with nothing. 231 of those markers
stand on the region's land, which is the set search offers.

What the merge does *not* fold is a place the feed gives two different names — the Metro's
underground stations are named per direction ("Metro Powell Station/Downtown" and
"…/Outbound", 20-50 m apart), and Muni names a corner both ways round ("Church St & Market St",
"Market St & Church St"). 63 pairs of markers sit within 60 m of another, and picking a winning name
for them would be inventing one.

**A trap, since it cost a debugging pass:** a `route_id` is unique within a feed and **nowhere else**.
Muni's bus routes are named 1, 2, 5, 6, 7, 8 and 12; BART's `route_id`s for Yellow, Green, Red and
Blue are 1/2, 5/6, 7/8 and 11/12. Building the station masks against both feeds' routes at once hangs
a BART bit on every stop of seven bus lines — 689 stations instead of the 268 the file then held,
with the Red line calling at 172 of them. Each feed's trips are resolved against that feed's routes only.

Over these feeds, 92 shape variants have any geometry inside the region — 46 primary, 46
reverse-direction — and **54 lines with 10,000 vertices** are drawn from them: every primary shape but
the one byte-identical duplicate (BART's `001E_shp`), plus **2 of the 46 reverse shapes** — the F's
Jefferson Street loop at Fisherman's Wharf and the Powell-Hyde cable car's Washington Street leg, the
two places a Muni line genuinely runs back down a different street. The threshold that picks them up
is 5 grid cells of new track (~150 m) rather than New York's 20: San Francisco's reverse shapes
measure 0-4 fresh cells each except three, at 7, 8 and 10 (two of which are the same Washington
Street leg, so taking the first leaves the second retracing it), so anything from 5 to 7 selects the
same set — and 5 is inside the 5-to-30 plateau New York's own feed has. Drawing those two cuts the
stations sitting more than 100 m from a line of a route they are on from 12 of 404 station-route
pairs to 5, and the five left are terminal loops and a mezzanine entrance. Both figures are measured
over the region; BART's East Bay half adds 37 pairs and none of them are far, so the tuning this
paragraph argues is San Francisco's and is unmoved by it. The file is **48.9 KiB**.

#### St. Louis: MetroLink (`SBWY` again)

`scripts/subway-gtfs.ts stl` (`bun run build-subway:stl`) writes `data/subway/stl.bin` through the
same code as San Francisco: the script holds a per-city table of which routing feeds to draw and how
each folds its routes, so a new GTFS city is a table row, not a copy. The feed is Metro Transit's
`https://www.metrostlouis.org/Transit/google_transit.zip`, keyless but refused without a browser
`User-Agent` (which `scripts/gtfs.ts` already sends). It carries every bus too — 122 route rows — and
the rail is `route_type` **2**, not 0 or 1.

**The route ids are service periods.** Each line has a row per period, its id prefixed by it
(`19875B`, `20008B`, `20010B` are all the Blue Line, short name `MLB`; the `R` rows are the Red, `MLR`),
and each period's trips, shapes and services carry their own ids. So lines are matched on
`route_short_name`, never on `route_id`: the source keeps only `MLB` and `MLR` and folds every period
into one route, `metrolink:MLB` and `metrolink:MLR`, the ids `TRNS` uses. Colors are the feed's
(`333399`, `CC0033`). A period's short turns run both ways over one track, so only the busiest
direction-0 shape is primary and the rest are drawn only where they reach track it does not cover:
the Blue's run to Fairview Heights and the Red's to Mid America Airport. That is **2 routes, 4 lines,
5,685 vertices, 39 stations, 20.5 KiB** at the feed of 2026-11-25.

**The stations.** One stop per station, no `parent_station`, no entrances, no pathways and no
`transfers.txt`; all 39 are kept, the 12 in Illinois with them, since rail is drawn whole. The feed
names them in caps with a suffix ("8TH & PINE METROLINK STATION"); the shown name drops the suffix and
title-cases the rest ("8th & Pine", "UMSL North", "Forest Park DeBaliviere"). Four are underground —
**8th & Pine, Convention Center, Skinker and University City-Big Bend** — the stations OpenStreetMap
tags every platform of as `tunnel=yes`, `location=underground`. Laclede's Landing is not: its platform
is on the Eads Bridge approach. Stadium, Union Station, Central West End, Forsyth and Forest
Park-DeBaliviere sit below the street in open cuts and are left at street level.


## The color scale

`src/theme/palette.ts` — the map's color, in one place. No overlay tile carries a painted
color: the canopy pyramid carries the covered fraction in alpha, the terrain pyramid carries
height, relief and land cover in three channels, and the shade pyramids carry the fraction of
light a pixel has lost. One shader (`src/tiles/theme-gl.ts`) reads whichever channel the palette
names and colors the pixel as it is drawn, so a palette is a value rather than a rebuild.

The canopy ramp is single-hue emerald and monotonic in lightness, so more green always means more
canopy. Its input is the covered fraction, in [0, 1). Cover is a fraction and most of the city
lands low — mean cover over land is single digits, a leafy street ~30–60% — so the ramp is
**stretched over the part of [0, 1] the city actually occupies** rather than the whole of it: at
and above `COVER_FULL` (0.55) the green is fully saturated. Cover past ~55% is already a
spectacular street, so pinning full green there keeps the gradient among leafy streets visible
instead of spending it on cover nobody reaches. It is a *display* choice, tuned by eye against the
reported cover distribution, and it is single-sourced: the fill and the street lines read the same
`PALETTE.canopy`.

The low end is carried by **transparency, not by a pale green**. Most of the city sits well below
full cover, so an alpha rising linearly would tint essentially everything and wash the map out.
The opacity curve is therefore concave — a square root of the stretched value — which spends the
budget on the 0–30% range the city actually occupies rather than crushing it, since a block that
shades 15% of its ground reads as tree-lined and telling that from bare ground is most of what the
map is for.

Street lines get a small opacity multiplier (`ROAD_OPACITY`, 1.2). Same color function, same
quantity — but a 2 px line has far less area to make its color with than the field beneath
it, so it needs a little more opacity to hold its own.

The terrain ramp is hypsometric, the convention a paper topographic map uses: greens at the bottom
through tans to browns at the top, interpolated rather than banded, stretched over the city's own
range — which travels with the pyramid in `range.json`, since what a reader wants to see is which
of *these* streets are the hills. The relief channel multiplies the tint it picks, and its scale
matches `HILLSHADE_MAX` in the pass, which is above 1 because a lit face is brightened rather than
only darkened.

There are two palettes, and both are authored. The dark one used to be the light one run through
`invert(1) hue-rotate(180deg)` in CSS, which is not a design: it put near-black streets on a brown
ground and made the canopy ramp get *darker* as cover rose, on a map where dark means empty. Each
ramp is now picked for the ground it is drawn on — the night ramps are grayer at the same lightness,
because saturation reads far stronger against a dark ground, and they climb rather than fall, because
what has to grow with the value is contrast against what is underneath. The basemap's two color
dictionaries sit in `src/basemap/flavor.ts` beside them.

The theme is a value the whole map reads: the layers take it from the `dark` class on `<html>`
(`src/theme/current.ts`, the same thing the stylesheet reads), hand it to the tile worker as a
message, and redraw. Nothing is rebuilt and nothing is refetched.

## Running it

```sh
bun run build-tree-data                  # every city; uses .cache/ if warm
bun run build-tree-data:sf               # one city
REFRESH=1 bun run build-tree-data:sf     # bypass .cache/, go back to the network
bun run build-east-bay-heights           # the East Bay's roof heights; see below
bun run build-stl-heights                # St. Louis's, the same way
bun run build-buildings sf               # after it; the other ingests take a city the same way
bun run build-tiles                      # every city's pyramids and graphs
```

**`build-buildings sf` needs `build-east-bay-heights` to have run first**, and `build-buildings stl`
needs `build-stl-heights`. That is the pass that
measures the East Bay's roofs off the LiDAR ("The LiDAR building surface", below); it writes
`.build/east-bay-heights.json`, which is gitignored build glue and so is absent on a fresh checkout,
and the ingest refuses to start without it rather than shipping half a city's walls. It refuses
before it fetches anything, so finding out costs a disk read. It is not chained onto the front of
`build-buildings` because it costs ~30 minutes of the tiler every time it runs, cache warm or cold,
and what it writes moves only when the footprints or the flight do.

The city is a script entry rather than an argument, and the refresh an environment variable rather
than a flag, for the same reason: the ingest is a three-command chain — fetch, `tiler ingest`,
manifest — and `bun run x -- args` appends to the LAST command in a chain, where both have to reach
the first. `bun run scripts/tree-data-fetch.ts --city sf --refresh` takes the flag directly.

Raw source reads are cached in `.cache/` (gitignored), keyed by the request itself — **including the
Socrata host**, since two cities can publish the same 4x4 dataset id and an entry serving one city's
rows for the other's read would parse and count as if it were right — and never expire on their own — including the rasters, which are kept as files rather than as JSON
because the tiler reads them off disk itself: New York's 243 MiB canopy height model, the Bay Area's
two DEM mosaics — San Francisco's 651 tiles at 1.77 GB and the East Bay's 9 at 1.57 GB — and the East
Bay's canopy raster, 809 MB of LERC tiles which are then cut into 5,950 height GeoTIFFs of 1.5 GB. The
sources move about once a year, so a re-run wants whatever it read last time — not a fresher copy it
did not ask for.

`SOCRATA_APP_TOKEN`, when set, buys a request budget of its own. It only matters on a host whose
address is shared with strangers, so CI has one and a workstation does not need one.

### The ingest chain: `tiler ingest --params <file.json>`

`build-tree-data:<city>` is three commands sequenced by package.json, exactly as the tile build is:

```sh
bun run scripts/tree-data-fetch.ts --city nyc   # sources -> data/**/<id>.bin, + .build/{ingest,tree-data}.json
cargo run --release --bin tiler -- ingest --params .build/ingest.json --report .build/ingest-report.json
bun run scripts/tree-data-manifest.ts           # -> src/tree-cover/manifest.json
```

**`--memory auto|<size>|0`** is the fetch half's budget for running ahead of itself, with `tiler
build --memory`'s semantics: a size such as `512M` or `2G` (powers of 1024), `0` for none, or `auto`
(the default), which is the tiler's own formula — three quarters of what `MemAvailable` (or a
tighter cgroup v2 limit) leaves past a 3 GiB reserve, never under an eighth of it. It never changes
the output, only the order work happens in:

- **Socrata pages in flight**: one per 512 MiB of budget, one to four. Under 512 MiB a paged read
  holds a single page's rows at a time.
- **Stage overlap**: from 2 GiB, the canopy, the height model and the chain of paths → OSM trees →
  (trees ∥ streets → sidewalks) run side by side, the Overpass reads still back to back. Below it the
  stages run one at a time, canopy first, with a full collection between each.

The fetch is a set of stages — land, canopy, height model, paths, OSM trees, trees, streets,
sidewalks — each writing its own `.bin` and handing on only counts, boxes and hashes; only the
streets' segments cross a stage boundary, into the sidewalks stage that stamps their per-side bits
before they are written. The big reads are built never to be whole: the canopy is packed a page at a
time into flat `Float64Array` rings (16 bytes a vertex), land-tested, measured and then streamed to
`data/canopy/<id>.bin` in the `encodePolygons` layout, so neither the polygons as objects nor the
encoded blob exists at once; ForMS, the CSCL centerline and the sidewalk survey are read through
`pages()`, one cache entry per page, and select only the columns the code reads. A read's pages are
trusted only under a completion marker written once its row count checks out, so a partial read is
refetched whole rather than stitched to pages from another day, and a truncated last page is never
cached. The trees are held as columns (`scripts/tree-table.ts`: `Float64Array` lat, lng and
diameter, a `Uint16Array` genus index into a string table), and the OSM-tree dedup looks trunks up
in sorted numeric cell keys with a CSR index rather than a map of `"y,x"` strings; any trunk within
5 m dedups, so the order is irrelevant. Each page is read once — nothing is fetched twice in case the
source moved in between. Every `.bin` is written through a temporary file and renamed into place, so
a failed stage leaves the previous file whole. `--log-memory` prints RSS, peak RSS (`VmHWM`) and the
JS heap after every stage. To set a budget other than `auto`, run the fetch directly and then
`bun run tree-data-finish`.

The fetch half pages the sources, encodes every `.bin` and writes two JSON files: `ingest.json`, the
model constants and file paths the tiler needs, and `tree-data.json`, the sidecar carrying what the
manifest half needs from the fetch half — the genus table, the credits and the counts. The blobs
themselves need no sidecar: the tiler fills a region of each committed file **in place**, so the
canopy's crown heights and the street and path density blobs travel by disk, and the manifest half
reads the finished bytes back for their sizes and hashes.

Which is why the two passes are one command. They ran back to back over one city and neither
returned anything the other needed; the ingest was spawning cargo only to read a number off its
stdout mid-pipeline. Now the numbers land in `ingest-report.json`, which is what a later link in a
package.json chain can read. The height pass is conditional on the city naming a canopy height model
(`ingest.json`'s `chm`, an empty list for a city with none, two entries for the Bay Area's two
surveys) rather than on TypeScript deciding whether to run a command.

### The build plan: `tiler build --plan <file.json>`

`build-tiles` is three commands sequenced by package.json, and **no TypeScript spawns cargo**:

```sh
bun run scripts/serve-sources.ts   # data/<kind>/<id>.bin -> public/<kind>/<id>.bin, verbatim
bun run scripts/write-plan.ts      # -> .build/plan.json, and nothing else
cargo run --release --bin tiler -- build --plan .build/plan.json
```

`serve-sources.ts` copies the point/line overlays and the TREE blob the genus dots are drawn from;
it is independent of the render, so it runs every time and empties each directory it serves first.
`write-plan.ts` is a pure emitter. Everything after that — whether to render at all, the output
directories, the nine passes — is the tiler's, so the decision to do nothing is made in the same
place as the work. `.build/` is gitignored build glue: a package.json script can name no temporary
directory of the machine's, so the handoff lands at the repo root. `write-plan.ts --key-space` emits
the same plan without the elevation block, to `.build/key-space-plan.json`, which is what the shed
gate stamps its inputs off — see *What the stamp covers*.

**The freshness check is per pass.** Each of the nine computes a SHA-256 over what *it* reads: the
plan values it acts on, the content of every input file it opens, and the stamps of the passes whose
output it consumes — a hash DAG, sound because the passes are deterministic. Folded into all of them
are the manifest and a **code scope**, the hash of the tiler modules that pass is a function of,
both `Cargo.toml`s, `Cargo.lock` and `rust-toolchain.toml`; so an edit to any module a pass reads
invalidates it, including one whose output *format* changed, which no input file would have moved.
The toolchain is in there because a compiler bump can move a low bit of `sin` through std or libm,
and that is a shadow in a different place. `write-plan.ts` hashes those files one at a time and the plan carries them as the
`code` map, which is what lets each pass name a scope of its own — see below. Content,
not mtime — a fresh checkout (CI) or a `touch` rewrites mtimes without moving a byte.

**A `.rs` file enters by its token stream, not by its bytes.** The tiler rehashes every module of
the code map through `proc_macro2` before it folds a single stamp (`Plan::hash_source_tokens`),
which drops ordinary `//` and `/* */` comments and normalizes whitespace — so a comment or a
`cargo fmt` run moves nothing, where it used to invalidate every graph column and cost a
twenty-five-minute rebake of the per-sun-position shade rows. Doc comments survive as `#[doc]`
tokens and go on counting, and a file that will not read or lex keeps the hash of its bytes: both
are the over-invalidating direction, which is the safe one. It holds only while nothing that
produces an artifact is a function of its own source layout — no `line!`, `file!`, `column!` or
`#[track_caller]`, and no `include_str!`/`include_bytes!` of a file the code map does not carry.

**The shade pass is stamped finer than a pass: one key per sun bin.** A cold one is twenty minutes,
and a bin's tiles are a pure function of that city's buildings and canopy, of *that*
bin's samples and intensity, of `maxZoom`/`maxShadowMeters` and of the shade code — not of the other
bins, and not of the schedule's shape. The key lives at `public/tiles/shade/<city>/<bin>/.stamp` and
claims the `tree-shade` twin beside it, which comes out of the same render over the same casters.

The catch is that `<bin>` is a **position** in a schedule that sorts stably by (season, hour angle),
so inserting one bin shifts the index of every later one. So the driver matches directories to bins
**by their content key, never by position**: a directory whose key is still wanted is *renamed* into
its new index — through a `.moving-<n>` staging name, since one bin's new index is usually another's
old one — a bin no directory claimed is rendered, a directory nothing claimed is deleted, and
`buckets.json` is written again from the grid on every build. It is written *before* a tile is
rendered, because the renames have already moved the tiles and a schedule naming the old indices
would send the client to another bin's; a bin the render has not reached yet is a directory of 404s,
which it reads as no shade at all. So a schedule that gains a bin costs one bin's render plus the
renames, one that loses a bin costs the renames alone, and a re-ingested `data/buildings/<id>.bin`
correctly re-renders every bin, that file being opaque and city-wide. Each bin records its key as it
finishes, so a build killed inside the pyramid keeps every bin that completed.

**Every pass names the modules it is a function of** — for shade, `shade.rs`, `crown.rs`,
`raster.rs`, `geometry.rs`, `binfmt.rs` and `manifest.rs`, the transitive closure of what `shade.rs`
imports, plus the build files — rather than folding in the whole crate, under which any unrelated
tiler edit would re-render the whole pyramid. Each scope (`*_CODE` in `build.rs`) is the closure of
the module whose `run` the driver calls: chunks and chunks-stranded name `chunks.rs`'s, commercial
`commercial.rs`'s, caster-chunks `caster_chunks.rs`'s (shade and crowns included), elevation
`elevation.rs`'s (the DEM and its projections), canopy and genus-field their own; the graph's base,
its attribute columns and its assembled stamp all name `graph.rs`'s, and its relief and shade
columns the narrower relief and shade scopes. A test asserts each list IS its entry module's
closure over `crate::` paths, so a new import widens the scope or fails the test, never silently
narrows it. The modules no stamp names — `build.rs`, `main.rs` and the `ingest`/`ndsm` commands'
`densities.rs`, `ingest.rs` and `ndsm.rs` — are listed too, and a test asserts the lists together
ARE `crates/tiler/src/` and that no scope reaches an unstamped one: a module claimed by none would
be one no stamp is a function of, and the one edit that leaves stale output being served. A scope
may name only the crate root's output-neutral items (`Fallible`, `trim_heap`, `write_report`, `gib`,
`peak_rss`), and the test fails on a glob or on anything else there. The value settings `build.rs`
itself hands a pass — the graph's `probe` and `report`, whether it gets terrain bounds and a land
mask — go through consts and helpers its stamp folds too, and a test holds the call site to them.
Only the driver's path plumbing is left unstamped; after editing where a pass reads or writes, run
it with `--force`.

**The graph pass is split finer still: a base topology, a column per attribute, and a cheap
assemble.** Everything through the name compaction — node identity and the renumber, the walking
sort, the ferries appended onto the finished walking node set, the ordinals over the order that
leaves — is inherently sequential, and is a function of the streets, the paths, the OSM sidewalks,
the ferries and the alley flag alone. What comes after is not: the landmark, art, highway and
commercial fan-outs, the relief bytes, the direct canopy, the industrial frontage, the historic
share, the over-water share of a deck and the per-bin SHDE bake are each one byte per edge over an
edge list that was final before any of them ran. So the
base is cached as one entry, each column as another, and the pass lays the blob out of whichever it
actually had to compute. Measured here on New York: 17 s of topology, 0.6 s for the four scenic
bakes, 140 s for the direct canopy, 2.4 s for the industrial frontage and around 25 minutes for the
58-bin shade bake — so a re-ingested `data/industrial/nyc.bin`, which used to cost all of that, now
costs the 2.4 s and the write.

The entries live in `.build/graph-cache/<city>/`, one file per key, named `<column>-<key>.bin`.
**Every column's key folds the base's**, and that is the whole correctness argument for merging a
column back in by POSITION: a base that moved renames every column with it, so a row can never be
read back beside an edge list it was not baked over. Ferry bytes are part of the base — ferries are
appended edges — so a ferry re-ingest correctly takes the columns with it. The SHDE bake is keyed one
sun bin at a time, exactly as the pyramid is, so an inserted bin bakes the one bin. What a build did
not ask for is pruned as that city finishes, leaving one generation, a couple of hundred megabytes a
city. None of it is output and no pass's stamp claims it: `.build/` is gitignored build glue, and a
build that finds the directory empty computes everything, which is what every build did before it
existed. The durable key space is untouched by all of this — the base is what a key comes out of, and
the same base gives the same `keyHash`, so a committed shed artifact resolves exactly as before.

**The caster chunks are keyed on `maxShadowMeters` and not on the grid.** They carry no sun position
at all; what they take from the schedule is the halo radius a viewport has to gather casters over,
which rides in their manifest. Between that and the two per-bin keys, adding a bin to a city's
schedule now costs one bucket rendered, one bin baked and some renames — where it used to cost the
262 s caster pass and the whole per-edge bake besides.

Each stamp is written **inside that pass's own output** — `public/streets/.stamp-<city>` and
`.stamp-stranded-<city>`, `public/commercial/.stamp-<city>`, `public/casters/.stamp-<city>`,
`public/tiles/canopy/.stamp-<city>`, `public/tiles/genus-field/.stamp-<city>`,
`public/tiles/shade/<city>/<bin>/.stamp`, `public/tiles/elevation/<city>/.stamp`,
`public/routing/.stamp-<city>` — and only once that pass (or, for shade, that bin) succeeds, so a
run killed halfway keeps every pass that finished and claims nothing for the one that did not. A
pass is skipped when its stamp matches **and** its own output is still there: the
stamp says the inputs have not moved, not that the output is on disk, and a hand-deleted directory
or a CI cache that restored only part of the tree has to rebuild. Existence, not completeness — an
empty directory still passes.

**Every pass is stamped and run one city at a time**, including the five whose cities share one
directory: chunks, commercial signals, caster chunks, canopy and genus field. The served paths
cannot change, so each city's files in such a directory are listed in a ledger beside its stamp,
`<dir>/.files-<city>`: every file it wrote, relative to the directory, sorted, one per line. A city
that reruns deletes only what no *other* city's ledger claims, and records as its own whatever is
left unclaimed afterwards; a full build deletes anything no ledger claims at all, which is how a
killed run's leftovers and a dropped city's files go. So a St. Louis edit reruns St. Louis alone,
and the graph's commercial column folds its own city's commercial stamp, not every city's.
`public/casters/manifest.json` stays one file listing every city's chunks; it is rebuilt from the
ledgers, in manifest order, on every build that selects the caster pass. This rests on no two
cities sharing a tile, which a build checks at z9, the coarsest zoom, before any pass runs: two
regions whose bounds meet in one z9 tile are an error and must be one manifest entry, as the East
Bay is inside `sf`.

`scripts/*.ts` is no longer hashed at all: everything the scripts contribute reaches the stamps as
plan values (the sun grid, the resolved DEM) or as `data/**` bytes, so an
ingest-script edit alone is correctly not a rebuild until it changes what it ingests. The DEM mosaic
enters as every mosaic's sorted tile names and byte sizes rather than 3.34 GB of pixels, the 3DEP
tiles being immutable upstream products in content-named cache entries. Measured: a build with nothing changed
reaches the shade pass in 0.7 s where a cold one took 278 s, and adding one source only the
commercial pass reads reran that pass alone, leaving the 262 s of caster chunks untouched.

A tile build is ten passes — chunks, commercial, caster-chunks, shade, elevation, canopy,
genus-field, pollen-field, graph, and the chunks again — and three of the orderings between them are
load-bearing: the commercial signals are keyed on the segment order *inside* the chunks, the
graph's commercial discount is baked from the lines that pass writes, and the chunks have to be cut
a second time once the graph has said which walks its island drop stranded. `tiler build` runs all
nine in **one process**, where each pass is a function over values, so the stranded set cannot
reach the chunk pass before the graph that computes it has run. It also opens each city's DEM
**once** and hands it to both readers — the terrain overlay and the graph's relief bytes resample
different grids over different bounds, but San Francisco's 1.77 GB of tiles are then indexed once.

The plan file carries what the nine argv lists carried, including the one thing that has to come
from TypeScript because the client imports the very same module: the per-city sun-position grid
(`scripts/shade-schedule.ts`).
**Unknown keys are rejected** — a misspelled directory would otherwise write a pyramid nothing
serves and report success.

```jsonc
{
  "code": {                                   // the tiler's own sources, file by file, repo-relative
    "Cargo.lock": "1d8b…",                    // every pass folds the build files and the
    "rust-toolchain.toml": "4c71…",           // modules it reads, e.g. shade's six.
    "crates/tiler/src/shade.rs": "9f2c…"      // .rs bytes here, token stream once the tiler has it
  },
  "manifest": "src/tree-cover/manifest.json", // every pass reads the city list from here
  "data": "../data",                          // the committed sources; each pass resolves its own files under it
  "chunks": "public/streets",                 // STCK street chunks
  "casters": "public/casters",                // CSTR shadow-caster chunks
  "commercialSignals": "public/commercial",   // CMRC per-chunk signals (the pass clears this itself)
  "commercialLines": "public/commercial-lines", // CMLN qualifying-block lines, one per city
  "tiles": "public/tiles",                    // the shade, tree-shade, elevation and tree-cover pyramids write <name>/<city> under it
  "canopyTiles": "public/tiles/canopy",
  "genusFieldTiles": "public/tiles/genus-field",
  "pollenFieldTiles": "public/tiles/pollen-field",
  "routing": "public/routing",                // <id>.bin, <id>.stranded.bin, <id>.canopy.bin, and the per-edge bake under shade/<id>
  "graphCache": ".build/graph-cache",         // the graph pass's own cache: <city>/<column>-<key>.bin
  "cities": [
    {
      "id": "sf",             // must name a manifest city; every manifest city needs an entry
      "alleys": false,        // does the centerline classify alleys? (default true — New York's meaning)
      "existenceCeilings": {          // the existence gate's two ceilings (default 0.30/0.30, what a
        "droppedSidewalkFraction": 0.39, // municipal sidewalk survey implies); omit to take that
        "cellDemotedShare": 0.88         // default. scripts/write-plan.ts says why these two
      },
      "sources": ["sidewalks", "ferries", "landmarks", "art", "highways", "industrial", "historic", "buildings"],
      "shade": {              // omit for a city whose year yields no above-horizon bin
        "maxZoom": 14,
        "maxShadowMeters": 500,
        "buckets": [
          {
            "season": 0, "hourAngle": -30, "elevation": 20, "azimuth": 120, "intensity": 0.34,
            "samples": [{ "east": 0.5, "north": 0.5, "shadowPerHeight": 2.7 }]
          }
        ]
      },
      "elevation": [          // omit for a city with no elevation product: flat edges, no terrain overlay
        {                     // one entry per SURVEY; where two overlap with ground, the first wins, and a
                              // cell the first leaves nodata is read from the next
          "crs": "sf-cs13",   // "sf-cs13", "utm10n" or "utm18n" — a GeoTIFF names an EPSG code, not the parameters
          "band": 0,          // which band carries the ground (default 0)
          "tiles": ["/…/x30y415.tif", "…"] // the mosaic, listed rather than pathed through a temp file
        }
      ],
      "shoreReachMeters": 0   // optional: how far past the land the elevation overlay keeps a pier standing
                              // 2.5 m above sea level (default 300); 0 for St. Louis, whose river is ~115 m up
    }
  ]
}
```

`sources` names the **by-convention** files, each read as `<data>/<kind>/<id>.bin`: they sit
outside the manifest because its versioned city schema would throw for existing cities if bumped,
so the driver states which of them it actually has on disk. Everything else per city — the streets,
paths, land and canopy files, the bounds, whether a genus layer exists — is read from the manifest.
A kind no pass reads is rejected.

**Each pass owns the lifecycle of its own output.** Nothing is emptied before the first pass any
more: a pass clears its own directories immediately before it reruns, so a fresh pass's output
survives a neighbor rebuilding — which is the whole point. In `public/{streets,commercial,casters,
tiles/canopy,tiles/genus-field}` a city's rerun deletes the files no other city's ledger claims and
leaves the directory standing, and the commercial pass also removes that city's
`public/commercial-lines/<city>.bin`.
`public/tiles/elevation/<city>`, `public/tiles/tree-cover/<city>`,
`public/routing/<city>.{bin,stranded.bin,canopy.bin,version.json}` and `public/routing/shade/<city>` are
removed and left for their pass to remake, since a city that renders nothing must leave no directory
at all — a city that lost its buildings would otherwise keep serving the old bins. The two shade
pyramids are the same rule one level down: `public/tiles/{shade,tree-shade}/<city>` go outright for a
city that stops casting a shadow, and for a city that goes on casting, every bin directory the
schedule no longer claims goes instead — as does anything else under the pyramid, a staging name a
killed run left or a stamp an older build wrote at the top of it. A pass that renders nothing this
build clears its share and records no stamp, which is how
a layer that stops being produced stops being served and costs nothing to decide again. Before the
passes, the driver sweeps what no city claims: a pyramid or a routing artifact for a city the
manifest dropped. `public/trees` is nobody's here — `serve-sources.ts` owns it. The
gates are the same as they were under the nine subcommands, and follow from the plan: caster chunks
are cut once over every city (any
city's `shade` carries the halo) when something can cast a shadow at all; a city gets a shade
pyramid and a per-edge shade bake only with both `shade` and a `buildings` source; the canopy and
genus-field pyramids run when any manifest city carries that layer; and the second chunk pass runs
only when some city has paths.

### The pollen field (`pollen-field`, `bun run build-tiles:pollen`)

`public/tiles/pollen-field/{layer}/{z}/{x}/{y}.webp`, layers 0–3, z9–z14, lossless, opaque alpha:
slot `3·layer + channel` in R, G, B. Slots 0–10 hold each pollen slot's emission per m² of ground
(`data/pollen/<id>.bin`'s emission spread evenly over each crown), slot 11 the canopy cover no
known-genus crown explains (`max(0, canopy − named crowns)`); every plane is then convolved with
the round near-tree core, `exp(−r / 17 m)` cut at 51 m and normalized, and zeroed over water. Byte =
`round(255 · sqrt(min(1, value / FULL)))`, `FULL_DENSITY = 1.0` (slot 11's full scale is a cover of
1); `crates/tiler/src/pollen_field.rs` and `src/pollen/scale.ts` hold the constant together. Only z14
reads the trees and the canopy polygons; each coarser level averages its four children's linear
values, decoded from disk. The pass is new code in new modules (`pollen_field.rs`, and
`deposit.rs`, the splat and tree index it shares with the genus field). Moving that splat out of
`genus_field.rs` into `deposit.rs` changes the genus field's code stamp, so the first deploy after
it reruns `genus-field` too; no other pass's stamp moved. The pollen field's own stamp folds the
pollen file, the land and the canopy. Its log prints the
percentiles of each slot's nonzero z14 bytes and the share at 255; if more than 0.5% of a city's
emitting pixels clipped, `FULL_DENSITY` would be doubled on both sides.

### Pollen per edge (`pollen-edges`, also `bun run build-tiles:pollen`)

`public/routing/pollen/<id>/index.json` (`{ version: 1, edgeCount, rows: 1, full, maxByte[12] }`)
and one `<slot>.bin.gz` per slot that is nonzero anywhere: a 12-byte header (`PLNE`, `u16` version 1,
`u8` slot, `u8` rows, `u32` edge count) then one byte per graph edge in the tiles' square-root code.
`crates/tiler/src/pollen_edges.rs` reads `public/routing/<id>.bin` (GRPH v13) itself, without
`graph.rs`, rebuilds each walking edge's polyline, samples it every 5 m with bilinear reads of the
z14 pollen mosaic's linear values (one layer of three slots at a time) and stores the mean; rides,
ferries and tunnels are 0. It fails if more than 0.1% of straight walking edges rebuild to a length
off by over 2%; shaped edges are only logged, since a sidewalk's stored geometry is its street's line
and about 4% of NYC's differ from the baked length (the client's decoder rebuilds the same). The
pass writes plain `.bin`; `scripts/gzip-pollen-edges.ts` gzips them, and `build-tiles:pollen`,
`dev` and `data-units` run it. Its stamp folds the `pollen-field` and `graph` stamps. The router
(`crates/core/src/pollen.rs`) fetches only the slots in flower and switched on, sums them with the
map's formula and charges `1 + w · min(1, total / 0.5)` per meter.

### Building one pass: `--only` and `--force`

```sh
bun run build-tiles:graph                          # --jobs half --only graph
bun run build-tiles:shade                          # --jobs half --only shade
bun run build-tiles:half -- --only commercial,graph # anything else, appended to the tiler
bun run build-tiles:half -- --only graph:nyc --force
```

`--only` names the passes this build may run, comma-separated, each optionally narrowed to one city
as `<pass>:<city>`. The names are `chunks`, `commercial`, `caster-chunks`, `shade`,
`elevation`, `canopy`, `genus-field`, `pollen-field`, `graph`, `pollen-edges` and `chunks-stranded`; every one is stamped one city at
a time, so any of them can be narrowed to a city, and a pass name or a city id nothing answers to is
rejected rather than quietly ignored. `--force` runs the selected passes whether or not their stamps
hold. With no `--only` that is all nine, which is a build from scratch.

What it is for is the one thing the stamps are deliberately coarse about: a code scope is a whole
module closure, so an edit to a helper as shared as `geometry.rs` invalidates every pass, and
iterating on one pass's code would otherwise re-render everything each time. `--only graph` then
reruns the pass being worked on and leaves the rest of the last build standing. The two named scripts are the two passes that are
worth minutes rather than seconds and so the two anyone iterates on; anything else is cheap enough
to reach through `build-tiles:half -- --only …`, which appends to the tiler because it is the last
command in that chain.

**This is what supersedes hand-editing `.build/plan.json`** — copying the plan, deleting the `shade`
block and running the tiler against the mutilated copy, which is what people did under the
whole-build stamp. The two are not the same power. Deleting a block took that pass's inputs out of
what the build hashed, so the build then recorded a stamp claiming everything was current over
inputs it had never read, and the staleness was invisible from then on. `--only` cannot forge
freshness that way, because it restricts which passes may run **and nothing else**:

- a pass it leaves out does not run, **records no stamp**, and **clears no directory** — whatever
  claim that pass already held stands, stale if it was stale, and the next full build reruns it;
- no stamp is ever written that a full build would not have written the same;
- a selected pass whose upstream output is **missing** is an error naming the pass to run first —
  `--only graph:nyc` with no `public/commercial/.files-nyc` says so before the first pass rather
  than baking a graph with no commercial discount and stamping it as though it had one. Output that
  is merely *stale* is fine and is the point;
- a selected pass whose upstream is not running folds the stamp that upstream **actually recorded**,
  not the one it would record if it ran. So `--only graph` over stale commercial lines records a
  graph stamp describing the lines it really read, and the next full build — which reruns the
  commercial pass and so moves that stamp — reruns the graph with it. Fold the computed stamp
  instead and the partial build would claim to have been built over output nobody had produced yet,
  and the full build afterwards would find the graph current and leave it standing on stale bytes
  for good;
- `--force` reaches only the selected passes: a stamp set aside for one is not a stamp set aside for
  all of them. A forced pass recomputes rather than reading back what it cached, so a forced `shade`
  re-renders every bin and a forced `graph` discards that city's `.build/graph-cache/<city>` entries;
- a partial build sweeps nothing. The reconcile that takes away output for a city the manifest
  dropped reaches into directories belonging to passes `--only` may not have selected, so it is left
  to the next full build.

CI never passes either flag.

### Where the tile build spends its time

**These are the costs of computing each thing once.** Every one of them is now behind a stamp, so
what a given build actually pays is whichever of them its inputs moved. Measured on the real two-city
plan: a cold build is 3893 s, a re-run with nothing changed is 0.2 s with all nine passes up to date,
and adding San Francisco's historic districts — a source only the graph reads — was 0.3 s, taking
that city's topology from cache and baking the one new column. A build stopped inside the pyramid
keeps the bins that finished: killed after nine, the next run reported 49 of 58 left to render.

(The smaller figures quoted while this was being built — a 0.4 s cached graph against 255 s from
scratch, 262 s of caster chunks — came from reduced scratch plans with a few sun bins over a small
window, and are not comparable to the whole-city costs below.) Read the figures below as what a first
build, or an edit to the tiler, has to pay for — not as what a re-run costs.

The pyramid is a few thousand webp tiles across z9–z15, rendered across the rayon pool a tile
at a time. Two rasterizers dominate, and both lean on a spatial index so a tile touches only the
sources that can reach it, and both send a tile with nothing in it straight to the one shared
blank webp:

- **The canopy fill (the canopy pass).** The ~1.08 M LiDAR polygons are far too many to test per
  tile, so a uniform grid over their bounding boxes (CSR-style) hands each tile only the few
  hundred whose box overlaps its haloed extent. Those are rasterized even-odd at **4× supersample**
  and averaged back down for edge anti-aliasing, then an **isotropic Gaussian** (σ_fill in pixel
  space, skipped below half a pixel, haloed by 3σ so tiles do not seam) grades the shade out past
  a crown before the land clip and the write into alpha.
- **The genus colors (the genus-field pass).** A uniform **60 m index over the trees**, flat arrays,
  CSR-style: a tile scans only the buckets its haloed extent reaches. Each tree deposits its crown
  area into its genus's plane (an anti-aliased disc, or a bilinear point below a pixel), each
  touched plane is blurred at 120 m (floored at 4 px) and divided by the blurred land mask, so this
  pass is cheap next to the polygon fill.
- **The shadows (the shade pass).** A cold one runs the whole plan once per sun-position bin (58 of
  them), around twenty minutes: 25–31 s a bin over New York's 3616-tile plan for the buildings' six
  sun-disk samples and the crowns' single one together, plus a one-time 20–23 s to slice every crown
  — the per-bin figures are measured in DESIGN.md, *Shade* → *Known gaps* → *The stretched crown
  shadow*, which is where to look rather than here. The tree pyramid comes out at ~88% of the building pyramid's bytes and
  paints about the same fraction of the plan (43.7% against 42.5%), so it roughly doubles what the
  shade tiles cost the deploy. It is stamped a bin at a time, so a schedule tweak costs one bin and
  unmoved footprints cost nothing.

- **The graph (pass 8) is the longest pass**, ~28 minutes for New York, and almost all of it is the
  per-edge shade bake: the same sweep once per sun bin against every edge's polyline rather than
  against a tile, 58 bins over 628k edges for around 25 minutes. The sequential topology under it —
  everything through the name compaction — is **16.7 s**, and the direct-canopy integration beside
  the bake is **139.8 s**. That ratio is why the pass caches a base and a column per attribute, and
  keys the shade column one bin at a time.

`tiler ingest` is heavy in the same way, though it is not one of the nine passes: it convolves the
same canopy indicator at both sidewalks of every street and path vertex, and draws a seeded
million-point land sample for the reported distribution (below). Each pass prints its own tile,
painted-tile and byte counts as it finishes.

## Committing the binaries: `sl` will silently corrupt them

`data/**/*.bin` are build *inputs*, tracked in **Git LFS** (see `.gitattributes`) — every one of
them but `data/historic/*.bin`, which is tens of kilobytes and committed plainly. They are
never shipped to the client — only the tiles and chunks rendered from them are.

> **`sl commit` does not run git-lfs clean filters.** It commits the raw multi-megabyte blob
> into the repo and says nothing.

Commit these files with git, and push the objects explicitly:

```sh
git commit -- data/trees/nyc.bin data/canopy/nyc.bin data/land/nyc.bin data/streets/nyc.bin data/paths/nyc.bin
git lfs push --object-id origin <oid>
```

`build-tiles` checks the magic bytes of every `.bin` it opens, which also catches the other
half of this footgun: an *unresolved* LFS pointer file (~130 bytes of text) that would
otherwise decode into nonsense.

## Binary layouts

All little-endian. The three source files below share one header and one coordinate codec:
coordinates are quantized to 1e-6° (~0.1 m) and written as zigzag LEB128 varint deltas from
the previous coordinate, which is what keeps ~900k points inside a few megabytes.

Header, 40 bytes:

| offset | type | field |
| --- | --- | --- |
| 0 | u8[4] | magic |
| 4 | u16 | format version |
| 6 | u16 | header bytes |
| 8 | u32 | count |
| 12 | u32 | reserved |
| 16 | f64 | origin longitude, degrees |
| 24 | f64 | origin latitude, degrees |
| 32 | f64 | coordinate scale, degrees per quantized unit |

### `data/trees/<id>.bin` — the points, their crowns and their genus, magic `TREE` (v3)

`count` (longitude, latitude) pairs, each a varint delta from the previous point — the first
from the origin. The points are **sorted by quantized (latitude, longitude)** before they are
written, so a delta carries a step along a row rather than a jump across the city.

Then two fixed-size trailing regions in that same sorted order, so byte *i* of each describes
point *i*:

- `count` **crown bytes** — the crown radius in **decimeters** (0–25.5 m; the allometry never
  approaches the ceiling), the size the genus overlay draws each tree's dot at.
- `count` **genus bytes** — the genus id 0–11: 0–10 index the manifest's `field.genus.table` (the
  11 most abundant genera, descending count), and 11 is "Other" (tail genera, unknown genus, and
  every OSM tree).

v1 was points only; v2 added the crown byte; v3 appends the genus byte.

The genus overlay ("Genus canopy") renders this file two ways. The genus-field pass bakes each
genus's crown cover, blurred wide, into lossless DATA tiles (`public/tiles/genus-field`, z9–14,
each byte the square root of the cover fraction); the blur is divided by the land's own blur, so an
area by the shore is a share of its land rather than diluted by the water. The tile worker
(`src/tiles/genus.ts`, mounted by `components/genus-layer.svelte`) turns them into a slowly varying
hue: the area's leading genus, or "Other" (the gray sage) where the inventory is thin. And the blob
itself is served at `public/trees/<id>.bin`, so `components/tree-dots-layer.svelte` draws the dots
live as crisp canvas discs from z15 up.

The shape of the wash is the canopy map's own. The worker resamples the canopy pyramid for cover and
strokes the street chunks' sidewalks as a density mask, both at the tile's resolution and, past each
pyramid's finest level, magnified with a ring of neighbor tiles (`src/tiles/magnify.ts`) so tiles
don't seam; the hue then rides on the canopy map's detail at every zoom. So the legend can toggle
one genus at a time, the cover is kept per genus rather than pre-colored: three genera ride in one
tile's R/G/B, four tiles cover all twelve, and the shader blends only the enabled channels. A toggle
repaints each tile in place from the cached sources, so an area takes its runner-up's hue and loses
that genus's share of the cover; the live dots filter by the same selection.

### `data/pollen/<id>.bin` — the pollen sources, magic `PLNS` (v1)

Fixed width, so the tiler reads it without `binfmt.rs`, and unsorted (it is not aligned to the
`TREE` file, whose points are sorted). A 12-byte header (`"PLNS"`, `u16` version 1, `u16` 0, `u32`
count), then `count` 12-byte records: `i32` longitude and `i32` latitude in degrees × 10⁷, `u8`
crown radius in decimeters (the `TREE` crown byte), `u8` slot (0–9 a named genus, 10 "other
wind-pollinated", 254 a genus that makes no pollen we count) and `u16` emission in units of 0.1 of
the relative per-tree index, 0 for slot 254.

Only inventory trees with a genus are written. `scripts/pollen-rules.ts` holds the genus lists, the
emission rules (Katz, Morris & Batterman 2020 where measured, marked assumed otherwise), the typical
flowering dates and the palette rule; `scripts/pollen-sources.ts` ranks each city's ten named slots
(commonest ten, ordered by typical peak) and computes each slot's `mix` (its emission over the crown
area of every known-genus tree). The manifest's `field.pollen` records the file, the slot table and
each slot's palette index, which is the genus wash's color for that genus in that city or else the
lowest index no pollen genus of that city holds. Rust never parses that key, so writing it moves no
stamp. `bun run build-pollen-sources[:city]` (`tree-data-fetch.ts --pollen-only`) reads the land
and the inventory and writes only this file and that key; a full `build-tree-data` writes both too.

### `public/pollen/<id>.json` — this year's flowering dates (`bun run update-pollen`)

A feed (`FEED_DIRS`), one unit a city, written by the daily job beside the shed and timetable
feeds: `{ version: 1, city, year, generated, heatSum, normalHeatSum, dates: { <key>: [start, peak,
end] } }`, days of the year with February 29 dropped. Each typical date in the manifest is the heat
sum (degree days above 5 °C from January 1, daily mean = (max + min) / 2) that the 2011–2025 normal
year has reached by then; this year's date is the first day this year's curve reaches the same heat.
This year's curve is RCC-ACIS's NRCC daily grid (grid 1) to yesterday, then the NWS forecast's
whole days, then the normal year's daily increments. The normal curves are
`scripts/pollen-normals.json`, written once by `bun run pollen-normals` from the same grid at each
city's center (`scripts/pollen-weather.ts`). The Bay Area keeps its typical dates, since its mild
winters break heat sums. If a read fails the job keeps yesterday's file and exits 0 with a warning;
a first run with no file writes the typical dates. The client uses the feed's dates only in the
feed's own year, and the typical dates otherwise or when the feed can't be read.

### `data/land/<id>.bin` — the land mask, magic `LAND`

This is the canonical **polygon layout**, shared by every polygon source (`LAND`, `CNPY`) under its
own magic. After the 40-byte header, `count` polygons, each:

- `u16` ring count
- per ring: `u32` vertex count, then that many (longitude, latitude) varint-delta pairs, the
  first from the origin and the rest from the previous vertex

Filled even-odd, so a multipolygon's inner rings punch holes; the polygons are filled one at
a time, so two overlapping polygons do not cancel each other out. The land mask is needed at
ingest (the population the cover distribution is taken over), at tile time (the clip that keeps
canopy from bleeding over water) and in the graph pass (the share of a bridge deck that is over
water, the GRPH bridge column), so it is committed rather than fused into anything.

### `data/canopy/<id>.bin` — the measured LiDAR canopy, magic `CNPY` (v2)

The **`LAND` polygon layout** — the same 40-byte header, then `count` even-odd polygons of
varint-delta rings — under its own magic so it self-identifies, followed by **one trailing region**
of a `u16` little-endian per polygon in the same polygon order: the **crown height in decimeters**,
as `BLDG` carries its roof heights. It is NYC's 2017 LiDAR tree-canopy footprint (~1.08 M polygons,
land-clipped), the *measured* field the cover is blurred from. The fetch (`polygonChunks` in
`scripts/packed-polygons.ts`) writes the region zeroed and `tiler ingest` fills it in place from the
separate canopy height model (above); **0 means unknown**, not flat. Every reader goes through
`read_canopy_batches`, which steps over the polygons once to find the heights and count the rings
and vertices, then decodes them a batch at a time: `flatten_canopy` builds the flat `PolygonSet`
straight from the batches, sized once, for `tiler ingest` (convolving and sampling it into the streets/paths density blobs), the canopy pass
(rasterizing it into the fill pyramid) and the graph pass (integrating it *unblurred* along each
sidewalk into the direct-canopy edge byte); the height pass projects each batch into its raster's
grid; the shade pass slices crowns per batch. None of them ever holds the ~34 M vertices as
`Vec<Polygon>` rings beside the flat copy.

### `data/landmarks/<id>.bin` and `data/art/<id>.bin` — the scenic POIs, magic `LMRK` / `ARTW` (v1)

The **point layout**: the 40-byte header, then `count` (longitude, latitude) varint-delta pairs,
sorted by quantized (latitude, longitude) so a delta steps along a row, then a **trailing name
blob** — per point, in that same sorted order, a `u16` UTF-8 byte length and its bytes (empty when
the source named none). Written by the shared `encodePoints` encoder. Two sources share it under
their own magic: `LMRK` (designated landmarks, named by the register's own name for the building)
and `ARTW` (public art, named by the inventory `title` or the OSM `name`). The graph pass snaps each point to the nearest walking node, fans a
bounded shortest-path tree out from it, and deposits a network-distance-decaying discount on the
edges it reaches — so the router mildly prefers routes that pass near them; it reads only `count`
points from the header and **ignores the name blob**, which is client-only (the map overlay draws
the names as labels). The blobs are served verbatim to `public/{landmarks,art}/<id>.bin` for the
overlay.

**The East Bay's landmarks are a different kind of designation**, and the difference is worth
knowing before reading the map. New York's are the LPC's individual landmark sites and San
Francisco's its Article 10 landmarks: both LOCAL registers, a city's own list of its own buildings.
The East Bay has no local register to read — Oakland's designations are on none of its 1,349 ArcGIS
services and in none of its 313 Socrata datasets, and Berkeley's 346 are a PDF list of addresses. So
its landmarks come from the state's **Built Environment Resource Directory**, the OHP's per-county
inventory of every evaluation anyone has filed, and what that carries here is overwhelmingly
**federal and state** designation: the National Register, the California Historical Landmarks, and
the ten locally-registered properties the state happened to ingest. Two things follow and both show:
a building everyone in Oakland calls a landmark can be missing because the city's register never
reached the state, and a nationally-listed one nobody thinks of that way is present.

The status codes read are the ones meaning **listed, individually** — `1S` (National Register, by the
Keeper), `1CL` (California Historical Landmark), `1CP` (California Point of Historical Interest),
`1CS` (California Register, by the State commission) and `5S1` (listed in a local register). The
survey that scoped this expected the local codes to carry it and they do not: the **Paramount
Theatre**, of all buildings, is filed `1S` and `1CL` and is not `5S1` at all. Everything else in the
scheme is a different claim and stays out — `1D` and `2D2` are *contributors to a district*, which is
thousands of ordinary houses and is what `data/historic` draws as an area; category 2 is "determined
eligible" and category 3 "appears eligible", opinions rather than designations, and `5S2`/`5S3` are
their local halves. Reading `5S2` would roughly quadruple the count while saying "someone thinks this
could be designated" on a map that promises "this is".

**The inventory carries no coordinates at all** — it is a table of names, addresses and parcel
numbers — so every East Bay point is a join, and a row nothing joins does not ship. Three keys are
tried in order, each an exact match: the county's **address points** (municipality + house number +
street name, the same layer `scripts/addresses.ts` reads), then the **parcel APN**, then the **parcel
situs address**. Nothing is placed by proximity or by a neighboring house number — a landmark dot is
tapped for a name, so putting one on the building next door is worse than leaving it out. At the
2026-08-29 read: 156 designated rows, **98 placed**, 56 unplaceable and 1 off land. The 56 are mostly
one thing — the **UC Berkeley campus**, whose buildings the inventory records with a street name and
no number (Sather Tower, Doe Library, the Greek Theatre, Wheeler Hall) — which is why this set is
thinner in Berkeley than the register behind it. The names are shouted in the export and recased a
letter-run at a time, so an initialism keeps its capitals and an apostrophe does not start a new word.

**`data/legacy/<id>.bin` (`LGCY`)** is the same point layout again: businesses that have been trading
fifty years or more, named by the register's own business name and nothing else. The founding year
decides whether a business is in the file at all and then goes no further — a screenful of dates
reads as a database where the names read as a neighborhood. Overlay only for now: no per-edge byte,
so the router does not yet prefer walking past them.

The sources are **curated registers**, not license dates, and that took a survey to settle. San
Francisco's is the Office of Small Business's **Legacy Business Registry** (its own ArcGIS layer,
not on DataSF's Socrata; 537 locations, an establishment date on every one, of which 271 are 50+),
and New York's is New York **State**'s **Historic Business Preservation Registry** (321 statewide, 50
inside the city's land mask; the city has no register of its own, only a Council bill pending since
2018). The license-date version of this layer is not weak but impossible, and each of these is a
measured fact rather than a suspicion: NYC's DCWP file covers regulated trades — home-improvement
contractors, tobacco dealers, sightseeing guides, not diners — and holds nothing before 1994 except
102 sentinel rows dated 1900; the State Liquor Authority's `originalissuedate` has a statewide
*minimum of 2017* and is 96% dated 2023 or later, because licensing changed systems and "original
issue" reset with it, and the older deep-dated list is retired and answers 403; and OpenStreetMap's
`start_date` is on 212 of 46,396 NYC shop and food POIs. So the map claims only what a register
claims — that a body researched the business and voted it on — and the About dialog says whose
register and on what terms, because the two differ: San Francisco's own bar is 20–30 years and this
filters it to 50, while New York's is 50 by statute and entered by legislator nomination, so a
business missing from it has not been nominated rather than being young.

**`data/dining/<id>.bin` (`DINE`)** and **`data/openstreets/<id>.bin` (`OSTR`)** use the same point
layout (name blob empty), for the commercial overlay's "cute" signals. **`data/landuse/<id>.bin`
(`PLUT`)** is the point layout with a **trailing class byte per point** (the land-use digit 1..5) in
place of the name blob, via `encodeClassifiedPoints` — mirroring how `TREE` appends parallel per-point
bytes. All three are consumed only at build time by the commercial pass (see "The sources").

### `data/highways/<id>.bin` — the nuisance lines, magic `HWAY` (v3)

The **`LAND` polygon layout** under its own magic, plus two trailing regions: each road or
above-ground-rail polyline is one **open ring of a single-ring polygon** record, then exactly `count`
bytes, **one class byte per line, in record order**, then exactly `count` more, **one severity byte
per line** (0–255 for 0–1), no padding. Written by `encodeClassifiedPolygons` and read by
`binfmt::read_highways`.

| class byte | OSM `highway` / `railway` | severity where there are no counts |
| --- | --- | --- |
| 0 | `motorway`, `motorway_link` | 1.0 |
| 1 | `trunk`, `trunk_link` | 0.582 |
| 2 | `primary`, `primary_link` | 0.249 |
| 3 | `secondary`, `secondary_link` | 0.133 |
| 4 | `tertiary`, `tertiary_link` | 0.086 |
| 5 | above-ground `railway` | 1.0 |

The severity is what the penalty reads; the class only sizes the overlay's stroke. A `_link` ramp
folds into its parent road's class.

**Where there are traffic counts** (New York, from HPMS), every road's severity is its own traffic:
`min(AADT / 80,000, 1)`, a fixed reference near the length-weighted median AADT of the city's counted
`motorway` lines (80,860 in the 2024 data), so only highway-like traffic comes near a highway's
weight. `scripts/traffic.ts` conflates the counts onto the OSM lines: every ~10 m of a road takes the
nearest HPMS line within 25 m running within 20° of it (a same-named one first, when both have
names), and the road's AADT is the length-weighted median of those, or none when under a quarter of
its length matched. A `motorway` or `trunk` line that finds none gets a second, looser pass (60 m,
30°), and one that still finds none reads **1.0**: in 2024 that pass recovered 14.5 of the 24.2 km
the first one missed, and the 9.7 km left are mostly the JFK Expressway and its airport ramps, then
the Henry Hudson Parkway. HPMS counts a road's two-way total on one centerline, so each carriageway
of a divided road takes that total. Uncounted segments carry each county's local-street default (986
in Kings, 2157 in New York, …) rather than a count; those and any lesser road with no match read
**severity 0**. Rail has no count and is always 1.0.

**Elsewhere** (the Bay Area) a road reads its class's severity from the table above,
`CLASS_SEVERITY` in `scripts/highways.ts`: the length-weighted median severity of New York's
counted lines of that class. Retuning it is a refetch, not a code change in the tiler.

The client decoder still reads a **v2** file (no severity region) at the table's severity for each
class, and a **v1** file (no class region either) as all motorway, because a cached blob can outlive
a deploy.

Unlike the walking network these are never routed — a later phase rasterizes them into an areal
proximity field and turns nearness into a per-edge routing *penalty* (the mirror of the POI
discount). Nuisance is areal, not path-bound, so the geometry is raw (undensified); the field's
kernel does the smoothing.

### `data/industrial/<id>.bin` — the industrial tax lots, magic `INDL` (v1)

The **`LAND` polygon layout** exactly, under its own magic: the same 40-byte header, then `count`
even-odd polygons of varint-delta rings, and nothing after them. Written by the shared
`encodePolygons`, read by `src/map/areas.ts`.

A lot whose footprint is a multi-part MultiPolygon expands to several polygon records, as `BLDG`
splits a multi-part building. Lots are clipped to the coastline by whether **any vertex** is on land
rather than by their centroid — the city boundaries cut the water away, and a waterfront lot reaching
past the bulkhead tests as land only where it meets the shore. Neither city lost a lot entirely at
the last read.

No two of these places record land use the same way, so no two share a source, and the file is the
whole of what they have in common: the graph pass reads polygons and never asks where they came
from. The Bay Area's is San Francisco's read and the East Bay's concatenated.

**New York** is PLUTO's `LandUse = '06'` (industrial & manufacturing) and nothing else: at the
2026-08-19 read, 9,295 lots are 9,310 records, 0.31 MiB.

**San Francisco** publishes no per-parcel land-use code, so its industry is assembled from two
DataSF datasets (`scripts/sf.ts`, `fetchSfIndustrial`). Land Use `c5ge-t6pj` carries floor area per
category rather than a class, and **PDR** — Production, Distribution & Repair — is the city's own
name for industry, so a parcel whose PDR floor area beats every other category is industrial by use.
That only sees buildings, though: a truck yard or a vacant industrial block has no floor area at all.
Zoning `3i4a-hu95` (`gen = 'Industrial'` — PDR-1-G, PDR-2, M-1, SALI …) does see those, and is the
**fallback, not the filter** — only about half the PDR-dominant parcels sit inside industrial zoning,
so requiring it would discard the other half. A parcel is therefore industrial if it is
**PDR-dominant**, OR it has **no recorded use of any kind and its centroid is inside industrial
zoning**. The parcel table's `geography_type = 'analytical'` rows are dropped first: they are named
analysis districts (the whole Presidio, all of Treasure Island, the blocks of Mission Bay South)
carrying modeled floor areas over polygons up to 2.1 km², and the real industrial land under them is
in the table as ordinary parcels anyway. At the 2026-08-20 read, 2,085 parcels qualify by use and 489
by zoning: 2,573 parcels, 2,576 records.

**The East Bay** is the one place of the three where a per-parcel land-use code is simply published:
Alameda County carries the assessor's own `UseCode` on the parcel geometry, refreshed monthly, and
the whole read is one `where` the way New York's is (`scripts/alameda.ts`, `fetchEastBayIndustrial`).
The industrial band is 4xxx, read off the county's published 198-row `Assessor_Office_Use_Codes`
table: 4000 vacant industrial land, 4100–4103 warehouse and its self-storage and cold-storage kinds,
4200–4205 light manufacturing through flex/R&D and data centers, 4300 heavy industrial, 4400
miscellaneous improved industrial, 4600/4601 quarries and landfill, 4800 trucking terminals, 4900
wrecking yards, and the condominium-industrial forms. Two rows inside the band are taken back out:
**4240** is a live-work condominium, which is housing filed against industrial stock, and **4500** is
a plant nursery, which is horticulture — SFEI's own crosswalk files nurseries under commercial. 4000,
vacant industrial land, is deliberately IN: it is the assessor's own reading that the land is
industrial while nothing stands on it, which is what San Francisco's zoning branch keeps.

That roll has one structural hole, and it is a large one: **tax-exempt land carries no use code at
all**. The Oakland Army Base, the rail yards along Maritime Street and the industrial half of Alameda
Point are publicly owned, so the parcel layer passes straight over the most industrial ground in the
region. The gap is filled from **MTC's regional Existing Land Use 2020**, compiled by SFEI
(`services3.arcgis.com/i2dkYWmb4wHvYPda/.../sfei_elu_2020_rel1/FeatureServer/0`, 465,381 polygons
over nine counties), read for `Ownership='Public'` and its own industrial classes only. Narrowed that
way on purpose: this layer's private rows are the same assessor roll four years staler on coarser
geometry, so taking them would redraw what the county already draws. `county='Alameda'` is likewise
load-bearing — the layer covers all nine counties and the region's box takes in San Francisco, so an
envelope query alone would hand back San Francisco's parcels for a second reading of land
`scripts/sf.ts` has already read. Its use codes are **not** the assessor's: 5000 here is Industrial
(General) where 5000 on a parcel is a rural homesite.

Two classes are named because of what they do rather than what they are called. **6510, Harbour &
Marine Transportation, is left out** — the class that sounds most like the port. In the East Bay it
names marinas: its two publicly-owned polygons are the Berkeley Marina headland (Cesar Chavez Park,
the fishing pier, the Adventure Playground), 0.64 km² of waterfront parkland that drawn as industrial
would both look wrong and price one of the best walks in Berkeley as a nuisance. And **the Port of
Oakland's container terminals are not in this layer at all**, which is the one gap left: TraPac,
Hanjin, most of Maersk and APL are filed under the assessor's exempt-property code 9217 ("Welfare,
Social Service, Low Income Housing"), and SFEI, being derived from the same roll, inherits it. The
land beside them — the rail yards, the Army Base, Ben E. Nutter Terminal — is covered, so the streets
a walker can actually reach still price correctly; the aprons behind the gates read as blank.

At the 2026-08-29 read, 3,400 assessed parcels and 296 tax-exempt polygons: 3,696 parcels for the
East Bay, 6,269 for the region, 6,276 records, 0.32 MiB.

Two things read it. The client, served verbatim as `public/industrial/<id>.bin` by
`serve-sources.ts`, fills every lot in one color for the overlay. And the **graph pass** samples it
into the per-edge industrial byte (the GRPH industrial column, `crates/tiler/src/industrial.rs`): every edge's own
polyline is walked a meter at a time and each sample probes 15 m to either side, a side scoring half
where its probe lands in a lot or within 12 m of one, so the byte is the length-fraction of the walk
fronting industrial land and a street with yards on both sides reads exactly twice one with yards on
one. A bridge or tunnel deck reads 0 whatever is under it. Deliberately not the commercial pipeline's
gate-then-`line_proximity` route: a Gaussian's tail reaches the residential street T-ing into a yard,
and its peak is a distance where what a walker minds is an amount.

### `data/historic/<id>.bin` — the designated historic districts, magic `HDST` (v1)

The **`LAND` polygon layout** exactly, under its own magic: the same 40-byte header, then `count`
even-odd polygons of varint-delta rings, and nothing after them. Written by the shared
`encodePolygons`. Both have one; a city with no source writes no file, and every edge of its
graph then reads 0 and the slider gates itself off, so the factor lights up from the file's
existence alone — the only thing it does not light up by itself is the hand-authored per-city
overlay list in `src/cities.ts`.

A district whose boundary is a multi-part MultiPolygon starts as several parts, as `INDL` splits a
multi-part lot. Districts are clipped to the coastline by whether **any vertex** is on land rather
than by their centroid, for the reason the industrial lots are: a boundary drawn around a waterfront
block runs out over the water, and the harbor districts (Governors Island, Ellis Island, South
Street Seaport; Northeast Waterfront) meet the coastline only at the shore. At the 2026-08-22 read no
district anywhere missed entirely.

The parts are then **dissolved**, so a record is a piece of designated ground rather than a register
entry. Two registers describe Oakland's old blocks — the city's survey of primary-importance areas
and the preservation zoning laid over it — and five of the eight zones sit almost on top of a survey
area; New York nests districts inside their own later expansions. The overlay fills each record
separately at 45% alpha, so an overlap composited to about 70% and read as a different, darker kind
of district. The union is what the router already saw: `contains_point` ORs its candidates, so no
edge's discount moves. New York's 159 districts come to 113 records and 57.9 KiB, the Bay Area's 89
to 82 records and 16.6 KiB, St. Louis's 125 to 79 records and 10.0 KiB. Small enough to commit plainly — these are the one `data/*.bin` **not**
tracked by git-LFS.

New York's geometry comes from the **LPC's own ArcGIS FeatureServer**, not from Socrata. The
dataset the city catalogs as "Historic Districts (Map)" (`xbvj-gfnw`) is a map *visualization*,
not a table:
its SODA rows come back as `{}` and its GeoJSON geometry as `null`, though `count(*)` passes through
to the table underneath. That table, `skyk-mpzq`, does carry geometry — but in **state-plane feet
(EPSG:2263)** rather than lon/lat, and it is **missing 18 designated districts**, among them the Park
Slope, Upper East Side, SoHo-Cast Iron and Greenwich Village extensions and Murray Hill, Carnegie
Hill, Vinegar Hill and East Village / Lower East Side outright — about a third of Park Slope's
landmarked area would simply not draw. DoITT's `HistoricDistrict_view` mirror is likewise stale (157
features, nothing designated after 2024-06-25). The LPC service is a strict superset of both, serves
`outSR=4326` on request, and is the table the copies are cut from. It is designated-only —
`STATUS_OF_BOUNDARY`, `LAST_ACTIO` and `CURRENT_STATUS` read DESIGNATED/DESIGNATED/Yes on every row —
so the read needs no `where` clause; calendared and proposed districts are a separate service.

Extensions are their own rows (25 of the 159), sitting flush against their parents, so a plain fill
draws a parent and its extensions as one continuous area. Four pairs genuinely **overlap**, each an
older small district later enclosed by a larger one — Carnegie Hill inside Expanded Carnegie Hill,
the two Central Park West block districts inside Upper West Side/Central Park West, and DUMBO against
Fulton Ferry. They are left undissolved, so those four patches paint twice and read darker.

San Francisco's comes from **DataSF `63x5-g3m4`**, "Historic Districts", which is Planning's own
table and holds every district anything has recognized — 204 rows, real WGS84 MultiPolygons on all
of them. What narrows it to a designation is `a10` and `a11`, the two Planning Code articles:
**Article 10** landmark districts (16) and **Article 11** downtown conservation districts (7), 23
together. The remaining 180 are National- and California-Register or survey districts carrying no
local designation, and a district can appear under several programs at once — Jackson Square is
three rows, one per program, of which only the Article 10 one is a city designation. The flag's
value is the string `Listed`, so `a10='Yes'` matches nothing and would write an empty artifact.

Two decoys sit beside it. "Map of Historic Districts" (`y75h-nbt2`) is the same trap `xbvj-gfnw` is:
a map visualization over the same table, `count(*)` passing through while every row reads back `{}`.
And the dedicated "Landmark Districts" table (`knm6-5ej6`) looks like the obvious answer and is not:
last updated 2023, only 14 of the 16 Article 10 districts (missing both adopted 2026-02-13), no
Article 11 at all, names uppercased, and multi-part districts split across rows. Planning's ArcGIS
`Preservation_Districts_All` mirror is stale the same way (187 features against Socrata's 204).
The two articles do not overlap each other, and the only intersections anywhere in the 23 are
digitizing noise — South End against Clyde and Crooks is under 2 m². Individually landmarked
BUILDINGS are elsewhere, as in New York: Article 10 landmarks in `97yj-54sx`, Article 11 building
ratings in `6m3x-8fu4`.

**The East Bay is Oakland's alone.** Berkeley is a verified absence — its 346 designated landmarks
and its historic districts are published as a PDF list of addresses and nothing else, with no ArcGIS
service among its 466 and no dataset among its 66 on Socrata — and no other of the seven cities
publishes any. Oakland designates in two registers that mean different things, and both are read
(`scripts/alameda.ts`, `fetchEastBayHistoric`):

- **`HistoricDistrict_API_shp`**, 58 **Areas of Primary Importance**: the top rating of the Oakland
  Cultural Heritage Survey and the city's own named districts — Preservation Park, Old Oakland, the
  Lake Merritt shore, Mountain View Cemetery, the 7th Street groups. The closest analogue Oakland has
  to an LPC district, and 7.9 km² of it.
- **`Combining_Zone_Set_4`** filtered to `CZ_label IN ('S-7', 'S-20')`, the 8 Preservation and
  Historic Preservation District combining zones actually written into the zoning map: the strict
  legal designation, 1.1 km², **four fifths of it outside any API area** (measured), which is why
  both are read rather than one.

The **341 Areas of Secondary Importance** in `HistoricDistrict_ASI_shp` are deliberately not read.
They are the survey's second rating; they are **15.1 km²**, more historic ground than New York's 159
LPC districts cover, over a city a fraction of the size; and their median piece is a few adjacent
buildings rather than a neighborhood, which is what `data/landmarks` is for. Drawn, they would read
as speckle over half of Oakland and would discount most of its streets. The decoy here is the same
one both other cities have: the Socrata copies on data.oaklandca.gov are 2013 snapshots of both
layers.

Note what this makes the Bay Area's file: **a designation set of two kinds**. San Francisco's is
Planning Code articles, Oakland's is a survey rating plus a zoning overlay. The graph pass reads
polygons and never asks.

Two things read it. The client, served verbatim as `public/historic/<id>.bin` by
`serve-sources.ts`, which fills every district in one color for the overlay. And the graph pass,
which bakes it into the per-edge historic byte (the GRPH historic column, `crates/tiler/src/historic.rs`): every
edge's own polyline is walked a meter at a time and each sample is tested UNDERFOOT, so the byte is
the length-fraction of the walk that falls inside a designated district. Deliberately not
`industrial.rs`'s sideways probes, though both read polygons — those exist because a walker is never
*in* a tax lot, where a district outline covers the street bed the walk is on, and probing would
smear the discount one street-width past a boundary the designation drew where it did on purpose.
A bridge or tunnel deck counts, unlike industrial's: a yard passes under a viaduct, where a viaduct
through a district is still amid its fabric. Overlapping districts need no dissolve —
`PolygonSet::contains_point` ORs its candidates, so an overlap reads as the union it is.

### `data/buildings/<id>.bin` — the footprints and their heights, magic `BLDG` (v1)

The **`LAND` polygon layout** (the same 40-byte header, then `count` even-odd polygons via the shared
`encodePolygons` body), followed by **two parallel trailing regions**, each one `u16` little-endian per
polygon in the same polygon order — mirroring how `TREE` appends its parallel crown/genus bytes. First
the **roof height** in **decimeters**; then the **base (ground) elevation** in decimeters, stored
biased by `+ELEVATION_BIAS_METERS` (100 m) so the shoreline's slightly-negative bases stay in the
unsigned range — recover it as `decimeters / 10 − 100`. A building whose footprint is a multi-part
MultiPolygon expands to several polygon records, each repeating that building's height and base, so both
regions stay parallel to the polygons. Written by `encodeBuildings`. The shade pass reads the heights
for the shadow pyramid and the graph pass for the per-edge shade bake (the `SHDB` artifact, not the
GRPH columns); the base elevations are still unread — folding them in would make the casters
terrain-aware, and bare-earth self-shadowing (hills/parks with no buildings) would need the separate
1-ft LiDAR DEM.

### `data/streets/<id>.bin` — the network, magic `STRT` (v6)

Header, 64 bytes:

| offset | type | field |
| --- | --- | --- |
| 0 | u8[4] | magic `STRT` |
| 4 | u16 | format version |
| 6 | u16 | header bytes |
| 8 | u16 | record bytes |
| 10 | u16 | reserved |
| 12 | u32 | segment count |
| 16 | f64 | origin longitude, degrees |
| 24 | f64 | origin latitude, degrees |
| 32 | f64 | coordinate scale, degrees per quantized unit |
| 40 | u32 | coordinate blob offset, from the start of the file |
| 44 | u32 | coordinate blob length |
| 48 | u32 | density blob offset, from the start of the file |
| 52 | u32 | density blob length, two bytes per vertex |
| 56 | u32 | name blob offset, from the start of the file |
| 60 | u32 | name blob length |

Then one 24-byte record per segment, starting at the end of the header:

| offset | type | field |
| --- | --- | --- |
| 0 | u32 | physicalid (CSCL id; repeated if one row contributed several parts) |
| 4 | u32 | offset of this segment's vertices within the coordinate blob |
| 8 | u16 | vertex count, at least 2 |
| 10 | u16 | street name id, an index into the name blob (`0xFFFF` = unnamed) |
| 12 | f32 | geodesic length, meters |
| 16 | u32 | index of this segment's first vertex within the density blob |
| 20 | u8 | rw_type: 1 street, 3 bridge, 4 tunnel, 5 boardwalk, 6 path, 7 step street, 10 alley |
| 21 | u8 | street width, feet, curb to curb (0 unknown) — the sidewalk offset comes from this |
| 22 | u8 | posted speed, mph (0 unknown) |
| 23 | u8 | flags: bit0 vehicular-only (`nonped='V'`), bit1 non-vehicular deck (`trafdir='NV'`), bit2 structure (a bridge or tunnel), bits 3-6 the per-side sidewalk bits below |

`nonped='V'` streets are drawn by the overlay but a router must never walk them, so the router
drops any segment with bit0 set. **Bridges and tunnels (rw_type 3/4) are included only when they
carry pedestrians** — the ingest's `$where` keeps `rw_type in (3,4)` rows only where `nonped` is
null or not `'V'`, so the Brooklyn Bridge promenade and the six other walkable East River decks
come in while the vehicular-only spans stay out. A non-vehicular deck (bit1) is itself the walking
surface and gets no sidewalk offset; a vehicular bridge or tunnel has sidewalks like a street and
is offset by its width.

**The per-side sidewalk bits (v6, flags bits 3-6)** say what each of the segment's two sides
actually carries, from the two sources `scripts/sidewalks.ts` reads:

| bit | set when |
| --- | --- |
| 3 | an OSM `footway=sidewalk` way flanks the **left** side |
| 4 | the same on the **right** side |
| 5 | a survey says the **left** side carries pavement |
| 6 | the same on the **right** side |

Bits 5-6 are the city's own survey where it publishes one — New York's planimetric ROW-sidewalk
polygons, San Francisco's 2014 Sidewalk Widths study — and OSM's `sidewalk=*` tag on the road itself
on any side that survey leaves unstated ("The sidewalk tags on the road itself", above). The bits
hold *presence*: a source stating a curb bare and no source having spoken both leave them clear, and
they are the same four bits either way.

Left and right are the digitization direction's — left is 90° counter-clockwise of travel, the
same convention the density blob's two bytes a vertex are ordered by and the one
`crates/tiler/src/sidewalks.rs` offsets the left sidewalk along. A side is *mapped* when the
corridor matcher finds an OSM sidewalk at ≥ 50% of the samples it takes every 20 m (perpendicular
distance in [2 m, half-offset + 12 m], bearing within 30° mod 180°, side by cross product), and
*surveyed* when the source that settles that side reads paved — for New York's probe, a station every
15 m, each fanned across the sidewalk's own width (±1.5 m where CSCL records a `streetwidth` and −3
to +6 m in 1.5 m steps where it records none and the half-offset is the citywide median standing in
for it), landing inside a `sub_code` 380000 polygon at ≥ 50% of its stations; for the road tags, the
tag under ≥ 50% of the same stations. "Surveyed", not "paved": the source
says a sidewalk is there, and says nothing about its material. All four
bits are **zero unless the segment is offsetted** (not `nonped='V'`, and a non-zero half-offset),
since a street with no derived sidewalks has no sides to ask about.

The graph pass reads them as the **existence gate**: a side has pavement at all if OSM maps a sidewalk
there **or** the survey draws one, and a street both of whose sides come back silent is **demoted to
its centerline** as a path edge. Existing is not the same as being *derived* — where OSM maps the
pavement, OSM's own way is the sidewalk edge, and the per-stretch exclusivity under
`public/routing/<id>.bin` cuts the derived offset back out of exactly the stretches it covers, so a
side OSM maps end to end gets no derived edge at all. Both sources are needed and neither alone will
do — OSM's silence is ambiguous (a mapping gap or genuinely no pavement: 40.5% of Bronx km is
unmapped where only 24.0% is really bare), the survey's is authoritative. **The East Bay has no
municipal survey at all**, so its bits 5-6 come from OSM's own `sidewalk=*` road tags instead ("The
sidewalk tags on the road itself", above); "The pedestrian network here is thinner" below has the
measured coverage and what it costs. Demotion is never deletion:
an alley has no sidewalk, but you walk the alley. Measured, the gate's own bits leave **15.4% of the
two-sides-a-street an unconditional derivation would place** with no pavement from either source
(Manhattan 11.0%, Brooklyn 11.1%, Queens 14.9%, the Bronx 17.2%, Staten Island 24.7%) and demote
**98.7% of alley km**; an OSM-only gate would have taken 48.4% of the Bronx. What the build reports
as `droppedSidewalkFraction` is a shade lower — 14.4%, and 97.2% of alley km demoted — because it
scores the gate's bits **or** a stretch OSM covers, which is the pavement the corner fan actually
works from: a run OSM maps is evidence the pavement is there whether or not it is enough of the side
to set the bit. Two build guards stand behind that number, both catching the rule being wrong rather
than the data being unusual: over 30% dropped citywide is an error (a STRT file whose bits were never
stamped reads as a city with no pavement), and so is under 95% of alley km demoting (the rule the
wrong way round).

Then the **coordinate blob**: per segment, `vertex count` (longitude, latitude) varint-delta
pairs, the first from the origin.

Then the **density blob**: the canopy cover at each vertex, a covered fraction of 0..1 quantized
to 0..255 — **two bytes per vertex**, the left sidewalk then the right, in the vertex order of the
coordinate blob. It is a fixed-size trailing region, and the ingest is the only writer that
leaves it empty: scripts/tree-data-fetch.ts writes the file with the blob zeroed, then `tiler ingest`
offsets the sidewalks from the coordinates it just read back and fills the blob in place.

Finally the **name blob**: a `u32` count of distinct names, then each name as a `u16` byte length
and that many UTF-8 bytes, back to back. The names are CSCL's normalized `stname_label` ("W 60
ST"), trimmed, deduped and sorted; a segment's record points at one by index (record offset 10),
or carries `0xFFFF` where the row had no label. Read once, sequentially — a build input for the
graph, not shipped to the client, so an offsets table would be ceremony.

### `data/paths/<id>.bin` — the OSM pedestrian/park network, magic `PATH` (v1)

**Byte-for-byte the STRT layout above** — the same 64-byte header, 24-byte records, coordinate
blob, zeroed density blob (filled in place by `tiler ingest`) and trailing name blob — so one
reader and one sampler serve both files. Only the magic (`PATH`), the format version (1) and the
meaning of a few record fields differ. Per 24-byte record:

| offset | type | STRT meaning | PATH meaning |
| --- | --- | --- | --- |
| 0 | u32 | physicalid | **OSM way id** (the ingest drops any way whose id exceeds a u32) |
| 4 | u32 | coordinate blob offset | same |
| 8 | u16 | vertex count | same |
| 10 | u16 | name id | index into PATH's own name blob (`0xFFFF` unnamed) |
| 12 | f32 | geodesic length, meters | same |
| 16 | u32 | first vertex in the density blob | same |
| 20 | u8 | rw_type | **kind: 6 = path, 7 = steps** (the two the model distinguishes) |
| 21 | u8 | street width | **0** — a path has no roadway, so it is sampled once on its line |
| 22 | u8 | posted speed | **0** |
| 23 | u8 | flags | **bit2 structure** (a bridge/tunnel deck or a non-zero `layer`) and **bit3 tunnel** (`tunnel` present and not `no`, or `covered=yes`) only; bits 0/1 are zero. A tunneled way sets both. Bit3 is the left-sidewalk bit on STRT, so read it as a tunnel only here |

Kind 6/7 both drive `half_offset_meters` to 0, so — exactly like a boardwalk or a CSCL path — the
one sample taken on the centerline fills both density bytes of the vertex. The name blob holds the
ways' **uppercased** `name` tags, deduped and sorted, in PATH's own index space; the graph pass
concatenates them after the street names and offsets the path name-ids by the street name count.
This is a committed **ODbL** source: it is an extract of OSM geometry, so its share-alike terms
follow it (see `data/README.md`).

### `data/sidewalks/<id>.bin` — the OSM sidewalk extract, magic `SWLK` (v1)

**Byte-for-byte the STRT layout too** — the same header, records, coordinate blob, density blob and
name blob, so the same reader serves it. It holds the OSM ways that describe a *street's own*
pavement, the exact set the PATH ingest excludes: `footway=sidewalk`, `footway=crossing` and
`footway=traffic_island` (crossings chain through median islands, so leaving the islands out would
cut every median crossing in two). Per 24-byte record, where it differs from STRT:

| offset | type | STRT meaning | SWLK meaning |
| --- | --- | --- | --- |
| 0 | u32 | physicalid | **OSM way id** (the ingest drops any way whose id exceeds a u32) |
| 10 | u16 | name id | index into SWLK's own name blob (`0xFFFF` unnamed — 98.7% of them) |
| 20 | u8 | rw_type | **kind: 20 = sidewalk, 21 = crossing, 22 = traffic island** |
| 21 | u8 | street width | **0** — these have no roadway of their own |
| 22 | u8 | posted speed | **0** |
| 23 | u8 | flags | **bit2 structure** (a bridge/tunnel deck or a non-zero `layer`) and **bit3 tunnel**, exactly as PATH's |

The kinds sit outside CSCL's `rw_type` range (1..10) and PATH's 6/7 on purpose: a reader pointed at
the wrong file gets a kind it cannot mistake for a road type. Geometry is land-clipped and
densified at 25 m exactly as PATH's is, but the density blob stays zeroed and **no pass fills it**:
`tiler ingest` never samples this file. A sidewalk edge takes the cover byte of the street side
the association matched it to instead, and one with no street beside it carries 0. This is a
committed **ODbL** source, like PATH (see `data/README.md`).

### `data/ferries/<id>.bin` — the ferry network, magic `FERR` (v2)

The time-independent ferry graph consolidated from the two NYC ferry GTFS feeds (above). Little-
endian; coordinates quantized to `COORD_SCALE` (1e-6°) about the south-west origin, exactly the
shared codec. Read by a later phase's routing graph; it carries no density blob (the ferry cost is
`rawTimeSeconds`, not canopy) and does not enter the manifest.

Header, 56 bytes:

| offset | type | field |
| --- | --- | --- |
| 0 | u8[4] | magic `FERR` |
| 4 | u16 | format version = 3 |
| 6 | u16 | header bytes = 56 |
| 8 | u32 | stop count S |
| 12 | u32 | segment count E |
| 16 | f64 | origin longitude, degrees |
| 24 | f64 | origin latitude, degrees |
| 32 | f64 | coordinate scale, degrees per quantized unit |
| 40 | u32 | geometry blob offset, from the start of the file |
| 44 | u32 | geometry blob length |
| 48 | u32 | name blob offset, from the start of the file |
| 52 | u32 | name blob length |

Then the sections, back to back. The **stop table** (S × 12 bytes) and the **segment table**
(E × 20 bytes) follow the header directly, so their offsets are implicit (`56` and `56 + 12·S`); the
geometry and name blobs carry explicit offsets because they are variable-length.

Stop record, 12 bytes — a stop in geographic coordinates, unsnapped:

| offset | type | field |
| --- | --- | --- |
| 0 | i32 | longitude, quantized |
| 4 | i32 | latitude, quantized |
| 8 | u32 | stop name id, an index into the name blob |

Segment record, 20 bytes — one unordered stop pair:

| offset | type | field |
| --- | --- | --- |
| 0 | u32 | stop A index (the lexicographically smaller stop key) |
| 4 | u32 | stop B index |
| 8 | f32 | `rawTimeSeconds` — median crossing + `min(headway/2, 600)` |
| 12 | u32 | geometry offset within the geometry blob; **0xFFFFFFFF = no geometry** (straight A→B) |
| 16 | u16 | geometry vertex count (0 when straight) |
| 18 | u16 | primary route's name id, an index into the name blob (`0xFFFF` = no route name) |

Then the **geometry blob**: per segment that has a polyline, `vertex count` (longitude, latitude)
zigzag-LEB128 varint delta pairs oriented A→B. The **first pair is the absolute quantized position**
(delta from the origin); the rest are from the previous vertex — the GRPH geometry convention. The
first and last vertices are the two stops' own coordinates. The blob is zero-padded to a 4-byte
boundary so the name blob starts aligned.

Finally the **name blob**: a `u32` count of distinct names, then each name as a `u16` byte length
and that many UTF-8 bytes, back to back — the GRPH/STRT trailing-name-blob layout. It holds the GTFS
`stop_name`s **and** the route display names together, deduped and sorted; a stop record's name id
and a segment's routeNameId both index it.

### `data/subway/<id>.bin` — the subway route lines and stations, magic `SBWY` (v3)

The subway system's route geometry and its station markers, each route with its published color and
names and each station with the set of routes serving it, so a renderer can draw one route at a
time — and one marker per station, or a bullet per line at it — without opening a second file. The
polyline body is the `HWAY` polyline idea (varint-delta vertices about a south-west origin) with an
explicit line table in front of it, and the station record is `FERR`'s stop record plus a route mask.
Little-endian throughout; coordinates quantized to `COORD_SCALE` (1e-6°), exactly the shared codec.
Never routed and never in the manifest; served verbatim to `public/subway/<id>.bin`.

Header, 60 bytes:

| offset | type | field |
| --- | --- | --- |
| 0 | u8[4] | magic `SBWY` |
| 4 | u16 | format version = 3 |
| 6 | u16 | header bytes = 60 |
| 8 | u32 | route count R |
| 12 | u32 | line count L |
| 16 | f64 | origin longitude, degrees |
| 24 | f64 | origin latitude, degrees |
| 32 | f64 | coordinate scale, degrees per quantized unit |
| 40 | u32 | station count S |
| 44 | u32 | geometry blob offset, from the start of the file |
| 48 | u32 | geometry blob length |
| 52 | u32 | name blob offset, from the start of the file |
| 56 | u32 | name blob length |

Then the **route table** (R × 16 bytes), the **line table** (L × 8 bytes) and the **station table**
(S × 20 bytes), back to back after the header, so their offsets are implicit (`60`, `60 + 16·R` and
`60 + 16·R + 8·L`); the geometry and name blobs carry explicit offsets because they are
variable-length.

Route record, 16 bytes — routes are in the MTA's own `route_sort_order`, so walking the table builds
a legend in map order:

| offset | type | field |
| --- | --- | --- |
| 0 | u8[3] | `route_color`, RGB — the line's color, straight from the feed |
| 3 | u8[3] | `route_text_color`, RGB — the color of the letter inside the bullet |
| 6 | u16 | short name id, an index into the name blob (the "1", "A", "S" a rider says) |
| 8 | u16 | long name id (the corridor; the only thing telling the three `S` shuttles apart) |
| 10 | u16 | index of this route's first line in the line table |
| 12 | u16 | how many lines this route owns — they are contiguous, so one route is one slice |
| 14 | u16 | `route_sort_order`, the MTA's display order (`0xFFFF` when the feed gives none) |

Line record, 8 bytes — one polyline:

| offset | type | field |
| --- | --- | --- |
| 0 | u32 | geometry offset within the geometry blob |
| 4 | u16 | vertex count, at least 2 |
| 6 | u16 | owning route index, so a line read on its own still knows its color |

Station record, 20 bytes — `FERR`'s stop record with a route mask and a complex id on the end.
Stations are sorted south to north, then west to east, then by name, so a renderer can rely on the
order:

| offset | type | field |
| --- | --- | --- |
| 0 | i32 | longitude, quantized |
| 4 | i32 | latitude, quantized |
| 8 | u32 | station name id, an index into the name blob |
| 12 | u32 | route mask — **bit *i* set means route *i* of the route table serves this station** |
| 16 | u32 | complex id, from 1 — the same id `TRNS` gives the station (see "Transfer complexes" there), or **0** where the station is in no complex |

The mask is a bitmask rather than a per-station list because 29 routes fit one word with room to
spare, which makes "does this route stop here" a single test and the whole set one read; the encoder
refuses to write a 30th route rather than silently dropping the ones that no longer fit. A bit is
set only where the route clears the service floor above, so a route whose track passes through is
not necessarily in the mask. Five routes is the widest mask in the city — nine stations reach it,
DeKalb Av and W 4 St-Wash Sq among them — and 199 stations are served by exactly one route.

Then the **geometry blob**: per line, `vertex count` (longitude, latitude) zigzag-LEB128 varint delta
pairs. The **first pair is the absolute quantized position** (delta from the origin) and the rest are
from the previous vertex — the `FERR`/`GRPH` geometry convention. Zero-padded to a 4-byte boundary
so the name blob starts aligned.

Finally the **name blob**: a `u32` count of distinct names, then each name as a `u16` byte length
and that many UTF-8 bytes — the `FERR`/`GRPH` trailing-name-blob layout. Route short names, route
long names and station names share the one deduped, sorted table, so every name id in the file
indexes it. There is no unnamed sentinel: a name the feed leaves empty gets the index of the empty
name.

The complex id is what the client merges records into markers on: two records sharing a non-zero id
are one place however far apart they lie, and a pair where either carries 0 falls back to distance
and name. New York's 496 records make **444 markers**, the Bay Area's 282 make **231**.

At the 2026-05-26 feed: **29 routes, 93 lines, 54,908 vertices, 496 stations in 444 complexes, 956
station-route pairs, 429 distinct names, 171,667 bytes.**

v2 is the same file with a 16-byte station record and no complex id, which the client merged records
by distance and name alone; nothing that reads it is deployed, so v2 is not accepted.

### `data/transit/<id>.bin` — the rail topology the router rides, magic `TRNS` (v2)

`SBWY` above is what the map draws; this is what the router rides, and the two are built from the
same feeds and the same route types (`scripts/transit.ts`, beside `scripts/subway.ts` and
`scripts/subway-gtfs.ts`, sharing their cache entries). It carries no geometry at all — a ride is a
time, not a shape — and instead carries the thing a graph needs and a map does not: every **stop
pattern** a route runs, in order, with the seconds from each stop to the next. The tiler turns a
pattern into a chain of platform nodes and a station into one station node, and the timetable those
board edges depart against is `public/transit-schedule/` below.

**Plain git, never LFS**, and small enough to stay that way: 65,724 bytes for New York, 22,752 for
the Bay Area. No `data/` pattern in `.gitattributes` matches it, so nothing has to be excluded.

A **pattern** is one (route, direction) and one ordered list of stations. A route runs several: the
full line, the express, the short turn, and a tail of one-offs a train laying up at a yard leaves in
the feed. A pattern is kept when it carries at least **2% of its own (route, direction)'s trips**,
and the busiest pattern of a direction is kept whatever its share. The shares run continuously from
a single trip upward — there is no empty band to aim at, unlike the display ingest's service floor —
so the value is set by what it costs against what it keeps: New York kept 138 of 218 patterns,
dropping 80 that between them carry 1.3% of its trips and a third of the platform nodes (6,357 down
to 4,084); the Bay Area kept 81 of 96, dropping 15 that carry 0.45%.

Each pattern's **lane id** starts as FNV-1a over its route id, its direction and the names of its
stations, as the feed itself writes them rather than as a rider is shown them. The graph bakes those
ids into its board edges and the daily timetable is keyed by them, so two artifacts written days
apart agree without either reading the other.

**Once given, an id is kept.** Both the rebuild and the daily timetable read the committed file and
give a pattern the id already there for the same run: the same route and direction, as many stops,
and every stop within **75 m** of its counterpart. So an agency renaming a stop moves nothing. Before
that rule the names alone decided, and three agencies' renames in the autumn of 2026 silently emptied
eight lines: "Jamaica Center-Parsons/Archer" becoming "Jamaica Center-York College" took New York's
E, J and Z. Matching is by place because `TRNS` carries no stop id, and Muni gives a moved stop a new
one anyway; the farthest a renamed stop has moved is 61 m, across its intersection.

A rebuild also keeps **every committed lane a train still runs on**, by the feeds or by the timetable
that is carried until its replacement starts, whatever the 2% share says. BART's feed drops a
timetable weeks before it ends, and a phone may hold an old graph for weeks after a deploy, so the
daily job must go on writing those lanes. A committed lane nothing runs on is dropped.

**An old graph and a new timetable, or the reverse, cannot board the wrong train.** A lane one of the
two lacks can't be boarded, and an id names the same run in both. A run with a new list of stops gets
a new id and has no trains on a graph built before it.

A station is the feed's own: a `parent_station` where the feed publishes one (every MTA and BART
stop), and otherwise the stop standing in for itself, with same-named stops within 100 m chained
into one — Muni publishes no parents at all and one stop per curb, so without that every
intersection would be two stations a median apart and a rider changing direction would have nowhere
to change. The `surface` flag is that same distinction: a feed that models its stops as stations is
saying they are enclosed places with a way in, so New York's 496 and BART's 50 are all stairs, and
Muni's are the curb — apart from the 21 platforms of the Market Street and Central Subway stations,
which the ingest names, because nothing in Muni's feed separates them from a stop on the tarmac.

**The name a rider is shown is not always the feed's.** Muni names a stop for the platform it is —
"Metro Castro Station/Downtown", "Van Ness Station Outbound" — and the graph shows that name to
someone about to walk in, so a Muni station loses a leading "Metro ", a trailing " Station" and the
direction written on its end after a slash or a space: **Castro**, **Van Ness**, **Civic Center**,
**Union Square/Market St**, **Chinatown - Rose Pak**. Only Muni's names are rewritten — BART and the
MTA already name the place — and only for display: the OSM `station_name` test, the cross-feed
complex join and the lane ids all still run on the feed's own text.

**The entrances** are where a station is actually entered, which is not its feed's point: New York
publishes 2,120 of them ("Subway Entrances and Exits: 2024", data.ny.gov `i9wp-a4ja`, joined to the
GTFS parent stop by its own `gtfs_stop_id` column) and BART names 132 in its feed as
`location_type=2` stops hung off their station. A station with no entrance row keeps the old
behavior — the graph enters it at its own point — which is where every curbside Muni stop stays,
since a curb has no way in.

**Muni publishes no entrance at all** — no `location_type`, no `pathways.txt`, nothing — so its 12
underground Metro stations are entered through OpenStreetMap: the `railway=subway_entrance` and
`railway=train_station_entrance` nodes in the box the Metro's platforms stand in, plus a kilometer,
rounded out to a hundredth of a degree so a stop moving a few meters does not re-fetch the cached
Overpass query. 63 nodes. Four carry `access=no` or `access=private` — a Van Ness door shut for
construction, Market & Sutter, Market & 4th, and a lift reached only through the CitiGroup Center's
lobby — and are skipped by name: a door nobody may walk through is not a way in. Each of the rest
goes to the station whose name the mapper wrote on it as `station_name`, where it wrote one and that
station stands within **300 m**, and otherwise to the nearest station within **150 m** — a Market
Street concourse runs the length of a block, so its far door stands well away from the point the
feed gives the platform. The wider cap is for the named ones alone, because a mapper who wrote the
station down has said what the distance can only guess at: it is what picks up Montgomery's Sansome
& Sutter head house, 153 m from the platform. The `name` tag is not the station: it is the corner
the door stands on ("Market & 8th St"). The kind is whatever the tags say where the descent is not a
stair (`highway=elevator`, `elevator=yes`, `entrance=elevator`, and `conveying=yes` for a moving
stair), and a node saying nothing is a stair.

Every Metro station has a mezzanine spanning both directions, so no door is one direction's alone
and no Muni station is split. The feed carries a stop per direction and the station table keeps
those apart, so one OSM node becomes an entrance row on each of them: **51 matched nodes, 91 rows,
over all 12 stations**. The 8 nodes matched to nothing are BART's own doors at 16th St Mission,
24th St Mission and Glen Park, which BART's feed already publishes, plus Market & 4th / Moscone at
161 m, which carries no `station_name` to reach the station with. The four Market Street stations
share a transfer complex with the BART station beneath them, but each station keeps its own nodes
and its own doors, and a change between them is a transfer edge: Embarcadero takes 7 OSM doors
beside BART's 6, Montgomery 8 beside 7, Powell 10 beside 8, Civic Center 7 beside 7.

**Which platform an entrance reaches is in no dataset**, and it matters at the 87 New York stations
with **no free crossover**, where a rider who goes down the wrong stair has to come back up and
cross the street. Those stations carry the `split` flag and the graph gives each of them one node
per direction. Two curated files beside the artifact settle the rest, both committed because their
sources are gone or unpublishable:

- `data/transit/nyc-no-crossover.txt` — the 87 GTFS parent stop ids. The live 2024 dataset dropped
  the flag; the only published copy is the MTA's retired `StationEntrances.csv` (May 2020), whose
  stations were joined to the nearest GTFS parent within 60 m. Curated by hand from here on.
- `data/transit/nyc-entrance-sides.txt` — the entrances the geometric rule gets wrong, by station
  and published point.

The rule itself: New York's railway runs right-handed, so a side platform lies under the pavement to
the **right** of its direction of travel and its stairs rise onto it. The side is the sign of the
cross product of the track's direction with the entrance's offset from it, and both come from the
**drawn track** — the `SBWY` display artifact (`data/subway/<city>.bin`), joined to a route by the
short and long names the two artifacts take from the same `routes.txt`, since `SBWY` carries no
route id. The nearest point on the route's polyline to the station is the origin and the chord of
the polyline over **25 m** either side of it is the axis, turned to face the way a direction-0 train
rides (a drawn shape runs whichever way it was published). An entrance within **8 m** of that axis
is astride the rails — a station house over the cut, a stair in the middle of a wide avenue — and
reaches both.

**Measuring from the station's own point will not do**, which is why the track is read at all: the
feed puts Nevins St over the northeastern pavement rather than between the tracks, so both of its
northeastern stairs came out within 8 m of a line through the station and reached both platforms,
where the MTA's own signs send the northeastern pair to the Manhattan-bound platform alone. A
station whose routes have no drawn shape falls back to the ride through the station point, which is
coarser but never unavailable.

Read against OpenStreetMap's own transcription of the sign text (1,031 `railway=subway_entrance`
nodes carrying a `description`, matched within 15 m and compared with the
`north_direction_label`/`south_direction_label` of data.ny.gov `39hk-dx4f`), the rule agrees with
the sign on **314 of the 316** entrances the signs decide at split stations; the other 2 are the
overrides file. BART needs none of this: every BART station has a paid mezzanine spanning both
platforms, so its entrances serve both sides.

Header, 64 bytes, little-endian; coordinates quantized to `COORD_SCALE` (1e-6°) about a south-west
origin, exactly the shared codec:

| offset | type | field |
| --- | --- | --- |
| 0 | u8[4] | magic `TRNS` |
| 4 | u16 | format version = 2 |
| 6 | u16 | header bytes = 64 |
| 8 | u32 | station count S |
| 12 | u32 | route count R |
| 16 | u32 | pattern count P |
| 20 | u32 | pattern-stop blob length |
| 24 | f64 | origin longitude, degrees |
| 32 | f64 | origin latitude, degrees |
| 40 | f64 | coordinate scale, degrees per quantized unit |
| 48 | u32 | name table offset, from the start of the file |
| 52 | u32 | total bytes |
| 56 | u32 | entrance count E |
| 60 | u32 | transfer section offset, from the start of the file; **0** in a file written before it |

Then the **station table** (S × 16), the **entrance table** (E × 16), the **route table** (R × 12)
and the **pattern table** (P × 16), back to back after the header, so their offsets are implicit
(`64`, `64 + 16·S`, `64 + 16·S + 16·E` and `64 + 16·S + 16·E + 12·R`); the pattern-stop blob follows
them and the name table carries an explicit offset.

Station record, 16 bytes — sorted south to north, then west to east, then by name:

| offset | type | field |
| --- | --- | --- |
| 0 | i32 | longitude, quantized |
| 4 | i32 | latitude, quantized |
| 8 | u32 | station name id, an index into the name table |
| 12 | u16 | complex id, from 1 (see "Transfer complexes" below), or **0** where the station is in none |
| 14 | u8 | flags: **bit 0 = surface**, a station entered off the pavement rather than down a stair; **bit 1 = split**, no free crossover, so the graph gives it a node per direction, whatever complex it is in |
| 15 | u8 | pad |

Entrance record, 16 bytes — ordered by station, then west to east:

| offset | type | field |
| --- | --- | --- |
| 0 | i32 | longitude, quantized |
| 4 | i32 | latitude, quantized |
| 8 | u16 | station index |
| 10 | u8 | sides: **bit d** = it reaches the platform of pattern direction d; **3** = both, which is every entrance of a station that is not split |
| 11 | u8 | kind: 0 stair, 1 escalator, 2 elevator, 3 ramp, 4 station house, 5 passage (an easement, walkway, underpass or overpass — a corridor rather than a descent) |
| 12 | u8 | flags: bit 0 = a rider may enter here, bit 1 = a rider may leave here |
| 13 | u8 | pad |
| 14 | u16 | name id, `0xFFFF` — the slot a door's own wording would go in, which nothing writes yet |

Route record, 12 bytes — routes are ordered by id, which is the display ingest's id for the same
line (`A`, `muni:N`, `bart:Yellow`), so the two artifacts can be joined on it:

| offset | type | field |
| --- | --- | --- |
| 0 | u8[3] | `route_color`, RGB, straight from the feed |
| 3 | u8[3] | `route_text_color`, RGB |
| 6 | u16 | short name id (the "A", "N", "Yellow" a rider says) |
| 8 | u16 | long name id (the corridor) |
| 10 | u16 | route id name id |

Pattern record, 16 bytes — patterns are ordered by lane id, which is the only thing about them the
timetable also knows:

| offset | type | field |
| --- | --- | --- |
| 0 | u32 | lane id |
| 4 | u16 | route index |
| 6 | u8 | GTFS `direction_id` |
| 7 | u8 | pad |
| 8 | u16 | stop count |
| 10 | u16 | pad |
| 12 | u32 | offset into the pattern-stop blob |

Then the **pattern-stop blob**: per pattern, per stop, two plain LEB128 varints — the **station
index**, then the **seconds since the previous stop** (0 for the first). Both non-negative, so no
zigzag. That second number is the ride the tiler bakes into the edge between the two platforms, and
its running sum is the offset the timetable uses. It is the MEDIAN over the trips running the
pattern, forced non-decreasing, so two trips that disagree about a second cannot make a ride run
backwards. Zero-padded to 4 bytes so the name table starts aligned.

Finally the **name table**: a `u32` count, then (count+1) × `u32` byte offsets into the following
UTF-8 blob — the `GRPH`/`FSCH` layout, so a name is an O(1) read. Station names, route short names,
route long names, route ids and complex names share it.

Last, zero-padded to 4 bytes, the **transfer section** at the header's offset 60: a `u32` complex
count, then per complex of two or more stations (8 bytes) a `u16` complex id, a `u16` pad and a
`u32` name id; then a `u32` transfer count and per transfer (8 bytes, ordered by from, then to) a
`u16` from station index, a `u16` to station index, a `u16` of seconds and a `u8` of flags, **bit 0 =
published** (the seconds are the agency's `min_transfer_time`; clear, they are 0 and the graph
estimates the walk), then a pad byte. It sits past the name table, where a v2 reader never looks, so
the format stays v2 and the tiler's other passes, which read the file through the same codec, are
untouched.

**Transfer complexes.** One builder (`buildComplexes` in `scripts/subway-format.ts`) makes the
complex ids both this file and `SBWY` carry, from three sources: each feed's `transfers.txt` pairs
between two different stations, with their `min_transfer_time` (a station's pair to itself is
dropped, since changing lines on one platform set is no walk); the MTA's own complex list ("MTA
Subway Stations and Complexes", data.ny.gov `5f5g-n3cz`), which names the complex ("14 St/8 Av",
written "14 St / 8 Av") and adds South Ferry and Whitehall St, which share a complex id but no
`transfers.txt` pair; and, in the Bay Area where neither feed publishes one, name joins — a Muni
and a BART station within 150 m whose names agree, and a Metro station's two direction platforms
within 60 m. A complex's stations are its connected components; every pair a source joins without
publishing a time becomes an unpublished transfer both ways. A complex the MTA does not name takes
its stations' names, agreeing ones ("Powell", "Powell Street") down to the shortest and the rest
joined "A / B". Where a feed publishes transfers every station gets an id (a lone station its own),
elsewhere only a joined one does, so a Muni curb stays 0.

At the 2026 feeds: New York **29 routes, 496 stations in 443 complexes, 136 patterns over 4,067
pattern stops** (the longest, the 2 from Flatbush Av to Wakefield, 61 stops and 106 minutes); the Bay
Area **16 routes, 312 stations (241 at street level), 73 patterns over 1,408 stops**; St. Louis
**2 routes, 39 stations (35 at street level), 13 patterns**, with no entrance rows, so every MetroLink
station is entered at its own point.

### `public/ferry-schedule/` — the ferry timetable, magic `FSCH` (v1, derived, **committed**)

FERR above flattens the whole timetable into one crossing-plus-average-wait figure per stop pair,
because a time-independent cost has nowhere to put anything else, and the graph pass bakes that
figure into the routing graph. This is the timetable itself, kept out of the graph so it can be
refreshed without one. Baking it in would mean rebuilding `public/routing/<id>.bin`, which is the
graph pass — 28 minutes for New York from cold, and a deploy only reruns it at all when that city's
graph stamp fails. `scripts/ferry-schedule.ts` writes it,
`crates/core/src/ferry.rs` reads it, and the router falls back to the baked figure whenever it
is missing.

**In the Bay Area that fallback is not a graceful degradation, it is a wrong answer.** New York's
ferries compete with bridges, so a city routing on the baked figure merely misprices a boat it did
not have to take. San Francisco and the East Bay are joined by nothing else — every ferry edge there
is a cut edge of the graph — and the baked figure is a crossing plus half a headway capped at ten
minutes, available at every hour of the clock. Without this artifact a walk planned at three in the
morning crosses the bay on a boat that is not sailing, and nothing says so. With it, the ninety-minute
wait cap makes the edge cost Infinity and the router answers **no route**, which is the truth.

SF Bay Ferry's committed record holds **51 lanes over 7 services, 392 departures**, in effect from
2026-08-28. What that means for the crossing: the Ferry Building sails to Oakland from 07:05 to
21:20 on a weekday and Oakland sails back from 05:55 to 17:00, with the evening return going from
Gate G; **nothing crosses between about 22:40 and 05:55**, and a walk planned inside that window has
no route between the two halves at all. Note also that the Ferry Building is **three terminals**, not
one — the feed names Gates E, F and G as separate stops, and they carry different lanes — so a walker
is routed to the gate their boat leaves from and walks between them on land like anyone else.

Two files per city, both **committed and never LFS-tracked** (raw.githubusercontent serves an LFS
file's pointer text, which would break the client fetch — the same rule as `public/sheds/`):

- **`<id>.bin`** — the one FSCH record in effect now.
- **`<id>-past.bin`** — every superseded record, appended whole and never rewritten. Each carries the
  day range it was in effect for, so a route planned on a past day is planned against the timetable
  that actually ran that day. Walked front to back by record length; only a day before the standing
  record's first day is worth fetching it for.

The daily job (`.github/workflows/daily.yml`) re-reads both GTFS feeds and compares everything past
the header. That part is a **function of the two zips and the records already published**, which fill
the days before an early timetable starts (below, under the rail timetable) — lanes, services and
exceptions are all sorted before they are written — so an unchanged feed produces identical bytes and
the job's "nothing to commit" path fires. A change closes the standing record the day before, appends it to
the history file, and opens a new one from today.

Header, 40 bytes, little-endian:

| offset | type | field |
| --- | --- | --- |
| 0 | u8[4] | magic `FSCH` |
| 4 | u16 | format version = 1 |
| 6 | u16 | header bytes = 40 |
| 8 | u32 | first day in effect, `YYYYMMDD` |
| 12 | u32 | last day in effect, `YYYYMMDD`; **0 while this is the standing record** |
| 16 | u32 | service count |
| 20 | u32 | exception count |
| 24 | u32 | lane count |
| 28 | u32 | departure blob length |
| 32 | u32 | name table offset, from the start of **this record** |
| 36 | u32 | record bytes, padding included — what walks the history file |

Then the sections back to back, each 4-byte aligned, their offsets implicit from the counts above.

1. **Services** (count × 12): `u32 start day`, `u32 end day` (both `YYYYMMDD`), `u8 weekday mask`
   (bit 0 Monday … bit 6 Sunday), 3 pad bytes. Straight out of `calendar.txt`. A service named only
   by `calendar_dates.txt` gets a zero mask over a zero range, which never matches a weekday — which
   is exactly what an exceptions-only service is.
2. **Exceptions** (count × 8): `u32 day`, `u16 service index`, `u8 type` (1 = added, 2 = removed),
   1 pad byte. `calendar_dates.txt`, and it applies **whatever the calendar range says** — a service
   is active on a day when its mask matches inside its range, then these override.
3. **Lanes** (count × 16): `u16 from-stop name id`, `u16 to-stop name id`, `u16 route name id`
   (`0xFFFF` = none), `u16 service index`, `u16 departure count`, 2 pad bytes, `u32 offset into the
   departure blob`. A lane is **directional** — the sailings out of one terminal toward the other —
   and split by route as well, so the client can name the boat without a route id per departure. It
   is keyed by stop **name** because that is the only thing about a ferry edge that survives a graph
   rebuild (GRPH's byte-60 endpoint side table); the build fails loudly if two ferry stops share one.
4. **Departure blob**: per lane, its sailings in order, each a pair of plain LEB128 varints — the
   gap in seconds from the previous departure (the first absolute, from midnight of the service day,
   so a GTFS `25:10:00` reads as 90600) then that sailing's own crossing seconds. Both non-negative,
   so no zigzag. Zero-padded to 4 bytes.
5. **Name table**: `u32 count`, then (count+1) × `u32` byte offsets into the following UTF-8 blob —
   the GRPH name-table layout, so a name is an O(1) read. Stop names and route names share it.

The router resolves a record against a departure instant (`crates/core/src/ferry.rs`): the services
running on each of the **three** days around it, then per ferry edge the sailings out of each of its two
terminals, merged across routes and shifted into seconds from midnight of the routed day. Three days
because a walk beginning near midnight catches a boat on the next service day, and because GTFS
writes an after-midnight sailing as the previous day's 25:10.

### `public/transit-schedule/` — the rail timetable, magic `TSCH` (v1, derived, **committed**)

The ferry timetable's twin, for the same reason and in the same shape: `TRNS` above is baked into the
routing graph, nothing in the daily path can rebuild that graph, so the timetable that moves lives on
its own. `scripts/transit-schedule.ts` writes it, `crates/core/src/transit.rs` reads it, and the
two files per city — `<city>.bin` in effect now, `<city>-past.bin` every superseded record with the
day range it ran for — are published by the code both timetables share (`scripts/schedule-record.ts`),
so an unchanged feed rewrites identical bytes and the daily job's "nothing to commit" path fires.
**Committed and never LFS-tracked**, the same rule as `public/sheds/`.

Where the ferry timetable lists sailings, this lists **headway bands**: per lane and service, a
window with a start, an end and the seconds between trains inside it. A rail feed is an order of
magnitude more departures than a ferry one — New York's rail publishes 20,353 where its ferries
publish 2,969 — and what a walker needs from a five-minute service is that a train comes in about five
minutes. The bands fold those 20,353 into 3,036, and the departure they model for a real train is a
mean of **20 seconds** out, 89% of them inside a minute and none more than 4:16. Where service is
sparse enough for the exact minute to matter the bands are short and say so; a band of one train is
that train and nothing else.

A band's departures are `start`, `start + headway`, … up to `end`, **and `end` itself**, which is the
window's last train whether or not the grid lands on it: the headway written is the mean over the
window, so the last grid point can fall a few seconds short of the real last train, and answering
"no train" there would lose it. The grouping keeps a gap in a band while it sits within
`max(60 s, 0.1 × mean headway)` of the mean so far, which is the slack a published timetable rounds
to; at two minutes and a quarter the mean error is 75 seconds for 1,200 bands saved, so this is the
end of the trade worth having.

A lane is a `TRNS` **pattern** and a service, and it is keyed by the pattern's **lane id**, not by an
index into anything — the graph is built days before this file and the two must agree with nothing
between them. `frequencies.txt` is read where a feed publishes it: its rows are bands already, and
the trip's own `stop_times` are a template nobody departs on. Neither the MTA's, Muni's nor BART's
feed publishes one today, so every band in the committed artifacts is derived from `stop_times`.

Header, 44 bytes, little-endian:

| offset | type | field |
| --- | --- | --- |
| 0 | u8[4] | magic `TSCH` |
| 4 | u16 | format version = 1 |
| 6 | u16 | header bytes = 44 |
| 8 | u32 | first day in effect, `YYYYMMDD` |
| 12 | u32 | last day in effect, `YYYYMMDD`; **0 while this is the standing record** |
| 16 | u32 | service count |
| 20 | u32 | exception count |
| 24 | u32 | pattern count |
| 28 | u32 | lane count |
| 32 | u32 | band blob length |
| 36 | u32 | offset blob length |
| 40 | u32 | record bytes, padding included — what walks the history file |

Then the sections back to back, each 4-byte aligned, their offsets implicit from the counts above.

1. **Services** (count × 12) and 2. **exceptions** (count × 8): byte for byte the `FSCH` tables — a
   `u32` start day, `u32` end day and `u8` weekday mask per service; a `u32` day, `u16` service index
   and `u8` type (1 = added, 2 = removed) per exception. A service named only by `calendar_dates.txt`
   gets a zero mask over a zero range, which never matches a weekday.
3. **Patterns** (count × 12): `u32 lane id`, `u16 stop count`, 2 pad bytes, `u32 offset into the
   offset blob`. Ordered by lane id, exactly as `TRNS` orders them.
4. **Lanes** (count × 12): `u16 pattern index`, `u16 service index`, `u16 band count`, 2 pad bytes,
   `u32 offset into the band blob`. One per (pattern, service) that runs at all.
5. **Band blob**: per lane, its bands in order, each three plain LEB128 varints — the start's gap
   from the previous band's start (the first absolute, from midnight of the service day, so a GTFS
   `25:10:00` reads as 90600), then the window's length in seconds, then the headway (**0 = a window
   of one train**).
6. **Offset blob**: per pattern, per stop, the seconds since the previous stop as a plain LEB128
   varint (0 for the first) — the same numbers `TRNS` carries beside its station indices, repeated
   here so a client can turn a first-stop departure into a departure at the stop the walker is
   standing at without reading the graph.

The router resolves a record against a departure instant (`crates/core/src/transit.rs`): the
services running on each of the **three** days around it (`crates/core/src/schedule.rs`, shared with
the ferry reader), then per lane the bands of those days as seconds from midnight of the routed day. Three days
because a walk beginning near midnight catches a train on the next service day, and because GTFS
writes an after-midnight departure as the previous day's 25:10. `board(laneId, stopIndex, elapsed)`
then answers with the first departure at that stop at or after `elapsed`, or null once the last train
is gone.

**What was running keeps running until its replacement starts.** An agency may publish its next
timetable early and drop the current one from the feed: BART's feed of 2026-12-23 held only services
starting 2027-01-11, and the MTA's of 2026-10-28 only ones starting November 1. So both timetables
look for days a feed, or one of its routes, skips but covers later, and fill each from the newest
published record that covers it (`carryForward` in `scripts/schedule-record.ts`). The copied services
keep their own calendar and holidays and stop the day before the replacement starts. Where no record
covers the day and the whole feed is silent, what ran last goes on. A route the feed no longer has at
all has ended and is not carried.

**A line that loses its trains fails the job.** `transit-schedule.ts` compares each line's
departures, per direction, over the coming week with those of the week before, and one left with
under a quarter of them is named in an error and fails the step (`stoppedLines`). The timetables are
written first and the later steps run regardless, so everything is still published. On the records
from September to December 2026 it fires for the four real breaks and nothing else, and it stops
after a week, once the week before is as empty.

**A service its feed outlasts is closed here, not left to the client.** Past a service's own end the
client keeps it running if it ran on most of its last six same weekdays, which is right for a feed
that has simply run out and wrong for one that goes on: MetroLink's services are dated periods
(`326-T1` to Friday, `330-T1` from Monday), and an expired one would run beside its successor. So the
build writes a "removed" row on each of the service's weekdays for the six weeks after its end
wherever the feed's calendar reaches past it (`closeEndedServices`). A service still running when its
feed runs out keeps the vote, or gets "added" rows where it is too new to win one.

At the 2026 feeds: New York **138 patterns, 308 lanes, 3,036 bands over 7 services, 29,260 bytes**;
the Bay Area **81 patterns, 403 lanes, 1,605 bands over 17 services and 51 calendar exceptions,
18,548 bytes**. The Bay Area has more lanes over fewer patterns because Muni and BART between them
publish 17 services where the MTA publishes 7.

### `public/addresses/<city>.bin.gz` — every street address, magic `ADDR` (v1, derived, **committed**)

The routing graph already carries street names, so the part of "312 Court St" that is not on the
device is the house number. A city here is a **list of feeds**, because a city is not always one
publisher's idea of one:

| city | feed | rows read | read as |
| --- | --- | ---: | --- |
| New York | NYC AddressPoint (`uf93-f8nk`) | 967,871 | one CSV export |
| Bay Area | SF EAS (`ramy-di5m`) | 388,568 | one CSV export |
| Bay Area | Alameda County `Address_Points` | 296,494 | ArcGIS feature service, paged |
| St. Louis | the city's `ASSESSOR/PARCEL_PTS` parcel points | 134,252 | ArcGIS map service, paged |
| St. Louis | St. Louis County `OpenData` Address Points | 265,791 | ArcGIS feature service, paged |

`bun run update-addresses` (`scripts/addresses.ts`) concatenates a city's feeds and encodes them
**once**, so a name occurring in two of them is two streets in the artifact rather than one run
spanning the bay. The Socrata feeds come down through their **CSV export**, which answers a whole
dataset in one request where the JSON API pages it; the county's is a feature service and is paged at
10,000 rows a request (five times the layer's own page, under `maxRecordCountFactor`) and cached a
page at a time, the way `scripts/alameda.ts` reads the same server's centerline.

The county publishes 636,418 points for all fourteen of its municipalities. The seven this map covers
— Alameda, Albany, Berkeley, Emeryville, Oakland, Piedmont, San Leandro, the same set the land and
the centerline are cut to — are **296,494** of them, and the rest are left where they are: a street
the graph does not have is a search result that goes nowhere. A floor of 250,000 on what the paged
read returns fails the build rather than shipping a city whose search box cannot find half its doors.

The format is frozen in `src/search/address-format.ts`: the builder and the client share its
house-number helpers and its borough table, so neither can drift into its own idea of what "12-34"
means.

Committed, like `public/ferry-schedule/` and for the same reason — nothing in a build or a deploy
writes it — and **never LFS-tracked**. A monthly job re-reads both cities and rewrites it, described
under the search index below. Stored **gzipped**: Pages serves `.bin` uncompressed, so this
is a third smaller both in the repo and against the Pages cap, and the client inflates it with
`DecompressionStream`. New York is 2.53 MB gzipped over 967,230 addresses on 9,387 streets, the Bay
Area 1.09 MB over 472,223 on 6,414 — 2.6 and 2.3 bytes an address, which is cheaper than one zoom
level of any pyramid.

| offset | type | field |
| --- | --- | --- |
| 0 | u8[4] | magic `ADDR` |
| 4 | u8 | format version = 1 |
| 5 | varint | name blob bytes |
| .. | UTF-8 | the street names, `"\n"`-joined, **ascending** |
| .. | varint | place blob bytes |
| .. | UTF-8 | the places, `"\n"`-joined, ascending; **empty for a city that is one place** (neither is, today) |
| .. | varint | street count |

Then that many streets, ordered by (name, place), each of them a `nameIndex`, a `placeIndex`, a
`count`, and then `count` addresses:

| field | written as |
| --- | --- |
| number | `zigzag(major delta) * 2 + hasExtra` |
| extra | only when `hasExtra`: `minor * 32 + suffix` |
| latitude | zigzag delta, units of 1e-5° |
| longitude | zigzag delta |

All LEB128, and every delta **runs within one street and resets at the next**, the first of each from
zero. That is why the body is grouped by street rather than sorted globally: a query names a street
first, so only that street's few hundred addresses are ever decoded.

A street is a **name and a place**, not a name. New York does not qualify its street names and has
five Court Streets, one in Staten Island and one in Brooklyn; run together they would answer "312
Court St" with whichever the sort happened to put first and show no sign that it had chosen. The
place costs less than nothing — a borough's run is geographically tight, so the coordinate deltas get
*smaller*, and New York's 8,215 names spread over 9,387 streets came out 54 KB smaller gzipped than
the merged file did. New York's places are the five boroughs, mapped from AddressPoint's
`boroughcode` through `NYC_BOROUGHS`.

The Bay Area's eight are San Francisco and the seven East Bay municipalities, and the artifact is why
they are needed rather than merely tidy: **5th Street runs in Berkeley, Oakland and Alameda**, Park
Street in five of the eight, and Park Avenue in three. San Francisco's own rows carried the empty
place while it was the only half of the city; they carry the city's name now, because a street with
nothing beside it in a file where every other one says which town it is in reads as a missing label
rather than as the one place that needs none. St. Louis's 28 places are past the 15 a nibble could
name, which is why the search index's place moved to a byte of its own in SRCH v2; `MAX_PLACES` in
`src/search/search-format.ts` is now 255.

A house number is three parts because the two cities disagree about what one is. `major` is the
number everyone has; `minor` is Queens' hyphen ("25-07" is house 7 on block 25, and sorts by both);
`suffix` is San Francisco's trailing letter ("269B"), 1-26 for A-Z. Both are zero for almost every
address in both cities, so they cost the one bit of `hasExtra` rather than a field of their own, and
only an address that has one pays the extra byte. **`minor` is a number, so the source's padding is
not kept** — "25-07" comes back as "25-7", which parses and matches either way but is not what the
sign on the house says.

Coordinates are quantized to 1e-5° (1.1 m north-south, 0.85 m across at these latitudes) — a pin
lands on the right building, and a finer grid would spend a byte an address on noise the sources do
not have. Both Bay Area feeds are **per unit**, so one six-flat is six rows of one address; addresses
identical in number and in quantized position are collapsed within their street, which is what takes
the region's 684,921 readable rows down to 472,223. New York's file is per address and loses only 450
that way.

Street names are stored exactly as the source writes them, upper case and all, and the client
prettifies for display (`src/routing/street-names.ts`): keeping both spellings would mean shipping
both. The East Bay brought a second abbreviation tradition with it — Alameda County writes `AV`,
`BL`, `TE`, `PW`, `CI` where New York and San Francisco write `AVE`, `BLVD`, `TER`, `PKWY`, `CIR`,
and 1,131 of the region's 4,500 East Bay streets end in `AV` alone — so the prettifier's table now
carries both. Only county spellings that occur in **no** New York or San Francisco street name were
added: its `CRES`, `CV`, `PK` and `PT` do occur in New York, meaning the same words, and expanding
them would rewrite twenty-six of its names and the committed search index built over them. Rows that cannot be carried
are **counted and reported** rather than dropped quietly — 191 in New York, all a shape the format has
no room for (a letter inside the hyphen, "2701-B8", the buildings of one complex), and 141 in the Bay
Area — 24 San Francisco half addresses whose suffix is "½" rather than a letter, and 117 Alameda
County ones written the other way round, "489.5". A New York row whose `boroughcode` is not one of
the five would join them, as would a county row whose `MUN` is not one of the seven; today every row
has one.

St. Louis has two feeds and a gap. **The city publishes no address points**, so its parcel points
stand in: one point per lot at the lot's lowest number (`LowAddrNum`), with the street put together
from `StPreDir StName StType StSufDir` and the assessor's `AV` and `LA` written `AVE` and `LN`, the
way the city's street layer — and so the graph — spells them. A corner lot or a row of flats on one
parcel answers only its lowest number. The county's layer is real address points, read where
`STATUS` is `Current` and the municipality code is one of the 26 corridor municipalities or
unincorporated; each row is then kept only where the region's land holds it, which drops 159,303 of
the 265,791, nearly all of them unincorporated county far from the corridor. Places are the
municipality names, "St. Louis County" for the unincorporated pockets the land filled, and "St. Louis"
for the city — 28 places in all. **East St. Louis publishes no address layer** that turned up
(St. Clair County's GIS has none in public), so its doors are found only by Overture place or street
name. The region is 0.60 MB gzipped over 234,078 addresses on 4,317 streets, 2.6 bytes an address;
40 rows could not be carried. Both St. Louis feeds are read with the repo's user agent, since the
county's server refuses the default ones.

### `data/places/<city>.jsonl` — the named places (derived, gitignored, **intermediate**)

Everything a destination box gets typed at that is not an address: the shops, restaurants, parks,
schools, stations and landmarks. `bun run update-places` (`scripts/places.ts`) reads them out of
**Overture Maps**, release **`2026-09-23.1`**, pinned in the script — bumping it is a deliberate act,
because every count below was measured against that release and has to be re-measured with the next.
The monthly job described under the search index leaves this constant alone and passes it the newest
release the bucket holds instead, naming that release in the commit it writes: Overture drops a
release from its public bucket after 60 days, so a job reading a fixed pin would find nothing there
two months on.

This is **not the shipped artifact**. It is the join done once, in a form the shipped index reads:
`public/search/<city>.bin.gz` below is built from this file plus the address file, so a rebuild of
the index costs seconds rather than another read of the planet. One JSON object per line:

| field | |
| --- | --- |
| `name` | Overture's `names.primary`, the name on the sign |
| `category` | Overture's `taxonomy.primary`, or null — 1,758 distinct in New York, 1,396 in San Francisco |
| `lat`, `lng` | always present, joined or not |
| `street` | the **address file's** spelling of the street, or null |
| `houseNumber` | `{ major, minor, suffix }`, the shape `parseHouseNumber` answers, or null |

Overture publishes the planet as 10.5 GB of parquet on S3, but every row carries its own `bbox`
struct and the files are spatially ordered, so a DuckDB predicate on it prunes at the row group and
only the ranges holding a city are ever fetched: **both cities read in about twenty-five seconds**, over
the open internet, with no account. The box is only a prefilter — the outline that decides what is
in the city is Overture's own `divisions` theme, the `New York` **locality** and the `San Francisco`
**county** land polygon, read the same way. That is the difference between 627,452 rows in New York's
box (which holds Newark, Jersey City and Yonkers) and **464,742** in New York. San Francisco's county
polygon reaches out to the Farallon Islands, so the division is prefiltered by *intersection* with
the city box rather than containment, or its own box would fail the test.

A source is a **list** of divisions, because St. Louis is not one: Overture files the independent
city as the `Saint Louis` **county**, and the region adds `East Saint Louis` and the 26 corridor
municipalities as **localities**, each checked to be there exactly once. Land divisions do not
overlap, so a place joins at most one outline. The corridor's four unincorporated pockets have no
division, so the places in them are missed. Against release `2026-10-21.0` St. Louis reads 34,027
places and keeps 29,858, 63.6% of them joined to an address — lower than the other two because East
St. Louis has no address file and the county's points miss part of Kirkwood's numbers.

Places are kept where `confidence >= 0.5` and Overture does not say `permanently_closed`. Below that
the names stop being things anyone would type — a phone number where the name goes, a half-read
shopfront — and the cut is the visible choice `MIN_CONFIDENCE` is there to make: it takes New York
from 464,742 to **362,262** and San Francisco from 73,145 to **61,530**.

### `data/places/<city>-neighborhoods.jsonl` — the parts of a city (derived, gitignored)

Written by the same run, out of the same `divisions` theme the city outline comes from — the
`division` points inside the outline rather than the `division_area` polygon around it, so this costs
one more read of a file already being read and no new source. `{ name, lat, lng }` a line.

Three subtypes are read together, because the tier is about how the sources nest and not about how
well known the name is: a **macrohood** is Brooklyn or the Mission, a **neighborhood** is Park Slope
or Noe Valley, and a **microhood** is Williamsburg, Harlem and Times Square — leave the last out and
the city loses the names most likely to be typed. Two filters run: a name reading `Community Board 5`
or `Community District 17` is an administrative unit nobody walks to, and a name filed twice within
**2 km** is one district written down twice (Herald Square, Union Square, Hayes Valley and Fresh
Meadows are the four; the next-nearest pair sharing a name is Chelsea against Chelsea, ten kilometers
apart, and both of those are real). That leaves **368** in New York and **94** in San Francisco.

The join is against `public/addresses/<city>.bin.gz` **as it shipped**, read back and decoded rather
than re-fetched from the city, so a place joins to the spelling the client will look up or it does
not join at all. Overture writes a US address as one line with the house number first ("178
Broadway", "168-27 Baisley Blvd", "305 W 39th St Ste 210"), so the split is that first run of digits
and the rest, less any unit inside the building. Both sides then go through one `normalizeStreet`,
which is what makes the fold safe — a rule that is wrong is wrong symmetrically and cannot invent a
match. It folds case, drops `.,'` (San Francisco files `OFARRELL ST`, New York `O'BRIEN AVE`), strips
ordinal suffixes (`W 39th St` → `W 39 ST`), strips the leading zeros San Francisco pads with (`03 ST`
→ `3 ST`), and contracts the long forms one file writes out and the other abbreviates (`AVENUE`→`AVE`,
`WEST`→`W`, `SAINT`→`ST`). On top of that sits a short table of names the two files genuinely
disagree about, each checked against the published street list rather than guessed: `Grand Concourse`
is filed `GRAND CONC`, `Beach Channel Dr` is `BCH CHANNEL DR`, `MacDougal St` is `MAC DOUGAL ST`,
`Crossbay Blvd` is `CROSS BAY BLVD`, `Fashion Ave` was never adopted and is `7 AVE`; San Francisco
splits `BAY SHORE BLVD`, files `LA PLAYA` and `SOUTH PARK` with no type at all, and keeps `THE
EMBARCADERO`'s article. Queens files a house as `126-10` and Overture writes it either way, so every
hyphenated number is registered a second time as the digits run together — in its own map, so a
street with both a 126-10 and a 12610 still answers "12610" with the house of that number.

**New York does not qualify its street names**, so its five Court Streets are one street to look a
house number up in and a place in Staten Island can match a house on the Queens street of that name.
The place's own coordinates settle it: the nearest house of that number wins, and a match more than
`MAX_JOIN_METERS` (1,000 m) away is thrown back. There is no gap in the distances to cut at — 96% of
matches are within 100 m and the rest tails off — so the number is not tuned to the data; it is the
distance past which a place and its own front door cannot be the same thing, left wide enough to keep
a hospital or a campus whose point is a centroid and whose address is a gate. It throws back 3,839
New York matches and 396 San Francisco ones, the worst of them 50 km out.

What comes out, on release `2026-09-23.1`:

| | in the city | kept | joined | | coordinates only |
| --- | --- | --- | --- | --- | --- |
| New York | 464,742 | 362,262 | 304,129 | **84.0%** | 58,133 |
| San Francisco | 73,145 | 61,530 | 53,577 | **87.1%** | 7,953 |

The unjoined are not a failure to fix: parks, beaches and landmarks have no street address and never
will — Golden Gate Park and the Ferry Building come through with no address line at all — which is
why every row keeps its coordinates whether it joined or not.

The whole S3 read is cached under `.cache/` keyed by the query itself, so a changed release, box or
outline lands on a different entry rather than reusing the old one, and `REFRESH=1` goes back to the
network regardless. A re-run off the cache is two seconds.

**License.** Overture places is **CDLA-Permissive-2.0**, with **Apache-2.0** on the rows Foursquare
sourced and **CC0-1.0** on those from AllThePlaces. There is no OpenStreetMap in the places theme, so
none of this is ODbL and none of it may be merged into an artifact that is. CDLA-Permissive-2.0 asks
one thing (§2.1): that the text of the agreement travel with the data. No share-alike, and no
attribution string is compelled. That text ships as `public/licenses/CDLA-Permissive-2.0.txt`, and
Foursquare's NOTICE — which Apache-2.0 asks be preserved in full — as
`public/licenses/foursquare-places-NOTICE.txt`; the About dialog links both.

### `public/search/<city>.bin.gz` — the offline search index, magic `SRCH` (v2, derived, **committed**)

One index over every name in a city, so the search box answers with no network. `bun run
update-search-index` (`scripts/search-index.ts`) reads every name the app already ships — all of it
on disk, so this is seconds rather than a download — and writes a sorted token dictionary, a posting
list per token and a table of names and coordinates:

| source | what it contributes |
| --- | --- |
| `data/places/<city>.jsonl` | the Overture places, 362,262 in New York and 61,530 in San Francisco |
| `public/addresses/<city>.bin.gz` | a **street** per ADDR `(name, place)` pair, carrying its ordinal |
| `public/routing/<city>.bin` | the street names ADDR has none: 2,551 alleys, footbridges and park paths in New York, 701 in San Francisco |
| `public/subway/<city>.bin` | the stations, merged per complex as the overlay merges them, with the routes they serve |
| `public/landmarks`, `public/art`, `public/legacy`, `public/dining` | the curated points — designated landmarks, public art, fifty-year-old businesses, outdoor dining |
| `data/places/<city>-neighborhoods.jsonl` | the parts of the city a reader names instead of a door: 368 in New York, 94 in San Francisco |

It also reads New York's **borough boundaries** (Socrata `gthc-hcne`, the same rows the land mask is
built from, through `scripts/land.ts`) to name the borough of the 53,507 places that never joined an
address, and of every curated point: a park has no front door, and nothing in the Overture row says
which borough it is in. Each **part** of a borough's outline is asked on its own, because the file
draws the Manhattan line along Brooklyn's old shoreline and the piers built past it — Brooklyn Bridge
Park, the North Williamsburg waterfront — are small parts of Manhattan. What tells them from Randall's
Island and Marble Hill, which are Manhattan and stay it, is that they hold **none of their borough's
addresses**: a place on such a part takes the borough of the nearest address within **300 m** (the
farthest any of those parts with a document on it reaches from one is 275 m), and keeps the outline's
borough where no address is that near, as on Liberty Island. Nearest-address alone would not do: the
Bronx's houses are nearer the north shore of Randall's Island than its own are. The format is frozen in `src/search/search-format.ts`, which the builder and
`src/search/search-query.ts` share: they must tokenize identically, or a name is indexed one way and
searched the other.

Every one of those is under `public/`, which is where the tile build puts them and where the client
fetches them, so this runs **after** `bun run build-tiles`; a missing graph fails rather than quietly
dropping three thousand street names. The curated sets are read there rather than from the `data/`
originals they are copied from **because those originals are Git LFS**, and a job that wants a search
index should not have to spend the account's LFS bandwidth on bytes the site already serves — which
is exactly what the monthly job below does instead. The bytes are identical either way.

A curated set that is not on disk is only allowed to be missing when the **city does not have one**:
`src/cities.ts` says which layers a city offers, San Francisco offers no commercial layer and files no
outdoor-dining table, and that is the one absence read as an absence. A city that offers the layer and
has no file stops the run. Before, any unreadable set was silently taken as a set the city lacked,
which is a failure mode that ships — the index still builds, still gzips and still commits, two
thousand documents short.

**One place is one document.** An Overture row and a curated point that share every word of their
names within **150 m** are the same station, landmark or old shop, and the curated one is what stays
— it carries the better tier and the city's own spelling — while inheriting the doorway, borough and
category the Overture row knew and it did not, and the **higher of the two tiers**, since each source
vouches for what it knows: the bank named Bay Ridge stands in the neighborhood of that name, and the
plaza called Nolan Park is a park. A **neighborhood** takes the borough and the tier and nothing else:
a district is not a bank and has no front door, whatever the shop on its corner has. Dining points
sit the other side of the rule: a dining row is the same restaurant with no category and no address,
so Overture's copy wins. Only across sources; two Overture rows of one name a block apart are two
branches of a chain at least as often as they are one shop written down twice. 1,877 documents are
dropped this way in New York and 252 in San Francisco, and every pair is logged.

**Addresses are not in it, and that is why it is small.** Tokenizing New York's 967,230 addresses
would put `street` and `avenue` into a million documents each, and every way of coping with a posting
list that size — stop words, caps, tiered lists — degrades exactly the queries addresses exist to
answer. Instead a **street is one document** (9,387 in New York, 2,070 in San Francisco, one per ADDR
`(name, place)` pair) carrying its ADDR ordinal, and a house number is resolved after the match by
decoding that one street's run, the way `src/search/addresses.ts` reads it. With addresses out,
**no posting list exceeds 13,872 entries** (`inc`, New York) and **no two-character prefix expands
past 31,678 postings** (`st`, over 1,133 dictionary tokens) — measured, not estimated, and the reason
nothing in the query path needs a cap.

| | New York | Bay Area |
| --- | --- | --- |
| documents | 325,838 | 59,618 |
| — places | 310,472 | 49,268 |
| — streets | 11,938 | 7,966 |
| — landmarks, art, stations, legacy | 1,458 / 1,088 / 464 / 50 | 458 / 1,329 / 231 / 271 |
| — neighborhoods | 368 | 95 |
| distinct tokens | 101,221 | 32,025 |
| postings | 1,050,380 | 187,006 |
| largest posting list | `inc` 13,872 | `san` 2,954 |
| heaviest 2-char prefix | `st` 31,678 | `st` 8,689 |
| raw | 12.94 MB | 2.40 MB |
| **gzipped** | **7.62 MB** | **1.39 MB** |

| offset | type | field |
| --- | --- | --- |
| 0 | u8[4] | magic `SRCH` |
| 4 | u8 | format version = 2 |
| 5 | varint | category blob bytes |
| .. | UTF-8 | the Overture category slugs, `"\n"`-joined, ascending |
| .. | varint | document count |

Then that many documents, in **Hilbert order** over their quantized coordinates:

| field | written as |
| --- | --- |
| name | varint length, then UTF-8, original case and punctuation |
| kindFlags | u8: kind in the low four bits, `hasStreet` 0x10, `hasNumber` 0x20 |
| tokenInfo | u8 token count capped at 15, then u8 ADDR place index **plus one**, 0 for none |
| prominence | u8 |
| category | varint, index into the blob **plus one**; 0 where the document has none — the Overture slug for a place, the routes for a station |
| latitude, longitude | zigzag varint deltas from the previous document, units of 1e-5° |
| streetIndex | varint, only when `hasStreet` |
| number | varint `major * 2 + hasExtra`, then `minor * 32 + suffix`, only when `hasNumber` — exactly as ADDR packs one |

Then the dictionary: a `tokenCount`, the byte length of the token entries (which is what locates the
postings behind them), a `restartCount`, and a fixed-width restart table of `u32 LE × 2` per block of
sixteen tokens — where the block's first entry is, and where its first posting list is. Then the
tokens themselves, **sorted bytewise and front-coded**, each an `lcp` with its predecessor (zero at a
block start, so a block decodes alone), a tail length, the tail, a posting count and the posting
list's byte length. Then the posting lists, concatenated in dictionary order, each ascending
**delta varints** with the first document id absolute.

A query token is found by binary searching the block-first tokens — stored whole, at lcp 0 —
comparing raw bytes with **no decoding**, and only the ≤ 16 entries of the block it lands in are
expanded. A prefix match is then a contiguous **run** of the dictionary, so prefix search costs an
exact search plus the run. New York's 101,221 tokens are 6,327 restarts, 50 KB of table.

There are **no positions, no fields and no per-posting payload**, which is what keeps a posting at
about 1.8 bytes. Match quality is a property of *which* dictionary token matched — exact, a prefix,
later an edit away — and that is known on the dictionary side before a posting is read; how much of
the name the query covered needs only the token count, which rides in the document table.

The document order is a **Hilbert curve** purely so the coordinate deltas are small: adjacent
documents are meters apart, so the pair costs about four bytes instead of eight. Nothing at query
time depends on the order. It shows in the compression — the document region gzips to ×0.53 while
the posting lists, already dense, only reach ×0.92.

A place is filed under the **borough its own doorway is in**: `data/places/<city>.jsonl` records the
street *name* a place joined to, and New York has five Court Streets, so the builder asks which of
them carries that house number nearest the place. The name recorded is the **matched house's own**,
in the address file's spelling, not the first spelling met under the folded key: the Bronx files an
`S ST` and Manhattan a `SOUTH ST`, both fold to `S ST`, and a name taken from the key filed the South
Street Seaport under the Bronx (`N ST`/`NORTH ST` and `E RD`/`EAST RD` are the other two). 256,461
New York places and 42,781 San Francisco ones come out with a street ordinal and a number, which is
what lets a result be labeled "7 Carmine St, Manhattan" without decoding a street run. A place that
never joined takes its borough from the boundaries, as above; one outside every boundary, and every
unjoined Bay Area place, has **none**, and its `placeIndex` nibble is 0.

A street is indexed under **both its spellings plus its ordinal words**: `5 AVE` as the file writes
it, `5th Avenue` as the client shows it, and `fifth` from a baked table that spells a number up to
999 as the words it would be typed as ("two hundred seventy first" for New York's West 271st). Prefix
matching already makes "st" find "street", so nothing needs an abbreviation table in that direction.
Those extra spellings are indexed but not counted as words of the name — the token-count nibble holds
the DISPLAY name's word count — or the coverage term would dock a street for being findable.

`prominence` is baked so that tuning the ranking is a rebuild rather than a redesign: transit 240,
parks and plazas 235, museums and attractions 220, theaters and playgrounds 195, designated landmarks
210, legacy businesses 180, streets and civic buildings 170, public art, neighborhoods and curbside
transit stops 150, food and retail 120, generic services 80, and the `professional_service` /
contractor / LLC tier 40. A place's tier is matched off its Overture slug; a curated point takes its set's. Two rules
read more than the slug: an open space carrying a **house number** is a storefront named after the
park rather than the park, and drops to 80; and a station named after the corner it stands on —
"Judah St & 40th Ave", 182 of San Francisco's 217 Muni stops as the index was last built — is a curb
with a sign on it and takes
the stop tier. The tiers are judgment, not measurement; the golden-query file that settles them is
not written yet.

One thing at query time overrides a tier. A **street or a neighborhood whose whole name was typed
and nothing else** is scored at the top of the scale and on the flatter distance curve a house number
pays, because both are names that cover ground and are filed at a single averaged point: "Court St"
is Court Street rather than the courthouse, the post office and the station named after it, and
"Williamsburg" is the neighborhood rather than the Montessori school in it. Three things have to
hold for that, each ruling out a name the same words also reach — every word of the query lands on a
distinct word of the name with none of the name left over (not Court Street Bagels), the query starts
where the name starts (not Stable Court), and nothing but the word still being typed is an unfinished
prefix (5th Avenue, not 57th). `src/search/search-query.ts` holds it.

#### Keeping them current — the monthly commit

`.github/workflows/search-data.yml` runs the three builders in order — `bun run update-addresses`,
`bun run update-places`, `bun run update-search-index` — on the 5th of the month at 17:00 UTC, and
pushes `public/addresses/` and `public/search/` to `main` as one ordinary commit, the way the daily
job (`daily.yml`) pushes its own. `build.yml`'s push trigger ignores both paths, so that commit fires no
lint+test run, and the push is never forced: a rejected one re-reads `main`, re-stages the same four
files on the new tip and commits again. `data/places/` is not in it — that file is the intermediate
the index is built from, gitignored and re-read rather than stored.
No run follows that commit, so the job runs `bun test src/search` on the new files before making it.

Monthly rather than daily, and what sets the cadence is **git history, not build time**. Overture has
published monthly since October 2023, mid-to-late in the month, and the two cities' address files
move slower still, so a daily run would rebuild identical rows twenty-nine days in thirty. Sheds can
afford that because its artifacts are uncompressed and a day's changes delta to a couple of
kilobytes; these four files are `.gz`, so one changed address rewrites the deflate stream from that
point on, git deltas nothing against the previous copy, and a refresh writes ~12 MB that never leaves
history. Monthly that is ~140 MB a year, against ~4.3 GB a year daily. It is also why the
nothing-to-commit path matters more here than it does there: all three builders sort before they
write, so a month in which no source moved produces identical bytes and commits nothing at all.

**The job reads the newest Overture release rather than the pinned one.** The pin in
`scripts/places.ts` stays where it is and still governs a local rebuild, which is what keeps one
reproducible and comparable against the counts above; the job overrides it with an `OVERTURE_RELEASE`
environment variable, having asked the public bucket what it holds and taken the newest. It has to:
Overture keeps only its last two releases in that bucket (60 days, for GDPR erasure), so a job on a
fixed pin would find no parquet at all two months after the pin was set, and stop refreshing the data
it exists to refresh. **The release it read goes in the commit message it writes** — "refresh the
search artifacts from Overture 2026-08-19.0" — so any artifact on `main` can be traced back to what
produced it, which is what the pin used to provide. Bumping the pin is still worth doing when the
counts above are re-measured; nothing breaks while it sits still.

Two things the job needs that a checkout does not hand it, and it takes both off the **deployed
site**: the routing graph (48 MB) and the curated point sets (~380 KB), exactly as `update-sheds`
takes the graph. That is what keeps it clear of Git LFS, which it must never touch — the `data/`
originals of those point sets are LFS objects, and the account has 10 GiB of LFS bandwidth a month
across everything. Reading what the site serves is also the more honest source: those are the bytes
the client has. Nothing under `.cache/` is restored between runs — those entries never expire, and
keeping them would pin every later month to the copy the first run downloaded.

### `public/streets/{x}/{y}.bin` — the chunks (derived, gitignored)

The segments touching one z12 tile. A segment goes into every z12 tile its bounding box
touches; segments are short, so the few tiles it lands in beyond the ones it truly crosses
cost nothing and cannot leave a gap at a seam. Each chunk's origin is its own tile's
north-west corner, which keeps the first delta of every segment small.

When a city carries a PATH layer, the chunks pass appends the OSM path segments to the
same chunks, back to back with the streets. A path is a single centerline, so it lands with
**half-offset 0** and its own sampled cover — the client draws an offset-0 segment as the one
line it is, so no client change is needed and park paths appear as cover-colored lines.

Header, 40 bytes:

| offset | type | field |
| --- | --- | --- |
| 0 | u8[4] | magic `STCK` |
| 4 | u16 | format version |
| 6 | u16 | header bytes |
| 8 | u32 | segment count |
| 12 | u32 | byte offset of the stranded bitmap |
| 16 | f64 | origin longitude, degrees |
| 24 | f64 | origin latitude, degrees |
| 32 | f64 | coordinate scale, degrees per quantized unit |

Then `segment count` segments, back to back, each:

- `u16` vertex count, at least 2
- `u8` half-offset to a sidewalk, in **decimeters** (0 = a path or a boardwalk, drawn as a
  single line on its centerline). The client has no access to the records, so the offset it
  draws the two lines either side of travels with the geometry.
- `vertex count` (longitude, latitude) pairs, zigzag LEB128 varint deltas as above
- `2 · vertex count` density bytes, left sidewalk then right, so each line is stroked as a
  gradient rather than one flat color

Then `ceil(segment count / 8)` bitmap bytes, one bit per segment in the same order, LSB first: set
when the segment is an OSM path whose whole component the graph pass dropped as an unanchored island.
The overlay skips those, since a green line is an offer to walk somewhere the router can in fact
take you. The bits live in their own trailing region rather than in each segment's header so that
the two passes over a chunk — the chunks pass before the graph, and the second one after
it — differ only there, leaving `public/commercial/{x}/{y}.bin` keyed on the segment index aligned.

Decoded by `components/street-score-layer.svelte`, which applies the offset in *pixels*.

### `public/casters/{x}/{y}.bin` — the shadow casters, magic `CSTR` (v3, derived, gitignored)

The footprints, crowns and trunks that touch one **z15** tile, so the client can generate their
shadows itself past where the baked pyramid stops — the pyramid's z15 level alone is two thirds of
its bytes, and geometry the client sweeps costs a fraction of that. The caster-chunks pass writes
them from the same `data/buildings/<id>.bin` and `data/canopy/<id>.bin` that the shade pass
rasterizes, dropping exactly what that drops: a footprint with no roof height, and a crown carrying
the canopy file's **0 unknown-height sentinel** (496,604 of 1,076,146 crowns survive), plus the
census trunks of `data/trees/<id>.bin`. A city with only some of the three sources chunks the ones
it has. `src/tiles/casters.ts` decodes and caches them and `src/tiles/sweep.ts` sweeps them; the
shade layer reads the pyramid below z15 and the sweep at and above it.

A caster goes into every z15 tile it reaches, so it lands where it **stands**, not where its shadow
falls. A shadow reaches up to `maxShadowMeters` (500 m, ~0.54 of a 927 m chunk) into a view from
outside it, so the client gathers a halo of chunks around its viewport; `manifest.json` carries that
radius, the chunk zoom, the coordinate scale and the list of chunks that exist — the last so a
halo's worth of empty tiles is not a stampede of 404s.

**A caster is clipped to the chunk it ships in**, to the tile's exact rectangle, so a canopy blob
spanning fifty tiles costs its own area once instead of fifty whole copies — one 100,431-vertex
crown alone spans 48 chunks, and shipping it whole into each cost 9.2 MiB of the artifact against
the 197 KiB its pieces cost. That is lossless for both things the client does with a caster: a
Minkowski sweep distributes over a union, so sweeping the pieces and unioning is the shadow of the
whole, and the pieces union back to the whole footprint for the base punch-out. The clip is
Weiler-Atherton rather than Sutherland-Hodgman, which would join a ring that leaves the chunk and
comes back with a zero-area bridge along the seam — invisible to a fill, but the sweep would drag
it into a shadow that is not there. Winding is preserved through the clip, and a caster that never
leaves its chunk is passed through untouched, so the common case is byte-for-byte what it was.

Header, 44 bytes:

| offset | type | field |
| --- | --- | --- |
| 0 | u8[4] | magic `CSTR` |
| 4 | u16 | format version |
| 6 | u16 | header bytes |
| 8 | u32 | building record count |
| 12 | u32 | crown record count |
| 16 | f64 | origin longitude, degrees (the tile's north-west corner, and the chunk's own west clip edge) |
| 24 | f64 | origin latitude, degrees (also its north clip edge) |
| 32 | f64 | coordinate scale, degrees per quantized unit (1e-6, ~0.1 m — the grid both sources are stored on) |
| 40 | u32 | trunk count |

Then the `building record count` buildings, each:

- `varint` height, **decimeters** — a roof height
- `varint` ring count, the outer ring first
- per ring, a `varint` vertex count and that many (longitude, latitude) pairs as zigzag LEB128
  varint deltas. The delta chain runs on **across a record's rings**, so an inner ring starts from
  the outer ring's last vertex rather than from the chunk origin again.

Then the `crown record count` crowns. A crown ships as its **slices** — the nested rings
`crates/tiler/src/crown.rs` cuts it into, one per band of its height — so v3 gives it a level of
nesting a building does not have:

- `varint` height, **decimeters** — the measured crown height
- `varint` slice count (4 today, `CROWN_SEGMENTS`), outermost first
- per slice, a `varint` ring count and that many rings, each a `varint` vertex count and its zigzag
  deltas, on the same chain, which runs across the whole record

A slice can hold **several** rings or none: eroding a blob splits it long before it vanishes, and the
chunk clip splits it again. Which slice a ring is in is what says how far down the shadow it is swept,
which is why a crown stays ONE record where a building splits into one per clipped piece — a record is
what carries the slice structure. Slice 0 is the outline and slice `j` is that outline inset by
`j / 4` of the crown radius; `src/tiles/casters.ts` decodes them into a per-ring `levels` array and
`src/tiles/sweep.ts` sweeps slice `j` between the two heights, straddling the crown's widest section,
where the crown draws in to that radius.

Then the `trunk count` trunks, each four varints — a zigzag (longitude, latitude) step from the
previous trunk on the same quantized grid, a **radius in centimeters** and a **height in
decimeters**. Their delta chain is its own, starting at the chunk origin, and runs in the chunk's
row-major order rather than the city's, which is what keeps the steps short; a trunk is a point, so
nothing here is clipped and there is no ring count to carry. That is 5.0 bytes a trunk.

A record is one clipped **piece**, not one caster: clipping a ring to the chunk can leave several
disjoint pieces (a U reaching in, out and in again), which one record's ring list — an outer ring
and its holes — cannot express, so each piece ships as its own record at the same height. The
client already unions the shadows and the bases of two overlapping casters, and the pieces union to
the whole, so nothing has to know they were once one polygon. NYC ships 1.42 M records for 1.36 M
casters. The one shape with nowhere to put a hole is a footprint that both splits and has inner
rings, since nothing in the format says which piece a hole belongs to; it ships whole into that
chunk, as everything did before, which is still exact because the pieces it duplicates are subsets
of it. That happens 37 times in the city.

Which section a record came from is what it casts by, exactly as in the shade pass: a footprint is
**swept** (its ring together with its translate, since a wall joins the roof to the ground) and a
crown is swept **slice by slice**, each between two airborne cross-sections of itself — there is still
no wall under it, but a crown spans `0.4h..h` and its shadow is the union over that range, which at a
5° sun is a smear tens of meters long. A **trunk** is swept like a footprint, and
swept **opaquely, with the buildings rather than with the crowns**: the crown layer is thinned by the
season's tau (`src/shade/phenology.ts`), where wood blocks the sun in February as well as in July.
Its swept circle is a capsule, drawn as the quad without the two round caps — the median trunk is
0.34 m across against a 0.91 m z17 pixel, so the caps are a hundredth of a pixel — and the quad is
floored at one device pixel of width, since a sliver thinner than the sample grid dashes or drops out
of the rasterizer instead of reading as the faint line it is.

A trunk's **diameter** is the dbh its crown was grown from, recovered by inverting the
`CROWN_ALLOMETRY` of `scripts/tree-data-fetch.ts` (`dbh_cm = exp(exp((ln(2r) + 0.742) / 2.414)) - 1`,
exact, since the crown byte is a monotone function of dbh alone) and clamped to the same 1..60 inch
range the forward pass clamps to — which is also what stops an OSM tree, whose crown byte came from a
*recorded* crown diameter and never from a dbh, from inverting into a meter-thick trunk. A tree whose
dbh was missing carries the imputed median (crown byte 39, 7.07% of the city), so its trunk is the
median trunk.

A trunk's **height is the crown base of the canopy polygon it stands under**, `CROWN_BASE_FRACTION`
(0.4) of that polygon's measured height — the very height the crown's own shadow is cast from, so the
trunk's shadow runs from the tree to the crown shadow with nothing between. It is found by a
point-in-polygon join against the crowns bucketed into the trunk's own z15 tile. A census tree under
no measured crown is **dropped**: with no crown shadow overhead there is nothing to join, and the
sliver would be shade the model never casts. NYC ships **582,719 of 925,338** census trees (63.0%),
at a median 0.17 m of radius and 4.8 m of height.

A footprint also ships its **inner rings**, because the display path punches a building's base back
out of the shade and without them a courtyard would punch as though it were roof; they cost 21k
vertices across the city. A crown ships its outer ring alone — it is never punched, the shade pass
translates its outer ring alone, and the canopy's inner rings are a staircase of LiDAR gaps that
would be a quarter of everything here. Trunks exist only where the **census** does, and the baked
pyramid below z15 has none at all, so they appear at the z15 handoff — where a trunk is a tenth of a
pixel wide and the two halves still agree to within 0.3/255 of mean alpha.

**A crown's outline is simplified before it ships, by Douglas-Peucker at 0.6 m; a footprint's is
not.** The canopy is traced from a 1-foot LiDAR raster, so a crown's ring is a staircase of ~0.3 m
steps, and those rings were 25.6 M of the 34.2 M vertices shipped. Nothing this feeds can resolve
them: the vector path stops at **z17**, where a pixel is 0.91 m. The tolerance is measured in
**meters**, on a local projection — a degree is 24 % looser east-west than north-south at this
latitude — and it is a true bound, distance to the segment rather than to its infinite line, so the
outline moves by at most 0.6 m, **two thirds of a z17 pixel** (the worst deviation anywhere in the
city measures 0.5999999 m; the codec's own quantization already costs 0.05 m). Sweeping the
tolerance over the city removes 5.7 % of the crown vertices at 0.30 m, 34 % at 0.45 m, **52 % at
0.60 m** and 70 % at 1.00 m: the cliff between 0.30 and 0.45 is the staircase's own step going all
at once, and past 0.60 m the return flattens while the error crosses a whole pixel (1.00 m is also
where four rings first simplify into self-intersection). Footprints are left alone — they average
9.6 vertices, so there is nothing to win, and they carry the base punch-out, which must stay exact.

This is a **display-only** simplification: `data/canopy/<id>.bin` is untouched, and the routing
field and the baked pyramid go on reading the exact rings. It runs **before the bucketing and the
clip**, on whole polygons, because two chunks that simplified their own side of a shared seam
afterwards could leave a gap or an overlap along it; simplifying first leaves every seam decided by
the exact tile rectangle, exactly as the clip alone decided it before.

NYC comes out at **1121 chunks, 53.4 MiB (46.0 MiB gzipped)**, a chunk running 52 KiB raw /
44 KiB gzipped at the median and 92 / 79 KiB at the p95, of which the trunks are 2.8 MiB raw
(2.5 gzipped) — **+5.5 % on the artifact**. The simplification runs in the same time as unsimplified
— the recursion costs about what the vertices it drops cost to encode. 34.0 M source vertices ship as
21.0 M, of which 12.5 M are crowns. The clip is what took the 34.2 M unsimplified from 47.1 M
copies, the 0.5 % over the source being the seam vertices it adds where a caster crosses.

Where that lands: a screenful of z15 tiles costs ~19 ms a tile over midtown and **65 ms over
Prospect Park**, down from 73, and a Prospect Park viewport with its halo fetches 3.35 MiB against
4.75. Deeper in it is a fraction of that (~5-6 ms at z17), because a tile that small is reached by
few casters. See `src/tiles/sweep.ts`. **The level of detail used to be deliberately the client's**
— it is the half that knows its zoom and its frame budget, and detail dropped in the bake cannot be
recovered there — but the staircase is not detail at any zoom the client can ask for, so what that
bought was a payload and a path-building cost no viewport could ever use. LOD past this is still
the client's to take.

### `public/tiles/elevation/<city>/{z}/{x}/{y}.webp` — the terrain overlay (derived, gitignored)

The city's ground as three **data channels**, baked by the elevation pass from the DEM mosaic.
z9-z16; a tile with no ground under it is not written and the client reads the 404 as transparent.

The DEM is several hundred one-meter GeoTIFFs on a projected grid, and a city may need **more than
one survey**: the Bay Area's two halves were flown years apart by different programs, on grids that
share no origin.

| mosaic | campaign | tiles | cached | product | grid |
| --- | --- | ---: | ---: | --- | --- |
| San Francisco | `CA_SanFrancisco_1_B23` (NASA WERK) | 651 | 1.77 GB | five-band float32 COG — DTM, DSM, canopy height, slope, aspect | NAD83(2011) / San Francisco CS13, `sf-cs13` |
| East Bay | `CA_AlamedaCounty_2021_B21` (USGS 3DEP) | 9 | 1.57 GB | single-band bare-earth DTM | UTM zone 10N, `utm10n` |

Both are public domain and keyless, and neither is ever shipped — they are cached, sampled, and then
not needed again. San Francisco's is enumerated from a STAC collection. The East Bay's is fetched
**through `scripts/lidar.ts`**, which already stages exactly these nine tiles for the roof-height
pass, off the project's own `0_file_download_links.txt` — a plain list with no API in front of it —
and names its cache entries after the campaign and the square. Sharing that fetch is not tidiness:
the tiles are 1.57 GB, and two functions asking for the same nine files under two names would
download the county twice and keep both copies. They come off **`prd-tnm.s3.amazonaws.com`**, the
bucket USGS stages to; the same files on `rockyweb.usgs.gov` come at under a megabyte a second.

A 3DEP project stages **whole 10 km squares**, and this one stages nothing for the bay-dominated
blocks off Bay Farm Island — quite correctly, since they are water. So what `scripts/elevation.ts`
checks before it uses the answer is not that the grid is complete but that **no square holding a
street is missing from it**: every vertex of the region's land is projected onto the same UTM grid,
and the eight squares they land in all have to be staged. The region's own box would be the wrong
test — its south-west corner is open bay, twelve kilometers off Bay Farm — and a square with no tile
reads downstream as flat ground rather than as absent ground, which is why it is checked at all.

Where the two mosaics overlap — the bay is flown from both sides — **the plan's order settles it**,
and San Francisco leads, because its own five-band product is what this city was measured against.
Its band 2 is also the only canopy-height source here; the East Bay's DTM has no such band, which is
why the tree-shade pyramid does not travel with the elevation.

`crates/tiler/src/dem.rs` reads a set of such tiles as one surface and resamples it into a regular
longitude/latitude field, which is what the pyramid and the graph's relief bake each read rather than
the mosaic itself. Within one resample every tile is decoded exactly once — the cells are visited
grouped by tile, and visiting them in grid order instead re-decodes every tile on every row, which
measured 37,204 decodes of 651 tiles against 616. Two readers want it, though, and neither field is
written down: the elevation pass at z14 and the graph pass at z15, over different grids and different
bounds. So a build resamples it twice, once, or not at all — a city's mosaics are opened only for the
readers that are actually going to run, and the graph's relief column is cached, so a build whose
terrain and graph are both current opens nothing. What the one process buys is the open: when both
do run, `build` indexes the 3.34 GB of tiles once and hands the same `Dem` to both.

Nothing in the tile is colored. **R** is the height across the city's own range, **G** the relief
shade divided by the most `hillshade` can return (1.15, which is what fits the brightening a lit
face gets into a byte without clipping it), **B** unused, and **alpha** the antialiased land mask.
`range.json` beside the pyramid carries `lowMeters` and `highMeters`; the 1.15 is a constant of
`hillshade` rather than of a city, so it is spelled on both sides rather than shipped per pyramid.
The client multiplies the shade back out and applies the tint in a shader: hypsometric — greens through tans to
browns — stretched over the city's own height range rather than an absolute scale, because what the
layer is for is showing which of *these* streets are the hills. The hillshade is lit from the
north-west, the direction a printed relief map lights from.

This pyramid is **lossless** WebP where the canopy one is lossy: a lossy encode keeps alpha exactly
but stores the two chroma planes at quarter resolution, measured 18-22 off, and here R and G are
data.

### `public/routing/{id}.bin` — the routing graph, magic `GRPH` (v13, derived, gitignored)

The graph pass contracts STRT into the graph the client routes on, then expands it into the edges a
walker actually uses. For a city carrying a PATH layer it first **conflates** the OSM pedestrian/park
network (`PATH`) into the CSCL edges (`conflate.rs`). Step 0 nodes **CSCL against itself**: the
contraction below nodes segments by their endpoints alone, which is all it takes wherever the city
splits both lines at their junction — and is not how the city draws an alley. An alley's mouth is a
T onto the *interior* of the street it opens off; measured, **3,795 alley ends stand on a street
centerline (p50 0.00 m) with no node of their own**, against 63 street ends and 108 path ends that
do the same, and the next-nearest alley end is 5 m away, so the 1 m tolerance is a coincidence test
and not a weld. Each such end cuts the street there and moves onto the cut (`csclTSplits`, 3,597).
Without it the alley lattice behind a block is a walkable island nothing on the street reaches:
**269 of 312 km of alley sat off the main component, and the graph had 2,002 components against
162** — the mouths then join the pavement through the ordinary corner fan, as any other CSCL T does.
Then the paths are deduped against CSCL, noded
among themselves, deduped a second time in a wider band (a *named* way that shares no node with any
other OSM way and parallels a CSCL segment of the same name is a re-mapping of that street, not a
walk beside it), welded at at-grade crossings, their dangling entrances snapped to the nearest
**walking line**, the CSCL splits applied, and finally any dangling end left within 8 m of another
node but more than 60 m from it through the network pulled onto it — so a greenway or step street
joins the routable network, and a second mapping of an alley does not sit on top of the first as a
dead-end spur. A last pass then nodes each component nothing anchors onto the routable line it is
already standing on, within 1 m and never across a bridge or tunnel deck, so the island drop below
judges only what is genuinely out of reach. The entrance snap's continuation guard is waived below 8 m: inside the street's own
right-of-way half-width there is nothing for it to guard against, and rejecting there costs a
whole-block detour. Conflated edges carry the OSM flag (byte-23 bit3), and the pass reports
`osmPathEdges`, `weldedVertices`, `entranceSnaps` (with `entranceSnapsCurb` and
`shortEntranceSnaps`, the shares that reached a sidewalk and that the waiver accepted),
`osmTSplits`, `csclTSplits`, `dedupedOrphanWays`, `mergedDanglingEnds`, `islandTouchCuts`,
`mergedNearNodes` and `droppedOsmIslands`. The sidewalk pass reports `sidewalkWays`, `osmSidewalkEdges`/`osmSidewalkKm`,
`derivedSidewalkKm`, `osmSideKm` (the street-side length OSM owns), `osmCoveredStreets`,
`streetlessSidewalkKm`, `seamCorners`, `seamLinks`, `curbCuts`, `suppressedCrossings` and the
repair's `seamRepairLinks`/`seamRepairMeters`/`seamRepairLongest`/`seamGaps`.

**The sidewalk network (a city's `sidewalks` source) goes through the same conflation but skips
three of its steps.** OSM's `footway=sidewalk`/`crossing`/`traffic_island` ways are noded among
themselves and against the paths — which is what makes a park entrance meet the pavement at the node
OSM already shares between them, rather than being re-invented — but they are exempt from the 6 m
dedup band, the orphan band and the weld. The dedup band was tuned to shed on-street bike lanes and
a narrow street's sidewalk sits at ~5.7 m, inside it; and welding a crossing onto the centerline it
crosses would shatter that street and hang the walk off a node in the roadbed, which is the defect
the whole swap exists to remove.

**The entrance snap targets pavement, never a centerline with sidewalks beside it.** Its candidates
are a street's sidewalk line on each side the gate found **pavement** on — the existence mask, not
the derived one, so a block OSM maps end to end still offers its near curb rather than leaving an
entrance to find nothing or reach across the roadway for the far one — or the street's own centerline
where that line *is* the walking surface: a boardwalk, a path, a step street, a street the existence
gate demoted. Snapping
to a sidewalked centerline was a live defect at Pearl and Water St: the walk turned 90° into the
middle of the roadway and back out to reach a plaza path, because the sidewalks are offset off that
centerline only *afterwards*, so the join was placed where nobody walks. A curb join still records
its split on the centerline — that is what cuts, and its corner node is where the walk arrives — and
`graph.rs` binds the OSM end to that corner instead of to a path node. The guard and its waiver stay
measured to the centerline, so moving the far end of the connector does not also change which
entrances are accepted. A way's own terminal endpoint is likewise no longer welded to a centerline
when it is the only way end there: nothing crosses where a way merely stops, so it is an entrance
too. Measured, mid-block joins that dead-end inside a roadway fell from **13,588 to 878** on OSM
paths, and the link edges those detours were drawn as from 22,942 to 6,143. The CSCL half of the same
defect — 1,863 nodes where a **CSCL** pathlike segment, a boardwalk or walkway CSCL digitizes as
meeting a road at its centerline, ends mid-roadway — is closed by the lone-path-end rule above, since
the snap only ever runs on OSM ways and could not reach it.

Steps 1–7 are the v1 contraction: vehicular-only segments (`nonped='V'`, flag
bit 0) are dropped; endpoints are noded by exact quantized equality then near-misses within 1 m are
union-found together; degree-2 shape joints are contracted where the two edges share a half-offset
byte, GRPH flags **and street name** (a name change mid-block is kept, so a sidewalk edge never
spans two names — reported as `nameBreakJoints`) **and their surviving sidewalk sides** (read
mirrored where the two halves are digitized in opposite directions, so a block with pavement to the
north only never contracts into one that has it to the south); polylines are pruned of collinear
vertices (endpoints kept). Then every street becomes the things a walker uses:

- At each node the incident street-ends are ordered by departure bearing; between consecutive ends
  sits a **corner node** on the gap bisector, one half-offset out (radius clamped to [1, 30] m).
- **Where OSM maps the sidewalk, OSM's way is the sidewalk edge.** `association.rs` matches every
  SWLK way against the CSCL street it flanks — 2 m to half-offset + 12 m off it, within 30° of its
  bearing, side by cross product — and cuts the way where that match changes, absorbing any stretch
  under 8 m into its longer neighbor so a corner wrap does not shed a sliver. Each stretch keeps its
  own geometry and takes from the street its **name**, its **N/S/E/W side label**, its **half-offset
  byte**, that side's **cover byte** and its **physicalid**: OSM way ids churn ~1.5–2%/yr and the shed
  artifact hangs off these keys, so identity comes from the association, not the way. It also
  measures which side of the way the roadway is on, since a mapper draws a way either way round, and
  writes that as the record's geometry-right flag — the shed placement reads it to know which of the
  two things flanking a pavement is the lot. A stretch with no street beside it (an esplanade, a
  bridge walk, the FDR walks: ~155 km) stays a **path edge** under its own OSM way id.
- **Per stretch, exclusivity**: the derived offset is cut back out of exactly the stretches OSM
  covers, and that subtraction is the only thing keeping the network from doubling. It is per stretch
  and not per side — a side is not all one thing, and no fraction of one is a threshold anywhere in
  this path: the street is cut at every change in the mask, so a side OSM maps the first 40 m of
  still carries a derived edge over the other 60. Each stretch OSM leaves alone becomes **one derived
  sidewalk edge** per side the existence gate found pavement on (the STRT bits above: usually both,
  one where the street is genuinely one-sided, and none where it demoted to a centerline path edge
  instead), with its **own baked geometry** — the centerline offset perpendicular to its side by the
  half-offset, with the two end vertices replaced by the corner nodes so it runs corner-to-corner with
  no overshoot into the intersection — carrying opposite N/S/E/W side labels, each its own side's
  cover byte. Its length is that offset polyline's geodesic sum.
- **The seam.** A corner is placed wherever the side beside it has pavement, however that pavement is
  drawn. Where OSM's own network already stands at one — its nearest unclaimed sidewalk node within
  12 m — the corner **is** that node, so the mapped pavement and the derived pavement meet at one
  point rather than a few meters apart with nothing between them (`seamCorners`). A corner the fan
  still had to invent reaches 20 m and **links** to the mapped network instead (`seamLinks`).
- **The curb cut**, which is what gives the seam a node to find. Both halves above bind a corner to
  a *node* of OSM's network, and where OSM draws a whole block as one unbroken way there is none:
  the alley mouths off 49 ST in Sunnyside stand 5 m from a single 299 m sidewalk edge whose nearest
  node is at the end of the block, so the walk went round it. So before the fans resolve, a corner
  **cuts** the OSM sidewalk way it stands beside, at its own projection (`curbCuts`, 21,134). A cut
  is only a node — nothing else downstream changes — and it is bounded by the seam's own two
  reaches rather than by numbers of its own: the corner must be inside the 12 m it would have to
  resolve onto the cut, and the way's own nearest node must be further than the 20 m the seam
  reaches, measured **along the pavement**, which is a lower bound on the walk the cut removes since
  every route onto that way enters through one of its ends. Two further guards keep a line that
  merely passes close from being welded to. The projection must fall inside the corner's own angular
  gap: pavement across a roadway lies beyond one of the two street-ends bounding that gap, never
  inside it, and 462 of the 21,388 corners in range were refused on exactly that. And neither the
  way nor anything at the node may be a bridge or tunnel deck. A node with one street-end is skipped
  outright — its single corner wraps the whole circle, so the gap test would have nothing to say.
  Measured, 21,150 of the 21,593 cuts (97.9%) landed on pavement carrying the name of one of the two
  streets bounding their own corner. Citywide the cut turns 20,929 seam links into seam corners, and
  the walk from an alley mouth to the pavement it faces falls from a median of 32 m (p90 307 m, 1,074
  mouths over 30 m) to a median of 0 m (p90 6 m, 13 mouths over 30 m); stranded alley falls from 6.0
  to 0.4 of 312.8 km and the graph from 162 components to 80.
- A node with total degree ≥ 3 and ≥ 2 street-ends emits one **crossing edge** per street, joining
  the two corners that flank it — no geometry, length the corner-to-corner great-circle distance,
  cover the mean of the crossed street's two side bytes, the crossed street's name. **OSM's crossings
  are the crossings where OSM maps them**: a synthesized crossing whose two termini a mapped crossing
  path already joins within 1.5× its own length is dropped (`suppressedCrossings`; the slack lets a
  crossing that chains through a traffic island count). Every corner pair OSM does *not* serve keeps
  its synthesized crossing, or the router would refuse the legal unmarked crossing and detour.
- Path surfaces (boardwalks, paths, step streets, non-vehicular decks) stay single **path edges** on
  their own geometry, tied into a corner fan by geometry-less **link edges**. One that merely *ends*
  at a street — the only path end at that node — binds straight to the corner in the gap it departs
  into, since CSCL digitizes a boardwalk as meeting the road at its centerline and the walk arrives at
  the curb, not in the roadbed.

Before that, a backstop leaves **one crossing per pair of nodes** whoever drew them
(`collapsedCrossings`): a mapped crossing beats a synthesized one, and between two of the same
provenance the shorter wins. Parallel edges are never the only path between their own two ends, so
collapsing them cannot disconnect anything. A final mop-up adds a crossing at any isolated deg-2
ring whose two sidewalk sides would otherwise be separate components (`mopupCrossings`). Then the
**seam repair**: the swap makes the v1 component count a ceiling rather than a target — joining
OSM's sidewalk network to the streets it flanks merges v1 components that only the mapped pavement
connected — so what is asserted is that no v1 component's image *split*. Where OSM owns a side but
its ways stop short of the block, the two halves stand apart with nothing between them; every such
gap is inside one v1 component, which is what makes it repairable without inventing connectivity,
and a link edge to the nearest peer within 60 m closes it (`seamRepairLinks`, `seamRepairMeters`,
`seamRepairLongest`). The residue OSM's patchiness leaves is counted (`seamGaps`) rather than
asserted away, and capped. Once every pass that places an edge has run, a second backstop drops each
edge that runs from a node back to itself (`selfLoopEdges`) — a way the 1 m node merge folded into
one node, an end an entrance snap bound to the node the other end already sat on, or a closed way
OSM drew — and compacts the geometry the dropped edges owned. Taking such an edge pays its length
and returns the walker to where they started, so no search can use it and dropping it cannot
disconnect anything either. Nodes are sorted by (component, latitude, longitude) and renumbered,
edges by (component, min node id).

Then the **whole-city invariants** (`invariants.rs`), run over the finished edges before the artifact
is written. Each is a pure function of a plain edge view, so each is unit-tested on a hand-built
network and then run once over the real city — the same shape as the existence gate's two guards, and
for the same reason: they are the failures a fixture cannot see, because they are about how the whole
network hangs together rather than about any one rule. Five carry a bound, and every bound sits in a
gap measured from both sides — the finished city on one, and a build of the same city with the fix
that closed the defect taken back out on the other:

| invariant | stats | city | bound | without its fix |
| --- | --- | --- | --- | --- |
| alley km off the main component | `alleyKm`, `alleyOffComponentKm` | 0.42 of 303.1 km (0.14%) | 1% | 87.1% unnoded, 2.0% uncut |
| alley mouth's walk to mapped pavement | `alleyMouthWalk*`, `alleyMouthsStranded` | p50 0 m, p90 37 m, 0 of 3,813 stranded | 10 m / 120 m / 10 | p50 108 m, p90 349 m, 94 stranded |
| one-sided streets carrying both sides | `phantomSidewalks`, `oneSidedKeys` | 25 of 14,962 | 200 | — |
| link edge lengths | `linkEdgesScored`, `linkP99M`, `linkLongestM` | p99 32 m, longest 56.8 m over 15,594 links | 50 m / `SEAM_REPAIR_METERS` | — |
| worst neighborhood's unpaved share | `pavementCell*` | p90 9.4% over 2,877 half-km cells | 30% | — |

Each bound is held over a population the build classifies for itself, so each would pass on the empty
set — stop the alley classifier matching and there is no stranded alley km to be over a ceiling. So
every population carries a floor of its own, checked first and reported as its own failure: 50 km of
alley (`MIN_ALLEY_KM`), 600 mouths, 2,500 one-sided keys, 500 scored cells and 2,500 link edges, each
roughly a sixth of what the city measures.

Two more are recorded and left unbounded, because each is dominated by a shape that is correct: the
crossings whose far end has nothing on it (`crossingsToNowhere`, 5,888 — mostly crossing stubs OSM
drew short), and the degree-2 derived-to-mapped hand-offs that turn past a right angle
(`seamHairpins`, 113 — about half of them cul-de-sacs wrapping round their own head). The whole pass
costs ~200 ms, against the 16.7 s of sequential topology it checks.

When the city hands over its ferries (`data/ferries/<id>.bin`, magic `FERR`, referenced by
convention — not the manifest), a final stage adds the ferry network **after** that walking
assertion and renumber, so neither is disturbed. Each FERR terminal snaps to the nearest walking
node within 250 m (a linear scan; a stop with none in range drops its segments,
`ferryStopsUnsnapped`); a segment whose two stops snap to one node is dropped, and segments snapping
to the same unordered node pair are deduped to the smaller raw time. Each survivor becomes a **ferry
edge** (`ferryEdges`) whose geometry, when the FERR leg carries a shape, runs node-a → the shape's
interior vertices → node-b (a straight leg carries no geometry). The edge's name is its FERR
primary-route name, and its two terminal stop names are recorded in the byte-60 endpoint side table
(below). Connectivity is then recomputed over **walking ∪ ferry** edges and the component labels
(and count) overwritten with that merge, so Staten Island and Governors Island join the main
component. Components are labeled by size descending (0 = largest). Every edge length is at least
its straight-line node distance (clamped up if not; `lengthClamped`). Everything little-endian.

Header, 64 fixed bytes then a **section directory**, 640 bytes in all:

| offset | type | field |
| --- | --- | --- |
| 0 | u8[4] | magic `GRPH` |
| 4 | u16 | format version = 12 |
| 6 | u16 | header bytes = 640 |
| 8 | u32 | node count N |
| 12 | u32 | edge count E |
| 16 | f64 | origin longitude, degrees |
| 24 | f64 | origin latitude, degrees |
| 32 | f64 | coordinate scale, degrees per quantized unit (1e-6) |
| 40 | u32 | component count |
| 44 | u32 | directory entries written (35) |
| 48 | u8[8] | the column **maxima** as bytes, in order: cover, landmark, art, commercial, direct canopy, industrial, historic, bridge |
| 56 | u16 | the greatest **relief byte-sum** (ascent + descent, 0–510) any edge carries |
| 58 | u8 | flags: bit0 **has tunnels** (any edge carries the tunnel bit) |
| 59 | u8[5] | reserved, zero |
| 64 | (u32 offset, u32 byteLength, u32 column tag)[48] | the **section directory**; entries 35–47 are zero |

The maxima are baked because both threads need them and neither can afford a pass over 640k edges to
recover eight bytes: a slider is grayed out by them, and the A* lower bound's clip floor is taken from
them. `maxRelief` is the only one read as a pair-sum rather than a column max, because the hill
penalty steers by the total grade.

Each directory entry names one section: its byte offset from the start of the file, its length, and
the **column tag** — FNV-1a 32 over the section's name as the table below spells it (`edgeCover`,
`geometry`, …). Sections run in directory order, **each starting on an 8-byte boundary** and
zero-padded to one, so a client can view any of them as a typed array in place — Float64 included. A
section is found by its POSITION in the directory, so without the tag two same-sized columns written
in the other order would each be read as the other and misprice every route in silence; the reader
checks the tag of every section it takes and refuses the file instead. An entry whose offset is 0 is
**absent** (and carries no tag), and the reader materializes the zero column of the expected count in
its place: that is how the next per-edge attribute lands with no version bump at all (the reserved
record bytes gave v10 and v11 the same room), and it is what lets the reader bounds-check every
section rather than recomputing offsets and hoping. There is room for 48 and no more — the 49th
entry's bytes are node 0's — so the writer stops the build rather than writing one. The writer
(`Layout` in `crates/tiler/src/graph.rs`) and the test fixture writer
(`src/routing/graph-bytes.fixture.ts`) both append through one helper that pads, tags and records the
entry, so the two cannot disagree about padding.

| # | section | element | count |
| --- | --- | --- | --- |
| 0 | node longitudes, quantized | i32 | N |
| 1 | node latitudes, quantized | i32 | N |
| 2 | node components | u16 | N |
| 3 | **node mid-roadway**: 1 where every WALKING edge on the node is a crossing — a traffic island, where a walker is part way through one crossing rather than at the start of another. Baked here rather than derived because it is a pass over the whole adjacency; the test fixtures keep `markMidRoadwayNodes` (`src/routing/graph-bytes.fixture.ts`) as the rule | u8 | N |
| 4 | CSR offsets — node n owns half-edges `[csr[n], csr[n+1])` | u32 | N+1 |
| 5 | adjacency — each entry an **edge id** (the neighbor is the edge's other endpoint, one indirection) | u32 | 2E |
| 6 | edge node a | u32 | E |
| 7 | edge node b | u32 | E |
| 8 | edge length, meters (≥ the straight-line node distance) | f32 | E |
| 9 | geometry offset within the blob; **0xFFFFFFFF = no geometry** (straight a→b) | u32 | E |
| 10 | geometry vertex count (0 when no geometry) | u16 | E |
| 11 | street name id into the name table (0xFFFF = unnamed) | u16 | E |
| 12 | **duration seconds**: a ferry's crossing-plus-wait, or a transit edge's walk or ride; 0 for every walking kind and for a board edge, whose wait is the timetable's to answer | u16 | E |
| 13 | kind and side: bits 0–2 kind (0 sidewalk, 1 crossing, 2 link, 3 path, 4 ferry, 5 access, 6 board, 7 ride — the last three are transit, below); bits 3–5 side (0 none, 1 N, 2 E, 3 S, 4 W) | u8 | E |
| 14 | flags: bit0 structure, bit1 steps, bit2 **geometry-right** (this sidewalk lies right of its stored geometry direction; clear = left), bit3 **OSM** (this edge came from the conflated OSM path network), bit4 **tunnel** (under a deck rather than on one: a tunnel street, a way OSM tags `tunnel`/`covered=yes`, or a sidewalk or crossing conflated to one). On an **access** edge, which carries none of the walking bits, the top three describe the door instead: bit5 **exit-only** (traversable from node a, the station, and not into it), bit6 **entry-only** (the reverse), bit7 **elevator** (a lift rather than a stair, which is also the only kind whose base seconds differ). A graph written before them reads 0, which is a two-way stair. On a **ride** edge, which carries none of either set, bit6 means **stay aboard**: this ride is the free one-way step from a stop's arrival node onto its boarding node. On an access edge bit1 means **transfer** (v13): one station's exit to another station's entry in the same complex, always with bit5 set | u8 | E |
| 15 | cover, 0–254, this edge's own single value; 0 for a ferry and every transit kind | u8 | E |
| 16 | landmark amenity, 0–254 (a discount attribute; 0 for a timed kind) | u8 | E |
| 17 | public-art amenity, 0–254 (a discount attribute; 0 for a timed kind) | u8 | E |
| 18 | highway/rail nuisance, 0–254 (a penalty attribute; 0 for a timed kind) | u8 | E |
| 19 | commercial frontage, 0–254 (a discount attribute; 0 for a timed kind) | u8 | E |
| 20 | direct canopy, 0–254 (the shelter factor's input; 0 for a timed kind) | u8 | E |
| 21 | **industrial frontage**, 0–254 (a penalty attribute; 0 for a timed kind and for an edge on a bridge or tunnel deck): the share of the edge's length running past industrial land, each side of the walk counted for half, so both sides reads twice one side. Baked from `INDL` by `crates/tiler/src/industrial.rs`; 0 across a city with no industrial source, which is what drops that city's slider | u8 | E |
| 22 | **historic district**, 0–254 (a discount attribute; 0 for a timed kind): the share of the edge's length falling inside a designated historic district, tested underfoot rather than probed sideways. Baked from `HDST` by `crates/tiler/src/historic.rs`; 0 across a city with no district source, which is what drops that city's slider | u8 | E |
| 23 | **bridge over water**, 0–254 (a discount attribute; 0 for a timed kind): the share of the edge's length that crosses open water on a bridge deck. An edge carrying the tunnel bit is not a deck and reads 0 outright; the rest are tested against the city's `LAND` mask, and this is the share NOT over land — which is what leaves a viaduct over a rail yard, and a tunnel nothing tagged, reading 0. Baked by `crates/tiler/src/bridge.rs` | u8 | E |
| 24 | **ascent**, 0-254: the height this edge CLIMBS walking it a→b, summed along its polyline and divided by its length, as a fraction of 35%. That span clears the steepest street anyone walks (San Francisco's worst blocks reach about 31.5%), so nothing saturates; v7 spanned only 12%, which made every serious hill identical. 0 for a timed kind and for a city with no elevation source | u8 | E |
| 25 | **descent**, 0-254: the height it DROPS over the same walk, on the same scale. Walking the edge b→a swaps the two. Their SUM is the absolute grade the hill penalty reads — direction-free, because a route that avoids a hill avoids it both ways — and the two apart are what makes a descent quicker than the climb back (v9; v8 carried only the sum, in one byte). Because each clamps on its own, an edge that crests and drops can carry 70% of grade in total where the single byte pinned the pair at 35% | u8 | E |
| 26 | **source id**: the CSCL physicalid, or the OSM way id for a conflated path; `0xFFFFFFFF` = no durable identity | u32 | E |
| 27 | **ordinal**: how many earlier edges share this edge's (source id, side) pair; 0 where there is no source id | u8 | E |
| 28 | **ferry edge ids**, ascending — what the A* ferry credit reads (NYC 36) | u32 | F |
| 29 | **transit edge ids**, ascending: every access, board and ride edge, the stay-aboard edges among the rides (NYC 20,932) | u32 | T |
| 30 | **board edge ids**, ascending: the board subset on its own, which is what the transit credit and the mode gating read (NYC 4,084) | u32 | B |
| 31 | **name table**: `u32 count`, then (count+1) × u32 byte offsets into the following UTF-8 blob, then the blob. Only the names the kept edges reference, re-indexed; offsets make client access O(1) | | |
| 32 | **geometry blob**: one entry per sidewalk edge (its own baked corner-to-corner offset), per path edge, and per shape-carrying ferry edge — `vertex count` (longitude, latitude) zigzag-LEB128 varint delta pairs. The **first pair is the absolute quantized position** (delta from the graph origin); the rest are from the previous vertex. Crossings, links, and straight ferry edges carry none | | |
| 33 | **ferry endpoint-stop-name side table** (below) | | |
| 34 | **transit side tables** (below) | | |

The three id lists are baked for the same reason the maxima are: recovering them is a byte scan over
every edge, on both threads, for figures the writer already had in hand.

**Dropped in v12:** the half-offset byte a sidewalk carried (decimeters to the centerline it was
offset from). Nothing outside the graph pass ever read it; re-adding it is one directory entry and no
version bump.

The source-id and ordinal columns carry the **durable edge key** (v6). Node and edge ids are positional — nodes are
renumbered by (component, latitude, longitude) and edges by (component, min node id) — so every id
in the file shifts when the graph is rebuilt, and nothing outside it can name an edge across two
builds. `(source id, side, ordinal)` can: the source id is the id of the CSCL row or OSM way the
edge's geometry came from, the side is the label already in the kind/side column, and the ordinal disambiguates
within that pair. A sidewalk takes the source id of the contracted street it was offset from and its
own N/E/S/W label; a path edge (CSCL-derived or OSM-conflated) takes its contracted edge's source id
with side `none`. Degree-2 contraction merges several source records into one edge, and the key
keeps the **minimum** source id over the merged set, so a chain traced from either end names the
same record. Ordinals are assigned over the final edge order, which makes the triple unique by
construction (that also disposes of a small OSM way id colliding with a CSCL physicalid). It is a
key, not a hash — a rebuilt graph that still contains the same stretch of pavement gives it the same
triple, and one that split or merged the stretch does not pretend otherwise.

**Crossings, links and ferry edges carry `0xFFFFFFFF` and ordinal 0.** They are derived topology,
not source geometry: a crossing exists because two sidewalks meet, a link because a path reaches a
corner, and a ferry leg comes from `FERR`, which carries no CSCL id at all. Over NYC 368,326 of the
628,718 edges (58.6%) carry a durable id — every sidewalk and every path edge. 59.1% of those are
ordinal 0, 22.0% ordinal 1, 9.7% ordinal 2 and 9.2% higher; the maximum is **98**, an OSM path
welded at every street it crosses (the busiest sidewalk key reaches only 27, since only a street's
two sides share a source id). The ordinal therefore needs a whole byte, and the graph pass fails
rather than truncating if one ever passes 255.

The landmark, art, highway and commercial columns are the **scenic-factor attributes** baked by
`scenic.rs` (v5). The landmark and art
bytes are a network **discount**: each POI (`LMRK`/`ARTW`) snaps to the nearest walking node and a
bounded Dijkstra fan-out deposits a distance-decaying contribution on the edges it reaches, summed
across POIs and saturated `1 − e^{−k·field}` (so a dense cluster stops stacking); the kernel is
per-mood (landmarks wide, art tight). The highway byte is an areal **penalty**: for each `HWAY`
line, its severity byte (1.0 for a motorway-volume road or an el, down toward 0 for a quiet street)
times a Gaussian of the edge's meter distance to it, and the byte is the **largest** across lines,
so an expressway's two carriageways count once. One σ (35 m) serves every line. The commercial byte
is the same proximity Gaussian over the qualifying commercial-block lines (`CMLN`, derived by
the commercial pass), read instead as a **discount** with a tight σ so the reward lands on the
block's own street and sidewalks. All four quantize to a 0–254 ceiling so the client's
`maxLandmark`/`maxArt`/`maxCommercial` stay `< 1` (the cost model's admissibility invariant, as
`maxCover` already relies on); a later phase reads the discounts as `1 − w·attr` and the penalty as
`1 + w·attr`. A ferry carries none.

The direct-canopy column is (v6, `direct_canopy.rs`, baked when the city carries a canopy
layer): the fraction of the edge's own baked polyline that lies **directly under a `CNPY` polygon**,
on the same 0–254 ceiling and read the same `1 − w·attr` way — the canopy half of the shelter
factor. It is *not* a second cover column. Cover is the deliberately **smoothed** field the
overlay is colored from — the oriented anisotropic Gaussian, σ 15 m along the road and 4 m across,
reaching ±37.5 m — which answers "is this a leafy stretch"; a walker under the rain is asking "is
there anything over my head *here*", and a kernel reaching most of the block cannot say. So this is
the raw 0/1 canopy indicator integrated along the edge by arc length with **no kernel and no blur**:
a sample every meter, midpoints of equal sub-lengths, each tested even-odd against the polygons the
existing canopy grid index hands the edge. It samples the **sidewalk** geometry, not the centerline,
so the two sides of a one-sided street differ: Central Park West reads 203 on its park side against
53 on its building side, where the blurred cover only manages 138 against 97.

The two bytes come out related but far apart — over NYC they correlate **0.71**. The direct byte
averages 0.222 over the edges against cover's 0.257 (0.291 against 0.262 weighted by edge length),
and **47.3% of edges have nothing overhead at all** where only 4.9% read zero cover: a sidewalk in
the gap between two crowns is 0 here and still green there. Its length-weighted 0.291 sits above the
city's ~22% canopy over land, as it should — street trees are planted in the sidewalk, and the
walking network runs through the parks. The integration costs **139.8 s** and ~1.8 GB over NYC's
1.08 M polygons and 628k edges, which is why it is a cached column of its own
(`.build/graph-cache/<city>/canopy-<key>.bin`): nothing but a re-ingested canopy pays for it twice.

The same pass keeps what the byte used to throw away — *which* samples were covered. Each edge's
maximal runs of covered samples go out as `public/routing/<city>.canopy.bin` (`CRUN`, below), and the
finished file is cached beside the column as `canopy-runs-<key>.bin` under the **same key**. The
column is read from the cache only when both entries are there and the pair is sampled again
otherwise, so the byte the router prices and the runs the map draws can never come from two
different samplings.

A **ferry edge** (kind 4) has no tree cover, so it carries a **u16 of crossing-plus-wait seconds**
(`rawTimeSeconds`, ≤ ~2200) in the duration column instead. Its **name id** is its FERR primary-route
display name, so `edgeName` labels the maneuver ("East River"),
and its two terminal stop names ride in the ferry endpoint side table below. The client zeroes its cover (so
it never lifts `maxCover`) and derives `minFerrySecPerMeter` (min over ferry edges of duration ÷
length) at decode; its terminals are ordinary walking nodes, and the merged component labels let a
route cross it.

**Transit** (v11) is the rail topology of `data/transit/<city>.bin` (`TRNS` above) baked into the
graph, and it is the one thing here that adds NODES. A ferry rides between two walking nodes; a train
cannot, because a rider's wait belongs to one line running one way and not to the station. So each
**station** becomes a node of its own, standing at its own point — Times Sq is five, one per GTFS
station of its complex (v13; through v12 a complex was one node at its members' centroid, so every
change inside it cost the same 30 s however far the walk); each stop of each stop pattern becomes a
**platform**, standing on the stop its own line calls at; a **board** edge joins the station node to
the platform, an **access** edge joins the platform back to it, and a **ride** edge joins one stop's
platform to the next's. A change at one station is an alight and a board again; a change between two
stations of a complex is a **transfer edge**, an access edge carrying flag bit 1, from the one's exit
to the other's entry, one per pair TRNS carries, so it never reaches the street either. It costs the
agency's `min_transfer_time` where it publishes one, since the agency knows the passage and the
straight line between two station points does not, and where no agency times the pair (South Ferry
to Whitehall St, every Bay Area join) the straight walk at 1.3 m/s, rounded up, plus 30 s, a stair
between two platforms. It is named for the complex.

Each side of a station stands on **two nodes at the one point**: the ENTRY, which every door leads in
to and every board edge leaves from, and the EXIT, which every alight lands on and every door leads
out of. The only edge between them runs exit → entry, free, and is the change of train. So a door in
and a door out again is not a walk anyone can make — which on one node it was, and a station whose
doors straddled an avenue was a free underpass the router took whenever the crossing was dearer.

**Each platform stands on two nodes at the one point as well**, for the same reason one level down:
the BOARDING node, which the board edge lands on and the ride out leaves from, and the ARRIVAL node,
which the ride in lands on and the alight leaves from. Between them runs a free one-way **stay
aboard** edge, arrival → boarding, which is a rider keeping their seat. So the shortest way across a
platform is a board, a ride of at least one stop, and an alight: boarding a train to step straight
off it at the same stop — which on one platform node bought the same underpass for the price of a
wait, a boarding constant and 30 s — is not a path the graph contains. The stay-aboard edge is of the
**ride** kind and carries **bit 6** of the flags byte, the bit an access edge spends on entry-only;
the edge's kind is what tells the two meanings apart, and no side-table row or kind code moved for
it. It carries no name, no route and no seconds, and the client (`isStayAboard` in
`src/routing/graph.ts`) drops it from the maneuvers, from a leg's stop count and from the route line.

The client marks a **platform node** — the pair of them — from the board edges' far ends and both
ends of every ride edge, the stay-aboard edge included, since that is what tells an alight edge from
the walk out of a station: both are access edges, and only the alight may not be walked backwards.

A station **splits into two sides** — side 0 and side 1, both at the feed's own point, with no edge
between them — where TRNS flags it as having no free crossover, in a complex or out of one (a transfer edge
reaches both sides' entries). A pattern boards from and alights to the side of its GTFS `direction`, which at
every feed here is the platform side, so going down the wrong stair costs what it costs a rider: back
up, across the street, and in again. A side with no way IN — 145 St on the Lenox line publishes four
doors for one of its platforms and every one of them opens outwards — would be a platform a rider
could leave and never board, so that group stands on ONE side after all, carrying every door it has.

The station meets the street at its **published entrances**: each TRNS entrance row projects onto the
single nearest sidewalk or path (250 m, the pier's reach), that edge is cut at the foot, and an
access edge runs from each side node the entrance's `sides` mask names to the cut — two of them for a
two-way door, one into the entry and one out of the exit, each flagged with its direction. A group no
published entrance can be walked INTO — a station the agency lists none for, and one whose every
listed door opens outwards — first takes the doors of the nearest station of its complex that has one
(the MTA files every Union Sq door under the 4/5/6 or the N/Q/R/W, none under the L), and failing
that falls back to the station's own point projected onto *every* walking
edge within 40 m, capped at the six nearest, which is a door mid-block rather than whichever corner a
single snap happened to find. Doors that land on one walking node with the same kind and the same
directions are one way in, priced at the cheapest of them; a lift beside an exit-only stair stays two.
A complex with no walking node in range is dropped with a counted warning,
and a pattern rides straight past it, since its stop-to-stop seconds are differences of offsets from
the pattern's first stop.

All three kinds carry their **seconds in the duration column**, exactly as a ferry carries its
crossing:
90 s for the walk into a station the feed models as an enclosed place, **150 s through an
elevator** (call, wait and ride — it must not undercut the stair beside it), 30 s into one whose
every member is a stop on the pavement (the TRNS `surface` flag), plus in each case the walk from the
station point out to that door at 1.3 m/s; 30 s for every walk back out, the
pattern's own stop-to-stop figure for a ride, and **0 for a board** — what a board costs is the wait,
which is a function of the clock and comes from `public/transit-schedule/` at route time, not from
the graph. A board and an alight are both zero meters long, since a station's nodes and its platforms
stand on the one point; a transfer edge carries the seconds above.
Their cover, every scenic attribute, their source id and their side are all zero or the sentinel, and
none of them carries geometry: like a ferry, a transit edge lifts no max the A* lower bound is taken
from. Their two endpoints are ordinary nodes of the merged component labels, so a station joins the
component its pavement is in — which is how a ride joins two walking components the pavement does
not, exactly as a ferry does.

**Nothing routes over them yet**, and the walking graph a build without them produces is unchanged to
the byte. `isTransitEdge` is what the client's search and its waypoint proxy skip on, and the snap
index leaves them out, which is what keeps a walker from ever being snapped onto a platform. Two
things had to learn about them to keep the bake identical. The landmark and art fan-outs walk the
graph, so they snap only to a node with a walking edge on it and never step through a transit one — a
board edge is zero meters long, and without that a landmark beside one station would deposit its
discount on the pavement beside the next. And a node is mid-roadway when its every WALKING edge is a
crossing: a station whose access edge lands on a traffic island does not pave it, and 11 islands in
San Francisco stood to be re-priced by that alone.

**Ferry endpoint-stop-name side table** (section 33): `u32 count`, then per ferry edge a (`u32 edge
   id`, `u16 a-stop name id`, `u16 b-stop name id`) triple, both ids into the name table. The two ids are the terminal names at the edge's
   node-a and node-b ends, aligned to its `node a`/`node b`. These ids are **not** edge name_ids, so
   the graph pass adds them to the kept-name set and remaps them alongside the edge names. A later
   phase reads the destination terminal from here (`node b` when the ferry is ridden a → b).

**Transit side tables** (section 34), four counted tables back to back. First the **route table**: `u32 count`, then per route 12 bytes — `u8[3]`
   `route_color`, `u8[3]` `route_text_color`, and `u16` name ids for the short name, the long name
   and the feed's route id, all three into the name table and rescued into it the way the ferry
   stop names are. Then the **board table**: `u32 count`, then per board edge (`u32 edge id`, `u32`
   **lane id**, `u16 route index`, `u16` **stop index**). Then the **ride table**: `u32 count`, then
   per ride edge (`u32 edge id`, `u16 route index`, `u16` pad). Then the **door table**: `u32 count`,
   then per street door (`u32 edge id`, `u16 street name id`, `u8 side`, `u8` pad) — the name and the
   N/E/S/W label of the pavement that door was cut into, which is what a maneuver names it by ("by
   the stair on the east side of Flatbush Av"). A door onto an unnamed path has no row, and neither
   does an alight or a change of train; a graph written before the table simply ends after the ride
   table, and a reader that runs out of section reads every door as unnamed. The lane id is TRNS's own — FNV-1a
   over the route, the direction and the station names — so the graph and a timetable published days
   later agree about which departures a board edge waits for without either reading the other. The
   stop index is this platform's position in the pattern as the FEED lists it, which is what TSCH's
   per-stop offsets are indexed by; a station the snap dropped leaves a hole in the graph's chain
   and none in that numbering.

A pure degree-2 cycle is emitted as a self-loop on the one node it retains. GRPH edge flags are
distinct from the STRT record flags: a step street is bit1, and bit2 on a **sidewalk** marks the
geometry-right side (v1's "path-like" bit is gone — the kind field carries that now).

### `public/routing/<city>.version.json` — what the deployed graph is (derived, gitignored)

Written by the graph pass, beside the `.bin` it just produced, so a job holding
nothing but the live site can tell whether the graph it last snapped against is still the one being
served — and so the client, which fetches it with the graph, can tell whether an artifact placed
against a graph is the one it is holding:

```json
{"graph":"nyc.bin","hash":"7e8a6417abd7ed45","keyHash":"efb0f19bed045be2","edges":628693,"bytes":37417012,"generatedUnixSeconds":1785814737}
```

`hash` is FNV-1a 64 over the GRPH file's own bytes, hex — it detects a rebuild, it does not defend
against one, so a hand-rolled hash beats a crypto dependency here.

`keyHash` is the narrower figure the SHED artifact is gated on: the same FNV over the count of
**durable edges** and then every durable key ascending, eight little-endian bytes each, a key being
`(source id, side, ordinal)` packed as `source << 11 | side << 8 | ordinal`. That is the whole of
what a shed span resolves through, and it is integers all the way down — where `hash` covers the f32
edge lengths, which macOS and Linux land a ulp apart on the same inputs, so no artifact placed on one
could ever pass a gate on a graph built by the other. `hash` was left alone rather than redefined:
it names these exact bytes, and it is what tells two builds of the same graph apart at all.

Both are written by `write_version`/`key_space_hash` in crates/tiler/src/graph.rs and recomputed by
`graphHashOf`/`graphKeyHashOf` in scripts/graph-hash.ts, which `bun run check-sheds` runs against
each other on every deploy.

It is only worth reading because the bake is **reproducible**: identical inputs give identical bytes.
Two places had to be pinned for that. The link edges and the deduped ferry edges are emitted in key
order rather than in their hash map's per-process iteration order — the edge sort breaks ties only on
the smaller node id, so without it a hundred-odd edge ids shuffled between two runs over the same
files, and the SHDE rows, which are keyed by edge index, shuffled with them.

### `public/routing/<city>.stranded.bin` — the walks the graph dropped, magic `STRD` (v1, derived, gitignored)

The graph pass writes the OSM way ids of the paths its **island drop** takes away entirely
— a way every edge of which sat in a component nothing CSCL anchored, so no route can enter or leave
it. 2,219 ways in New York, of which 2,177 are `PATH` records covering 85.5 km, and 979 in San
Francisco (965 records, 42.0 km). The header is the magic, a `u16` format, a `u16` header size (12)
and a `u32` count, then that many `u32` way ids, ascending.

It exists because the overlay and the router are built from different sets. The chunks pass draws
straight from `data/paths/<id>.bin`, which never sees the drop, so without the list the tree-cover
overlay paints a green, tree-lined walk over trail networks the router has no edge for — every one of
those records has no graph geometry anywhere along it (Floyd Bennett Field's North Forty, the Staten
Island Greenbelt, Ferry Point Park, Alley Pond). The second chunks pass sets each drawn segment's
stranded bit from the same ids — taken straight from the graph pass that computed them, not read
back off this file — and `src/tiles/street-score.ts` skips them. The file is the record of what was
dropped, for anyone asking outside a build.

Conflation's step 7 (DESIGN.md, "The order conflation runs in") is what keeps the list to the
components that are genuinely out of reach rather than merely unnoded: it took 668 ways — 656
records, 31.5 km — off this list by cutting the routable line each of them was already standing on.

The list says nothing about whether those trails are walkable on the ground — most are. It records
only that *this* graph cannot route them, which is what the overlay must not contradict.

The North Forty is on the list on purpose (DESIGN.md, "The overlay may not offer a walk the router
cannot give"): its footway, way 852053710, stops at node 7947936101 on the edge of the grass, and
the nearest pedestrian way the graph carries, way 1330428046, is 36 m away across runway 12/30.

### `public/routing/<city>.canopy.bin` — where each path is under canopy, magic `CRUN` (v2, derived, gitignored)

The positions behind the direct-canopy byte: for every edge with a crown over it, the runs of
consecutive covered samples along its baked polyline. It is the graph pass's own output
(`crates/tiler/src/canopy_runs.rs`), written beside the graph by the one sampling pass that bakes
`edgeDirectCanopy`, cleared and witnessed with the graph's other pieces, and absent for a city with
no canopy layer. Like the graph it is built by the deploy and never committed.

| offset | type | field |
| --- | --- | --- |
| 0 | u8[4] | `CRUN` |
| 4 | u16 | format, 2 |
| 6 | u16 | header size, 36 |
| 8 | u32 | the graph's edge count |
| 12 | u32 | records: the edges with at least one run |
| 16 | u64 | the graph's **key-space hash**, as `version.json`'s `keyHash` and the SHED header's |
| 24 | u32 | runs in the file |
| 28 | u16 | the merge gap the flags were set by, decimeters (40) |
| 30 | u16 | the shortest stretch drawn, decimeters (30) |
| 32 | u32 | the graph's **edge-order hash**: FNV-1a 32 over each edge's two node ids as words, in edge order |

Then one record per covered edge, ascending by edge id, all unsigned LEB128 varints:

| field | meaning |
| --- | --- |
| edge delta | this edge's id less the previous record's (the first is the id itself) |
| samples | how many samples the edge took: `ceil(length in meters)`, at least 1 |
| `runs << 1 \| tail` | the run count, and whether the last run's stretch is drawn on to the edge's `b` node |
| per run: gap | samples since the previous run's end (the first: since the edge's start) |
| per run: `count << 2 \| joined << 1 \| drawn` | the run's length in samples and its two flags |

**The unit is the sample, not a fraction or a meter.** A run is samples `[start, start + count)` of
`samples`, so it lies between `start / samples` and `(start + count) / samples` of the edge's length,
and `sum(count) / samples` is *exactly* the fraction the byte was rounded from: for every edge,
`min(254, round(255 · covered / samples))` reproduces `edgeDirectCanopy`. The 1/255-of-an-edge
convention the SHED spans use would not: a 300 m path has 300 samples and 255 steps, so its runs
would move by up to 0.6 m and its share would no longer round to the baked byte. Sample counts are
also the smaller encoding — a gap and a count are one byte each on all but the longest edges — and
they lose nothing, since a meter is the resolution the pass measured at.

**The two flags are the drawing rule, decided here so the client only draws.** The raw runs are what
the router priced; the map draws *stretches* (DESIGN.md, "Shelter is drawn on the path"):

- runs separated by a gap under **4 m** are one stretch — along an edge (`joined` on the later run),
  and through a node when two edge ends' gaps to it sum under 4 m (`joined` on an edge's first run
  means the stretch is drawn back to its `a` node, `tail` that it is drawn on to its `b` node). Every
  pair of ends at a node is tested, so at a fork all three arms reach the node;
- through a node, **straight on** always joins: two edges leaving it within **60°** of a straight line
  are one path the graph happened to cut, so a row of 2 m edges under one crown is one stretch;
- **round a corner** only a piece — one edge's runs with their bridged gaps — of 3 m or more joins,
  or a shorter one that runs its edge from node to node and is held at both ends by two other edges.
  A crown over a corner covers a meter or two of every arm, and drawn, each would be a barb on the
  stretch it touches. An edge never joins itself, so a loop's two ends do not hold it, and two short
  edges between the same two nodes do not hold each other. The headings are each edge's first and
  last segment, taken where the polylines are sampled; they are not in the file;
- a stretch shorter than **3 m**, measured along everything it was merged from, is not drawn
  (`drawn` clear on each of its runs). A lone crown clipping a corner is noise at the zooms the layer
  draws.

Both need the whole graph — a stretch is a connected component over runs on many edges — which is
why the tiler sets them: `edgeStretches` in `src/routing/canopy-runs.ts` turns a record into drawn
`[t0, t1]` pieces with no threshold of its own, and a threshold changed here cannot disagree with
one left behind there.

| | New York | San Francisco |
| --- | --- | --- |
| file | 2,378,372 bytes | 704,632 bytes |
| edges with a run | 290,125 of 659,394 | 78,422 of 200,330 |
| runs | 715,893 over 6,967 km | 223,215 over 1,627 km |
| stretches drawn | 312,045 over 7,183 km | 80,174 over 1,688 km |
| cover of 3 m or more left undrawn | 1,908 runs, 9.1 km (7 of 10 m or more) | 854 runs, 4.1 km (1 of 10 m or more) |

The drawn length is the longer of the two because the bridged gaps outweigh the dropped crowns. The
last row is what the corner rule costs: short pieces that touch one another round corners and would
together have made 3 m.

**It is bound to the one graph it was written over.** A record names an edge by *index*, which the
key-space hash does not protect: that hash is over the sorted durable keys, so it is blind to edge
order and to the crossings, links and ferries that carry no key, and a re-ingest that adds a crossing
renumbers edges under an unchanged `keyHash`. So the header also carries the edge count and a hash of
the edge order — each edge's two node ids, in order, which both sides have from the graph itself and
not from a second fetch — and the client draws only when all three match the graph it decoded
(`sameGraph`, `edgeOrderHash`; tested in `src/routing/canopy-runs.test.ts` and, for the layer,
`src/tiles/canopy-strokes.test.ts`). The sheds need none of this: their spans name edges by durable
key and are resolved onto whatever order the graph has. One pass writes the graph and this file, so
the gate is for a browser holding one deploy's graph and another's runs; the tiler applies the same
test to its own cached copy and resamples on a miss. The reader checks every count against the bytes
— a file cut short, padded, or naming an edge the graph lacks throws rather than draws — and the
layer then reports itself unreachable like any other (`loadLayerData`, `src/overlays/status.ts`) and
asks again when the browser comes back online. The service worker files it with the graph it is
keyed to: the `routing` store, never evicted, stamped as a unit of its own (`src/sw/policy.ts`).

`canopy_runs.rs` pins one small file byte for byte in its tests, and
`src/routing/canopy-runs.fixture.ts` carries the same hex, so the Rust writer and the TypeScript
reader answer for the same bytes.

**Drawing it.** `components/tree-cover-layer.svelte` needs the graph for the geometry — a record is
an edge id and fractions of it — so it runs on the main thread. In New York the shed layer already
holds the graph there; in the Bay Area nothing does until a route is asked for, so showing Tree cover
is what first loads and decodes that 13 MB graph on the main thread. It does not build the city: `src/tiles/canopy-strokes.ts` boxes each covered edge in the
graph's own quantized units (no projection, 8,192 edges between pauses), bins the boxes on
a ~500 m grid, and cuts a cell's stretches into strokes the first time a tile reaches it, keeping the
1,024 cells read most recently; an edge is cut from the one cell holding its box's south-west corner,
since the lines are translucent and an edge cut from two cells would draw twice as dark. Cutting and
tracing are held to a few milliseconds a frame (`src/tiles/stroke-grid.ts`), which then encodes the
lines of one z12 vector tile for MapLibre to draw at every deeper zoom (about 40 ms of cutting over
several frames and a 10 ms encode for a Midtown tile on an M2).

### `public/tiles/tree-cover/<city>/{z}/{x}/{y}.webp` — the tree cover from a distance (derived, gitignored)

The `CRUN` stretches again, as a raster pyramid for the zooms too coarse to stroke them: **z9–13**,
with the client stroking from z14 (`STROKE_MIN_ZOOM`, `src/tiles/path-strokes.ts`). It follows the
canopy pyramid's conventions — 256 px WebP with the value in **alpha** and no color (the encoder's
lossy setting touches only the RGB nothing reads; alpha is stored exactly), sparse (a tile with
nothing in it is not written, and its 404 is empty ground), tinted by the tile worker — and the
per-city pyramids' place on disk. Further out than z9 nothing is drawn; further in than
z13 the worker magnifies the z13 ones, which is what stands in while the strokes are being cut. The
graph pass writes it (`crates/tiler/src/cover_tiles.rs`) straight after the `CRUN` file and from that
file's own drawn stretches, so it is cleared, witnessed and stamped with the graph's other pieces
(a tree with the runs and no pyramid is stale), costs no sampling, and is rendered whether the runs
were sampled or read from the cache.

A pixel's alpha is `length · width`: the pixels of stretch about it times the stroke's width, which
is the share of it an antialiased stroke covers. `width` is **0.99 px at z13** — the 1.98 px a stroke
is drawn at z14, halved — and halves again with each level out, so it is one width on the ground at
every zoom and a block carries the same ink at z10 as at z14. How the length is laid down changes
with the zoom:

- **z12 and z13 are sharp.** Each quarter-pixel step is shared between the four pixels round it by
  how near each is, which is a one-pixel antialiased line; alpha is capped at 1 and nothing else. The
  gaps between stretches that the strokes show at z14 are still gaps at z13, and the two sides of the
  switch differ in sharpness and not in weight.
- **z9 to z11 are soft.** A step is spread over its pixel and the eight round it, and alpha is eased
  past 0.5 toward a ceiling of 0.95, because there a pixel holds whole blocks and the honest sum
  would be a solid fill.

The layer's opacity — the shelter weight, by season and city — is applied to the whole layer on top,
exactly as it is to the strokes.

| | New York | San Francisco |
| --- | --- | --- |
| tiles | 143 (2, 5, 12, 30 and 94 from z9 to z13) | 80 (4, 4, 7, 16 and 49) |
| size | 2.4 MB | 0.7 MB |

The service worker needs no rule for it: it falls in the `overlay` store like every pyramid and is
stamped per city as `tiles/tree-cover/<city>` (`contentUnit`).

### `public/routing/shade/<city>/` — the per-edge occlusion fractions, magic `SHDB` (v2, derived, gitignored)

The graph pass itself, for a city with both a `buildings` source and a sun-position grid (the same
one the shade pass bakes from), bakes for every GRPH edge and every sun-position bin how much
of that edge's polyline a **building** shadow covers and how much a **crown** shadow covers — the
same shadow geometry the two tile pyramids cast, from the bin's center sun-disk sample alone (so an
edge is cleanly in or out), probed every 5 m along the edge against a 5 m rasterized coverage grid of
the bin's ~867k hulls. The city's `CNPY` layer supplies the crowns; without one, or where a crown
carries the 0 unknown-height sentinel, the tree fractions are simply 0 and the router costs buildings
alone.

The bins run in parallel, one grid alive per thread. NYC's 58 bins over 628k edges are around **25
minutes**, almost all of the graph pass, and the artifact is 59 MB — twice what the single signed row
cost, since the tree row ships whether or not a crown covers anything. Each bin is cached under its
own key (`.build/graph-cache/<city>/shade-<key>.bin`), keyed on that bin alone, so a schedule that
gained a bin bakes the one bin.

`bins.json` holds `edgeCount` and the bins — `index`, `season`, `hourAngle`, `elevation`, `azimuth`,
the same (declination, hourAngle) keys `buckets.json` carries, so the router lands on the bin the
overlay draws. `<index>.bin` is a 12-byte header (magic `SHDB`, u16 version = 2, u16 pad, u32
`edgeCount`) then **two** `edgeCount`-byte rows, buildings then trees, each `fraction = byte / 255`.

Neither the sun's strength nor the season is baked, because neither survives being folded in. The
client derives the bin's intensity from its elevation (`max(0, sin(elevation))`, what the bake itself
uses) and composites the rows into one signed i8 row per bin — once, on first use, cached, since A*
reads an edge's attribute in its innermost loop — with the same tau the overlay composites its
pyramids with:

    shaded = 1 - (1 - buildings) * (1 - tau * trees)
    attr   = intensity * (1 - 2 * shaded)   as round(attr * 128) clamped to +-127

An edge reads positive when net sunlit and negative when net shaded; the clamp is what keeps
`|attr| <= 127/128 < 1`, and with it the cost model's `1 - w*attr` positive for `|w| <= 1`. A ferry
edge has no polyline and reads 0 in both rows — its cost never consults the attribute.

### `public/sheds/<city>/sheds.tsv` — the sidewalk-shed history (text, derived, **committed**)

Every scaffolding permit the DOB feed has listed since **2026-03-02**, the first day its history
still holds, with the days it was listed and where it stands on the GRPH edges. Not baked by `tiler`:
`bun run build-sheds-from-feed` lays the file down from the whole feed, `bun run update-sheds`
advances it every morning, and `bun run build-sheds` re-places every job in it against
`public/routing/nyc.bin` without reading the feed at all, which is how a graph refresh re-places the
history. Both build scripts read the built graph, so they run **after** `bun run build-tiles`, which
bakes that graph and never touches this directory. **The file is per city**: each city in
`SHED_CITIES` (`src/routing/shed-cities.ts`) has its own `sheds.tsv` and `inputs.json` under
`public/sheds/<city>/`, placed on that city's graph, and the client fetches the active city's, or
nothing for a city not listed. Only New York has a permit source (the DOB feed, `DOB_CITY` in
`build-sheds.ts`), so the list is `["nyc"]`; adding a city is a permit source that writes its
directory plus an entry in the list — `check-sheds`, `check-shed-inputs` and the daily job's commit
step already go over every listed city. Nothing empties `public/routing` any more either: the graph
pass removes exactly its own per-city pieces when that city's stamp fails, and the driver's sweep only
takes away names belonging to a city the manifest dropped.

Derived but committed, which nothing else under `public/` is: this is the one artifact rebuilt by a
daily job rather than by a deploy, so it has to survive a checkout that has run no build. The client
does not read it out of the deploy — it fetches the file off `main` through raw.githubusercontent.com,
so what it draws is as fresh as the job rather than as the last deploy. **Nothing shed-related is in
Git LFS and none of it may ever be** — LFS is the one store that keeps each rewrite whole (DESIGN.md).
A standing job's line does not change from one day to the next, so git deltas a day down to the
header and the lines of the jobs that went up, came down or were re-read.

**The file is the archive.** The DOB's own history of the feed now starts on 2026-03-02, and a day
that has gone from there survives only in this file. So `build-sheds-from-feed` refuses to overwrite a
file holding runs from before the feed's first snapshot unless it is passed `--force`, and nothing
else ever rebuilds the runs: `build-sheds` re-places what the file says and `update-sheds` only adds
days to it.

What stood when comes from the DOB's daily CSV snapshots, which survive as the git history of
`NYCDOB/ActiveShedPermits` — `scripts/shed-permits.ts` walks the commits, turns a permit's
appearances and disappearances into runs of days (a snapshot far below its neighbors' row count is a
truncated write, not a day the city took every shed down), and keeps the Block/Lot the permit last
claimed. Where it stood comes from the DOF digital tax map and the building footprints
(`scripts/shed-parcels.ts`): a shed runs along the property line, so the **tax lot** is the geometry,
and the footprint only picks which part of a multi-part lot is in use and anchors a permit shorter
than its frontage. `scripts/shed-map.ts` puts the two together — the connected stretch of lot boundary
nearest a sidewalk that carries the permit's street name is the measured frontage, and a permit longer
than that runs on around the corner as a bounded walk over the sidewalk network. What a permit
resolves to there depends on that permit alone and never on the company it was fetched in: the parts
of a multi-part lot are sorted before they are unioned, because Socrata's row order shifts with the
batch, and the lot a permit's BIN *reports* — the fallback when the tax map has no polygon for the
permit's own BBL — is run through the same condominium resolution as the permits' own lots, because
otherwise it found geometry only when some unrelated permit happened to name the same BBL. Each
placement carries a confidence, the product of six ways it can be wrong; `scripts/shed-streets.ts` is
the DOB-to-CSCL street-name comparison the first of those factors reads.

**The git half of that walk is package.json's, not TypeScript's.** `bun run build-sheds-from-feed`
clones the DOB repo if `.cache/ActiveShedPermits` is not there, has `git log` name each commit's two
candidate snapshot paths, resolves them all in one `git cat-file --batch-check` into
`.build/shed-index.txt`, and pipes the distinct blobs — 211 of them behind 215 snapshot-carrying
commits — through `git cat-file --batch` into the walk's stdin. `bun run update-sheds` is the same
chain with a `--shallow-since` clone and a fetch in front of it, starting a month before the file's
`through`, the day `scripts/shed-window.ts` reads off it. Nothing spawns git; a script at the end of
one of those pipes checks the sha on every record it is handed, because a shell pipeline reports only
its last command's failure.

**`bun run shed-drill` is that claim measured**, because nothing else can see it: it places every job
in the committed file, places them again with one job dropped, and compares every surviving job's
confidence and spans, which is the whole of what the file stores for a placement. Only the dropped job
may differ — one that moved because an unrelated job left the batch is one the daily job, which places
only new and re-read jobs, would have written differently from `build-sheds`. It drops one job per
shape (a corner lot, a mid-block lot, a superblock run, one declaring far more length than its lot can
hold), preferring jobs naming a BIN and a BBL no other job names, since those are the drops that
actually take a key out of the sorted lists `fetchKeyed` batches and so re-compose every batch after
it. It reads the built graph, so it is a by-hand check beside `check-sheds` rather than part of
`bun test src`.

**Run it against a same-day `.cache/`.** Entries never expire and are keyed by the batch they were
fetched in, so a drop that shifts a batch boundary re-fetches part of the key space — and the city
republishes the tax map often enough that the two runs then read different *sources*. That reads as
records moving when nothing in this repo moved: 17 of 39,918 lots and 2 of 40,229 footprints came back
different between 30 July and 2 August 2026, which was 58 records. `REFRESH=1` pins the vintage, and
the drill counts the readings whose parcel geometry differed between its own two runs and says so
rather than letting it pass for a placement that shifted.

#### The format

UTF-8 text, `\n` line ends, tab-separated, written and read by the one module both sides share,
`src/routing/shed-file.ts`. Plain text was chosen over a binary layout because the client already
downloads a 44 MB graph and the whole file is 1.7 MB and gzips to about 570 KB; a binary encoding is a TODO for
when that stops being true. First the header, one `name<TAB>value` line each:

| line | value |
| --- | --- |
| `version` | the format version, 1 |
| `city` | the city the file is for |
| `keySpace` | the graph key-space hash the spans were placed against — the `keyHash` `routing/<city>.version.json` carries |
| `through` | the last day the walk judged, whether it kept that snapshot or dropped it as truncated |
| `seen` | the last day it kept |
| `counts` | the row counts of the last 30 days judged, oldest first, comma-separated |

Then a line naming the columns, then one line per job, in job order:

| column | value |
| --- | --- |
| `job` | the DOB job number |
| `bin`, `house`, `street` | the building, house number and street the feed last gave |
| `first_permit` | the permit's first permit date, ISO, blank when the feed gave none |
| `bbl` | `borough/block/lot` from the last row that carried a block and lot, blank if none has |
| `lat`, `lng` | the feed's last geocode, blank when it gave none |
| `feet` | the shed's declared length in linear feet, blank when the feed gave none |
| `runs` | the days it was listed, comma-separated `first..last`, ascending and disjoint |
| `confidence` | the placement's confidence, 0–254 |
| `spans` | space-separated `sourceId:side:ordinal:t0:t1:depth`, ascending by durable key; blank for a shed the placement could put nowhere |

```
302585815	3058752	1	FORT GREENE PLACE	2019-02-22	3/2098/13	40.68891	-73.97643	0	2026-03-02..	254	95300:2:0:93:248:60
```

Columns are found by name, so one can be added without breaking a reader of the others. The writer
throws on a tab or a newline inside a field rather than write a line that would read back as
something else. Only a job's last run may be open, written `first..`, which means "through `seen`" —
that is what keeps a standing job's line the same from day to day. Runs are stored exactly as the feed
listed them and **never merged**: the feed drops permits for a few days around a renewal, and joining
runs across that gap is the client's job (below), so the file says what the feed said and nothing the
merge rule decided.

**One placement per job, from its latest reading.** The feed keeps correcting a permit's address,
geocode and length long after it first lists it, and those changes are corrections, not moves: a shed
does not walk down the block. So every run of a job shares the one set of spans, placed from the
reading the job carries now, and a job is re-placed whenever its bin, street, block and lot, geocode or
length changes. A changed house number or permit date is written but moves no placement.

A span names its edge by the graph's **durable key** — `(source id, side, ordinal)`, the GRPH edge
record's bytes 29–33 (v6) — not by the edge's position. Edge ids are positional and every one of them
moves when the graph is rebuilt, so a file keyed on positions does not fail on a rebuild, it quietly
puts scaffolding on other streets. The client turns keys back into positions in one pass over the
graph's key column, per query: a day's standing set is ~13k spans against 531k edges, so a map of the
keys that day wants is a hundredth of the size of a map of every edge. A key this graph has no edge
for — a source segment the rebuild dropped, or one whose contraction changed enough to break the key —
contributes no coverage, which is the correct answer rather than a silent misplacement.

A key survives a rebuild; it does not promise to still name the same edge across one. A conflation
fix that stopped a second OSM mapping of a street becoming a spur left 2,284 of 302,985 keys naming
an edge a **median 26 m** from the one they had named. So the `keySpace` line is a **gate**, not a
note: the client reads its own graph's `keyHash` out of `routing/<city>.version.json` — recomputing it
is a 368k-element sort and an FNV over 3 MB, to arrive at a number the deploy already wrote down — and
a file naming any other key space resolves **nothing at all**. The band, the router and the shadow
caster all resolve through the one call, so they go quiet together: a day of bare pavement is a
failure anyone can see, scaffolding down the wrong street is not.

The whole **set**, not the individual key, and not the graph's bytes. Ordinals are handed out 0..n-1
within a `(source id, side)`, so a source segment that splits into a different number of edges — the
shape every conflation and re-noding change takes — moves the set and fires the gate, while a
rebuild that only landed some f32 lengths a ulp elsewhere does not.

`t0`/`t1` are how far along the edge the shed runs, as `round(fraction * 255)`. Confidence is
`round(value * 255)` capped at 254, as the graph's cover and scenic bytes are. `depth` is how deep
the deck runs ACROSS the pavement, in **decimeters**, and **0 means the placement could not measure
one** rather than a deck of no depth — the client turns that into its own 4 m fallback, in one place.

Depth is per SPAN rather than per shed, because a shed that turns a corner off a Midtown avenue onto a side street really does
stand on two pavements of different widths, and both the band and the shadow are drawn per span.

**How it is measured**, all of it in `scripts/shed-map.ts`, since no dataset New York publishes
carries a sidewalk width:

- The **curb** comes out of the graph. A sidewalk's baked polyline is its centerline offset by half
  the CSCL curb-to-curb roadway plus the manifest's `sidewalkInsetMeters` — so the curb sits exactly
  that inset inboard of the polyline. That offset says nothing else about the pavement: it measures
  the ROADWAY and stops at the curb, and the polyline is where the inset assumes the middle of the
  sidewalk is, not where it is.
- The **building line** is the tax lot the placement already measures its frontage against. For each
  candidate sidewalk the lot's street wall — the boundary samples within 2 m of the closest the lot
  comes, facing the line rather than running back off it — is projected onto the polyline and taken
  as a SIGNED offset, positive away from the roadway, its side read off the graph's own
  geometry-right flag rather than guessed from the wall's normal. The median of those samples is the
  wall; a stoop or a bay reaches a meter past it and a shed follows the wall.
- **Depth** is then `sidewalkInsetMeters + offset − 0.3 m`, the 0.3 being what the deck stops short
  of the curb by.
- A span with no lot boundary behind it — the wrap walk stepped onto a street the lot does not front
  — takes the median of the same shed's other spans, and a shed with none at all writes 0. Over the
  pre-2026 history 113,248 of 115,573 spans (98.0%) measured their own, 2,325 took their shed's median,
  and none wrote 0. The fallback path is the client's belt and braces, not a load-bearing one.

Over the whole feed that comes out as a clean bell around **3.7 m** (a 12 ft sidewalk, which is what
New York builds), running p90 6.5 m on the avenues, which is why the flat 4 m assumption it replaced
was not obviously wrong and why it was wrong everywhere in particular. It is clamped into
**[0.1 m, 8 m]**: 3.7% of spans measure above the ceiling, where the distribution stops falling and
goes flat all the way out to 32 m — superblocks, forecourts and plazas, where the lot line is not the
building line at all. The floor is the format's own, since a depth rounds to decimeters and zero
decimeters is the byte for "not measured". What cannot be BUILT — 5 ft of clear path plus the frame
either side of it, so 2.4 m — is floored by the reader instead (`deckDepth`, `src/routing/sheds.ts`),
which is the only side that knows where the curb was put and so the only one that can widen a deck
outward over the roadway rather than into the building the measurement found.

**The walk.** Snapshots are applied in commit order. One dated on or before `through` is skipped
without a word: a day is judged once. Otherwise the day is judged against `counts` — truncated if it
carries under three quarters of their median — and its count is pushed onto them either way, so the
window never depends on its own earlier verdicts. A truncated day moves `through` and nothing else.
A kept day extends each listed job's open run or starts it a new one, updates its reading, closes the
open run of every job it does not list on the previous `seen`, and becomes the new `seen`.

**A row whose job number the feed garbled is matched, not trusted.** A job number is nine digits
(after dropping a trailing `(BIS)`) or a DOB NOW number like `M12345678-I1`; on 2026-10-22 the feed
started writing `METAL & WOOD`, another column's value, into job 302585815's. Such a row is kept apart
rather than keyed by its job number, since two of them would collide, and stands for the one job in
the file with the same BIN, house number, street and first permit date that the day lists under no
number of its own and no earlier garbled row has claimed. No such job, or more than one, and the row
is dropped with one line in the log saying how many matched and what the row said. A permit first seen
garbled is therefore dropped too: there is nothing for it to match.

**The client merges runs on the fly.** The sheds standing on day `D` come from a scan over every job:
runs no more than `MERGE_TOLERANCE_DAYS` (14) apart join into one stretch, and the stretch holding `D`
is the shed. The last stretch stays open — standing on every later day too — while `seen` minus its
last day is under 14, since a reappearance could still lengthen it; the feed drops and re-adds 40-70
permits a day around a renewal, so about 500 of the sheds standing on `seen` are ones that day's
snapshot happens not to carry. Each query copies the spans it returns before resolving their keys to
edges, so no query sees another's edge ids. Coverage per edge is the sum of `t1 - t0` over its spans,
clamped to 1: concurrent permits overlap, and about a tenth of the touched edges are covered past their
own length before the clamp.

`components/shed-layer.svelte` draws the standing set as **lines on the paths**: a span becomes the
stretch of its edge's own baked polyline between `t0` and `t1`, `src/tiles/shed-strokes.ts` chains a
shed's spans into one polyline per chain, and the line is stroked at a pixel width set by the zoom
(the street-score lines' curve) with round joins — round too at an end standing on a node, and cut
square at one that stops mid-block. A span end within 6 m of its corner's node is drawn on to the
node when the same shed has exactly one other end facing it within 6 m, which closes the notch the
frontage rule leaves at a wrapped corner without moving a span (DESIGN.md, "Shelter is drawn on the
path"). Chains are packed per day into `PathStrokes` (`src/tiles/path-strokes.ts`) — float32 offsets
from one origin, with the same grid index the decks use. The main thread, which holds the graph,
turns the day's chains into one GeoJSON source (`strokesGeoJson`, about 6 ms for a day's 10,000
lines and round ends), which MapLibre's own worker tiles, so a day change is one `setData`. Below z14 the width stops
following the curve and holds the ground it covers at z14 instead, halving with each level out, and
below z11 the layer is not drawn: a borough's sheds at a fixed pixel width are a solid block. The date comes from the
route-time store, which is why the date picker reaches back to the file's first day, 2026-03-02.

`src/tiles/shed-decks.ts` still turns a chain of spans into the POLYGON the deck covers, now for the
shade overlay alone, which casts each deck's shadow from it (`castSheds`). The band's two edges are
the polyline offset to the curb, a fixed `sidewalkInsetMeters − 0.3` toward the roadway, and to the
building, the span's own measured depth beyond that. The ring walks out along the building edge and
back along the curb edge, and a corner is where the two offset lines cross, which mitres it by
construction and lets one deck narrow from an avenue onto a side street. Where two offset lines meet
more than twice the deck's depth out, or are parallel at different offsets, the corner is cut square
across both edges instead: a chamfer at a hairpin, and the step across a change of depth. Its chains
join only spans that end exactly on a node, as they always did, so the shadows are unchanged.

`shed_coverage` (`crates/core/src/sheds.rs`) turns the standing set into one per-edge byte on the same
0-254 ceiling the graph's own attributes use — the share of the edge standing under a deck — which
three cost terms read. A placement's confidence is not one of the inputs: it stays in the file as
a diagnostic, but nothing in the client weights by it, because being unsure whether a deck is there is
a reason to steer clear of it rather than to discount it.

- **Shade.** A deck is opaque, so its share of the edge is shaded whatever the sun is doing:
  `1 - (1 - bakedShade)(1 - shed)`, written on the signed attribute as `attr(1 - shed) - shed*i` for
  the field's sun strength `i`. Composited, not summed — a shed inside a building's shadow cannot
  push the attribute past fully shaded. What `shed` is falls off as the sun slides the deck's shadow
  sideways off the pavement it stands over, and it is the edge's own DEPTH that decides how fast —
  the mean of its spans', weighted by the length each covers, so a 6 m avenue deck holds its shade to
  a lower sun than a 2.5 m side-street one and the router and the map agree on which. Depth reaches
  nothing else: shelter is a roof either over you or not, and the avoid penalty is charged per decked
  meter of LENGTH.
- **Shelter**, a slider of its own, for rain: `shed + rainTau*directCanopy*(1 - shed)`, with `rainTau`
  0.35 in leaf and 0.15 leaf-off (`src/shade/phenology.ts`, the light curve's shape and its own
  endpoints). The curve is the city's: one whose `City.evergreen` is set (`src/cities.ts`, the Bay
  Area) holds 0.35 all year, and the Tree cover layer is drawn at that number as its opacity, unscaled. Both terms are length fractions, so this is a union of coverage, not a stack of
  opacities. Labeled a preference, and shown without a percentage: the deck half is solid, the tree
  half is extrapolated from about four studied trees.
- **Avoid**, a toggle: the decked share is priced at an undiscounted meter plus `SHED_AVOID_PENALTY`
  (20) extra walked meters per meter of deck. Per meter rather than per edge, because a shed over a
  tenth of an edge must not price the whole of it, and finite rather than infeasible, so a start or
  destination under scaffolding stays routable. The two terms above are *not* switched off by it: a
  deck you were told to avoid still shelters and still shades the ground it stands over, and the route
  summary reports it that way. The penalty is what has to dominate what they earn — the flat meter
  alone does not, since the shade axis and the highway penalty can both push a multiplier above 1.

#### Keeping it current — the daily commit

The DOB publishes a new snapshot every morning, so this is the one artifact rebuilt by a job rather
than by a deploy. `.github/workflows/daily.yml` runs `bun run update-sheds` at 15:00 UTC, which reads
each shed city's committed `sheds.tsv` out of the checkout, advances it, and pushes one ordinary
commit to `main` alongside the day's ferry and transit timetables. Those two steps and the commit run
even when the shed step fails, so a bad day in the DOB feed costs the map a day of sheds and nothing
else. `build.yml`'s push trigger ignores `public/sheds/**`, so that commit does not fire a lint+test
run; `paths-ignore` is not on the `pull_request` trigger, so a person editing the pipeline still gets
one. The push is never forced — not even `--force-with-lease`, whose lease is checked against the tip
this checkout fetched, which is exactly the human push it would be overwriting. A rejected push
re-reads `main`, re-stages the same files on the new tip and commits again, up to three times;
nothing else is ever staged, so there is nothing for a retry to conflict with.

That commit is what the client reads. It fetches
`raw.githubusercontent.com/hafacc/scenic-route/main/public/sheds/<city>/sheds.tsv` — `raw` serves any
branch with `access-control-allow-origin: *`, gzip, an etag, a five-minute cache and range requests —
**so the scaffolding on the map is as fresh as the job, not as the last deploy**, which matters
because Pages ships on `workflow_dispatch` only. A dev server reads its own `public/sheds/` instead,
as it does every other artifact; `NEXT_PUBLIC_SHED_BASE` overrides the base either way. Set
`SHED_FILE` to point the *job* at another copy — a path, or a URL to read one over HTTP.

**Nothing shed-related is in Git LFS and none of it may ever be.** LFS keeps every rewrite whole and
charges the account for each; packed git stores a day as its delta, which is why the file is
committed at all — and why it is committed under `public/` rather than beside the LFS directories in
`data/`.

**A format bump is a conversion of the committed file.** The file is rewritten outside any deploy, so
the client and the file are versioned independently, and a `version` bump breaks both directions at
once: the new reader rejects the file the job last committed, and the new `update-sheds` rejects it
too. Since the file is the archive, the move is a one-off rewrite of it into the new version, commit,
then deploy; `build-sheds-from-feed` would only do as long as the feed still reaches the file's first
day.

**The job keeps nothing of its own between runs.** The file's `through`, `seen` and `counts` are the
whole of the walk's state, its lines are the whole of what it knows about each job, and the DOB's CSV
history says what stood on every day since — so the update is the file plus the snapshots after
`through`, with no side file and no clock.

**And it never assumes it ran yesterday.** Cron is best-effort, a scheduled workflow on a public repo
is switched off after sixty days of repository quiet, and a run can fail unnoticed for a week. So it
clones from a month before `through` — a commit's UTC stamp can fall after the New York day its CSV
claims — and applies every snapshot dated after it: one or thirty, the same code either way, the same
walk `build-sheds-from-feed` does from an empty file. Running after a month idle produces what running
every morning would have, running twice in a day writes the same bytes, and a chain of updates lands on
the bytes one walk over the whole feed writes however far back the chain started
(`src/routing/shed-update.test.ts`). Three properties of the rest of the pipeline are what let it be
this small:

- **The truncated-snapshot rule looks only backwards, and its window travels in the file.** A day is
  judged against the row counts of the 30 days judged *before* it, so its verdict is final the moment
  it is made and no later run can disagree with an earlier one about a day both have seen. Those 30
  counts are the `counts` line, so the run judges its first day exactly as a walk over the whole feed
  would.
- **Runs are never merged and placements never depend on a day.** A run only ever grows at its open
  end, and a job's spans are a function of its current reading, so nothing the job writes depends on
  where the chain of runs that produced the file started.
- **Spans are keyed by the graph's durable edge id.** A rebuilt graph invalidates no record, so
  nothing has to be stored in order to place anything again, and the job places only what is new.

The only thing it fetches fresh is the tax lot for a job the file has never placed or whose reading
the day changed — the day's new sheds and the few the feed corrected. One Socrata batch per dataset.

#### Refreshing the sources — the re-place rides with it

Everything the graph reads is a deliberate refresh, roughly annual: `.cache/` never expires on its
own, so a re-run reads whatever it read last time and only `--refresh` goes back to the network. The
mapping campaign is the reason to do it at all — OSM's sidewalk network tripled between 2022 and
2026, and the Bronx frontier is where the derived offsets are still standing in for pavement nobody
has mapped yet.

**Every refresh re-places the whole shed history, in the same push.** A span names its edge by a
durable key, but the ordinal in that key is a within-build disambiguator with no cross-build duty, so
a rebuilt graph is usually a rebuilt key space — which is why the file carries the hash of that key
space and why `shedsOn` resolves *nothing at all* against any graph that does not carry it. When the
OSM-primary sidewalk network landed, the committed artifact resolved 14,402 of 14,402 standing spans
against the graph it named and **0** against the new one.

The **key space** and not the graph's bytes, which the gate compared until 2026-08. Those carry an
f32 length per edge, and the geodesic and offset maths land a few of them a ulp apart between
macOS/aarch64 and the deploy's Linux/x86_64 — the same inputs, the same code, 95 stats agreeing to
the last digit but one (`osmSideKm` 15519.703943263898 against 15519.703943263896, two nanometers
over the whole city). An artifact placed by hand on a laptop could therefore never match a graph CI
built, and the deploy failed on a difference no shed can feel. Nothing in the key space is
float-derived, so it is bit-identical wherever it is computed.

What that does and does not cover. It covers a source segment that splits into a different number of
edges, or splits onto a different side, or disappears: ordinals are handed out 0..n-1 within a
`(source id, side)`, so any of those moves the set. It does **not** cover a rebuild that keeps every
key and moves the pavement under it — the same street re-digitized in place, or two edges of one
source swapping ordinals. That is what step 3 below is unconditional for: a refresh re-places the
whole history whether or not the gate would have fired, and the gate is the backstop for the refresh
someone forgot, not a license to skip one.

1. Re-fetch and commit the sources — `REFRESH=1 bun run build-tree-data:<city>`, plus whichever of
   `build-buildings`, `build-dining`, `build-landuse`, `build-openstreets` the refresh covers. A
   refresh that covers `build-buildings sf` runs `bun run build-east-bay-heights` **first** (and
   `build-buildings stl`, `bun run build-stl-heights`): the
   ingest refuses to start without the measurement it writes. These
   are LFS blobs: commit them with **git**, not `sl`, and push the objects (above).
2. `bun run build-tiles` — the graph, its `version.json` hashes, the SHDB bake and every pyramid.
3. `bun run build-sheds` — re-places every job in `sheds.tsv` against the new graph from its stored
   reading and the tax lots. Deterministic and disk-cached; it reads nothing from the DOB feed, so the
   runs the file holds survive it untouched.
4. Commit `public/sheds/<city>/` (plain git — **never** LFS) alongside the sources, one push.
5. `bun run check-sheds`, then dispatch the deploy.

`check-sheds` compares the key space of the graph `build-tiles` wrote against the one the committed
artifact names — recomputing it in TypeScript from the graph Rust wrote, so the two implementations
check each other on every deploy — and `.github/workflows/build.yml` runs it between `bun export` and
the Pages upload — so a refresh
that forgets step 3 fails its deploy instead of shipping a map with no scaffolding on it. Nothing
catches it earlier than that: a push or a PR builds no graph, so there is nothing there to compare
against.

Afterwards, three things say it worked: `check-sheds` passing in the deploy's own log, scaffolding
actually drawn on the deployed site (the client blanks silently, so this is the only visual check),
and the next morning's `daily.yml` run going green — `update-sheds` refuses a graph the file was not
placed against rather than re-stamping its `keySpace`, so a red run the day after a refresh means the
pairing, not the feed.

**And a push that forgets step 3 is caught before any of that.** `check-sheds` needs a graph, so it
can only run inside a deploy — by which time the artifact has been on `main`, and in front of the
client, for however long it took someone to dispatch one. So `bun run check-shed-inputs`
(`scripts/check-shed-inputs.ts`) runs on every push and pull request instead, over what the graph is
built *from* rather than the graph itself: the tiler stamps that in two halves,
`scripts/graph-inputs.ts` reads the two reports, `build-sheds` records them in
`public/sheds/<city>/inputs.json` beside the artifact it places, and the two are compared for every
city in `SHED_CITIES`. A change without a re-place fails the run and says which city and which half
moved.

### What the stamp covers, and why it is so small

It covers what can move a **durable key**, and nothing else. Not what can change the graph — the two
are very different sets. A shed span resolves through `(source id, side, ordinal)` and through
nothing else (`resolveSpans` is a set-membership lookup and consults no other field), so an input
that only writes a per-edge attribute *byte* cannot misplace a shed, because the edge it is written
onto was final before the bake ran. The set was 43 files once — every data blob on the chain plus the
whole tiler crate and `Cargo.lock` — and that cost a full re-place for an edit to `shade.rs`. The one
that provoked the narrowing touched `graph.rs`, went stale, and re-placed to a **byte-identical**
artifact.

**The data half** is three committed files per city, hashed as bytes. `tiler graph-inputs` reports
one stamp **per city**, and a city's `inputs.json` records its own alone — so a San Francisco
re-ingest, which cannot move a key New York's artifact resolves through, costs no re-place, and a
city with no sheds has nothing to go stale. New York's three:

| in | why |
| --- | --- |
| `data/streets/<city>.bin` | the source ids themselves (CSCL physicalid), and how each record is cut sets its ordinals |
| `data/paths/<city>.bin` | the same, for OSM way ids |
| `data/sidewalks/<city>.bin` | a mapped sidewalk matched to a street is keyed by that street, and `trim_derived` cuts the derived pavement out wherever one exists — so it decides which keys exist and how many edges a source is split across |

and everything else the graph pass reads is out, each for a reason that has to be refuted before it
goes back in:

| out | what it feeds | why it cannot move a key |
| --- | --- | --- |
| `data/ferries` | the KIND_FERRY edges | they carry `NO_SOURCE_ID`, and are appended after the walking sort and the node renumber onto nodes that already exist — `assign_ordinals` skips them and an append moves no earlier edge |
| `data/landmarks`, `data/art`, `data/highways` | one scenic attribute byte each | read at `graph.rs:3501-3535`, after the last `v2_edges.push`, over a `scenic::Network` built from the finished edges |
| `data/industrial` | one scenic attribute byte | read after the last `v2_edges.push` like the three above, but probed per meter against the lot polygons in `industrial.rs` rather than through a `scenic::Network` |
| `data/historic` | one scenic attribute byte | the same, sampled underfoot against the district polygons in `historic.rs` |
| `data/landuse`, `data/buildings`, `data/openstreets`, `data/dining` → `public/commercial-lines` | the commercial attribute byte | one more such byte, read at `graph.rs:3542`. the chunks and commercial passes are on this branch and nowhere else |
| `data/canopy` | the direct-canopy byte and the `CRUN` runs it is the share of, and the crowns of the SHDE bake | integrated along edge polylines that are already final |
| `data/buildings` + the shade params (`shade-schedule.ts`, `src/shade/sun.ts`) | the per-edge SHDE bake | it runs *after* `fs::write(&args.out)`; it cannot move a key in the file it is written beside |
| the DEM mosaic (`elevation.tiles`) | the per-edge ascent and descent bytes | sampled at `graph.rs:3627`, over those same finished edges |
| `data/land`, `data/trees` | the canopy and genus pyramids | nothing on the graph's chain reads either |

**Which of those three a city actually gets is in the stamp as well**, because a source withheld puts
no key in the space. That decision was TypeScript's for a while — the import closure of
`scripts/write-plan.ts` minus a list of leaves argued out — because it lived in code with no artifact
to point at. It has one now: the plan carries each city's resolved `sources` list, and
`tiler graph-inputs` digests that decision together with the oid of every file it names
(`key_space_stamp`, `crates/tiler/src/build.rs`). The three paths it hashes are built by the same
expressions the build hands to `graph::run` a few lines above, so a source that stops being handed
over cannot go unnoticed — and an edit to the script that reaches the same decision costs no
re-place, which the closure charged for. The per-city `alleys` flag rides along: it only gates the
whole-city invariants, so it steers no edge, but it is the plan's statement about what the network
*is* and a city flips it about once ever.

**What is deliberately not in it is the plan verbatim.** The data root, the manifest's own path and
the DEM's `.cache` tiles are all where a checkout happens to keep things, and a stamp that moved with
them could never be compared against one another machine recorded; each file enters as its path
*relative to the data root* instead. Nor are the manifest's bytes: all it contributes to the key
space is which streets and paths file each city names, and that is in the stamp — the graph's
sidewalk inset is a constant in `graph.rs`, not the manifest's `sidewalkInsetMeters`, which only
the chunks pass and `tiler ingest` read.

The guard needs a plan and cannot afford the one a build writes, so `bun run graph-inputs` runs
`write-plan.ts --key-space`: the same plan, to `.build/key-space-plan.json`, with the elevation block
left out. Resolving San Francisco's mosaic is a 1.77 GB download, and it describes a block the table
above rules out of the key space. It gets its own path so a plan with no DEM can never be mistaken
for one a build should render from.

**The code half is not the crate's source text.** `crates/tiler/**` and `Cargo.lock` are out of the
set entirely; in their place `tiler key-probe` runs the graph pipeline over
`crates/tiler/fixtures/key-probe/` — nine 0.01° slices of the real city, 268 KB of plain committed
bytes, 4,226 durable keys, 0.09 s — and the stamp records the `keyHash` it lands on. package.json
runs the probe (`bun run key-probe`) ahead of every script that needs it and it leaves its report at
`.build/key-probe.json`; `scripts/graph-inputs.ts` reads that file, and spawns nothing. That is a stamp
of what the key assignment **does**, which is the only thing that separates a change to `graph.rs`
that moves keys from a comment in the same file that cannot. The probe skips the whole-city bounds
(alley reach, pavement cells, the existence gate's two shares); every one of them is held over a
city's population and says nothing about a fixture. Nothing else is skipped.

The fixture is real geometry and not a drawn network because what the probe must be sensitive to is
the pipeline's *near-threshold* decisions, and only real data has them in quantity. Measured, one
constant at a time:

| perturbation | probe |
| --- | --- |
| `MERGE_RADIUS_METERS` 1.0 → 1.05 | fires |
| `SIDEWALK_INSET_METERS` 2.0 → 2.05 | fires |
| `SEAM_RADIUS_METERS` (= the curb cut) 12.0 → 12.1 | fires |
| `SEAM_LINK_METERS` 20.0 → 20.5 | fires |
| `SPLIT_MERGE_METERS` 2.0 → 2.05 / → 2.2 | silent / fires |
| `SHORT_CHORD_METERS` 10.0 → 10.5 / → 40.0 | silent / fires |
| `PRUNE_DEVIATION_UNITS`, `SUPPRESSION_SLACK`, `SEAM_REPAIR_METERS`, `GRID_METERS`, at any size | silent, and correctly: interior vertices, suppressed crossings, repair links and an index bucket size are all either not edges or not keyed |

**The hole this leaves**, stated plainly: a threshold nudge too small to change any decision *in the
fixture* while changing one somewhere in the city passes the gate silently. `SHORT_CHORD_METERS`
10.0 → 10.5 is a real example — no street in the fixture has a whole-edge chord in that band. The
consequence is not a blank map: the change lands, and `check-sheds` — which compares the real graph's
key space, exactly — fails the next deploy with the same instruction. The land-time gate is the early
warning; `check-sheds` is the guarantee. Widening the fixture narrows the hole; widening the *stamp*
back to the crate's source text closes it only by charging a re-place for every comment.

It costs nothing on the fast path. Nearly every blob under `data/` is LFS-tracked, and what the
repository holds for those is a pointer whose oid *is* the sha256 of the object — so `input_oid`
hashes the pointer when it finds one and the bytes when it does not, which is also what makes the
plainly-committed `data/historic/*.bin` need no special case. Both kinds of checkout land on the same
stamp, and the
push/PR job keeps `lfs: false` and downloads not one byte to check this. The fixture is under `crates/`, which no `.gitattributes` rule reaches, so it arrives as
bytes; the probe builds the tiler in the **debug** profile, since the release profile is lto with one
codegen unit and the optimizer buys a 0.09 s run nothing. Both profiles give the fixture the same
key hash.

**The live map is blank between the push and the deploy.** The artifact is committed before the
deploy that catches the graph up, and the client fetches it off `main` while the graph comes from
Pages, so for that window the two disagree and every shed goes quiet — as does the daily job, which
refuses inside it and catches up the next day. Deploying first only moves the window and gives up the
guarantee that the end state is consistent; keep the two close together instead.

## Working offline: the service worker

`out/sw.js` is generated by `scripts/build-sw.ts` as the last step of `bun export`, after `vite build`
— it has to be, because the things it bakes in only exist once the export does: the hashed chunk
filenames of the app shell, the deploy's git sha, and a content hash of everything else it serves.
The committed `public/sw.js` is a stub that caches nothing and is what a dev server serves;
`vite build` copies it into `out/` and the generator overwrites it. Keeping the stub committed is
what lets the browser offer to install the app in development without a cache that could serve a
stale shell against a static export's hashed chunk names.

The worker owns **storage policy and nothing else**. It never decides what to fetch — the page asks
for exactly what it asks for today — so "cache what was asked for, bounded by the rules below" comes
out as "the city you are looking at, on the day you picked" without the worker ever learning which
city or which day that is.

That only holds for requests the worker sees, and on a first visit it sees none until it has
installed and claimed the page. So the page holds back the files a route cannot do without offline —
the graph and its version file, and the search and address files — until the worker controls it
(`afterControl` in `src/sw/control.ts`), and each is downloaded once, through the worker, and stored
then. The wait is the install, a couple of seconds for the 2 MB shell, and it ends early wherever no
worker will ever take the page: no support, an insecure origin, a refused registration, a failed
install, a forced reload. It is capped at ten seconds (`CONTROL_WAIT_MS`), past which the page
fetches as it would have and that visit's files are stored on the next one instead. A page that
loads already controlled does not wait at all.

Three caches: **`shell-<sha>`** (precached at install: the export, `_app/**`, the icons, the
manifest), named with the deploy's sha so every deploy starts a clean one, and **`routing`**
(`routing/**`, `addresses/**` and `search/**`, plus the two daily feeds) and **`overlay`**
(everything else the deploy serves), which outlive deploys. A deploy that rebuilt nothing must not
cost a re-download of both graphs and every tile, so the generator hashes the export's data in units
(`contentUnit` in `src/sw/policy.ts`: one city's graph, one shade bin of one city, one zoom of a
pyramid) and bakes the stamps in; on activate the worker compares them with the ones it stored last
time and deletes, from the caches and the ledger alike, only entries whose unit changed, appeared or
went away. Another host's files — the basemap, the daily feeds — carry no stamp and can change under
one URL, so every deploy still clears them. With no stored stamps — a first install, the sha-named
caches of old, a sweep cut short — it clears both caches instead, and a worker that starts to find
the stored stamps missing or not its own does the same before serving any data. Stamps vouch only
for what is fetched fresh, so a miss revalidates past the HTTP cache and the CDN (`no-cache`, which
costs a 304 when nothing changed), and a worker whose successor is installing or waiting stops
writing data, since the network may already be serving the next deploy. Routing is split from
overlay because the graph is the one artifact a walk in progress cannot do without, and a long scrub
through the clock must not be able to evict it. Anything the worker does not file — the basemap,
Firestore, auth — goes without `respondWith` at all, which leaves it behaving exactly as it would
with no worker installed.

Five rules carry the weight:

- **Only 200s are stored.** A 404 is a fact about the deploy — the shade pyramids are sparse on
  purpose, a caster chunk over water was never written — and storing one would freeze that fact past
  the deploy that changes it. It also keeps the page's own distinction intact: a 404 means "nothing
  here", a rejected fetch means "could not reach", and the layer badges and the shade slider are
  built on the two staying apart.
- **One day of shade.** A day is a *season* of the baked pyramids (`buckets.json` maps every bin to
  one). On any request naming a bin, the worker looks its season up and, if it differs from the
  season it has been keeping for that city, deletes every cached bin of the others across both the
  overlay and routing caches. Crossing a season boundary costs a re-download of what you look at.
- **The daily feeds are network-first.** `sheds/**`, `ferry-schedule/**` and `transit-schedule/**`
  are read from `raw.githubusercontent.com`, rewritten in place by a daily job rather than by a
  deploy; a stale timetable is worse than a slow one, so the cache is only what a walk falls back to
  when the network fails or stalls. A 404 is passed on as it is, since it means "no such feed".
- **A worker script is network-first, with a stored copy behind it.** The scripts are hashed files
  under `_app/immutable/workers/`, so a deploy takes the old ones off the network while tabs from
  before it are still open. Every one the network answers is stored in the shell cache, and that
  copy is what starts a worker offline or in a tab that has not yet reloaded into the new deploy.
  Without it the tile rasterizer never starts, and with it goes every overlay on the map.
- **Network-first waits three seconds, then answers from the copy.** A connected but stalled network
  (a captive portal, a dead zone with bars) neither answers nor fails, and a route waits on the
  routing worker's script and on the feeds. So when a copy is stored and the network has sent no
  response headers within `NETWORK_WAIT_MS` (`freshThenStored` in `src/sw/policy.ts`), the copy is
  served; the request carries on under `waitUntil` and is stored if it does answer, so a slow
  connection still refreshes the feed for next time. Three seconds because these are tiny scripts
  and feeds under 400 KB, whose headers a working connection sends well inside it, and a false alarm
  costs one stale read. With no copy there is nothing better to serve, so the network is waited on
  as before, and a body that stalls after its headers arrived is not caught.

Two caps bound the rest, at **128 MB** for routing and **1 GB** for overlay; the precached shell has
none, since losing a piece of it is the one thing that would stop the app opening at all. Both are
sized off what the artifacts actually weigh. Routing's realistic worst case is both cities loaded
with a day of shade each — New York's graph is 39.3 MB and San Francisco's 6.4 MB, plus about 15 MB
of routing shade bins between them, and about 12 MB more for the address and search files the box
answers from — so the cap is comfortably above what it can hold and the store never evicts in
practice. Overlay is sized so one city fits comfortably: New York walked over at
every zoom is about 400 MB — caster chunks 169 MB, one season of both display pyramids around 125 MB
city-wide, the canopy pyramid 48 MB, the genus field 37 MB — so a gigabyte leaves room to wander
without evicting ground still in use, and a second city's residue is what the cap eventually pushes
out. **A city's graph is never evicted at
all**, whatever the cap says: it is fetched once and read from memory for the rest of the session, so
its last-read time never moves and a least-recently-read sweep would take the one artifact a walk in
progress cannot do without, first. The
Cache API will not say how big a cache is, so `src/sw/ledger.ts` keeps the worker's own book in
IndexedDB — a row per response with its size and when it was last read, and a running total per
store updated in the same transaction as the rows, so the total cannot drift from what it sums. A put
that overruns the cap evicts least-recently-read first; a write the browser refuses for want of quota frees half
the store's cap and takes one more run at it, and only what actually landed is written down. Hits update the read time at most every ten minutes, because a pan is
dozens of hits and their bookkeeping must not land in a draw. The page asks for
`navigator.storage.persist()` — only the page can, the worker's StorageManager has no `persist` — and
a refusal costs nothing but evictability.

Deliberately **no `skipWaiting`** by default: a new deploy takes over when the last tab closes, or on
the installed app's next launch. A deploy while you are offline cannot strand you either — install
fails because the new shell cannot be fetched, so the old worker and its caches keep serving.

The cost of that is running one deploy behind for a session, so every deploy offers a way out: a
page controlled by a worker that finds a newer one parked in `waiting` shows a one-tap banner. Only
deploys count — the daily shed and timetable artifacts are read from `main` over
raw.githubusercontent.com and never change `sw.js`. The tap is the only path to `skipWaiting()`
there is — the worker skips its wait in answer to that message and nothing else, and the page
reloads on `controllerchange`, immediately, because the activation behind that hand-over deletes the
shell it is still lazily importing chunks out of. Dismissing the banner declines this offer only:
the parked worker still takes over at the next natural close, exactly as it would have.

Nothing would otherwise notice a deploy in an installed app that is resumed rather than navigated, so
the page calls `registration.update()` when it becomes visible, throttled to once every five minutes
(`UPDATE_CHECK_MS`) — flicking between apps is ordinary behavior and each check is a network
request.

The basemap is **not** cached, and will not be while it is CARTO's: their terms forbid it. Offline
today means overlays and routing over whatever the browser's own HTTP cache still holds. Swapping to
self-hosted vector tiles is a separate piece of work.

## Adding a city

The client does not change. It reads `src/tree-cover/manifest.json` and the tile pyramid;
another entry in the manifest is another `TileLayer` and another `GridLayer`, and the tiles
of two cities that share a low-zoom tile are painted into the same buffer rather than
overwriting each other.

What has to change is the ingest in `scripts/tree-data-fetch.ts`, which is currently one
hard-coded `CITY` constant plus four NYC-specific fetchers. A new city needs:

1. **A measured tree-canopy source** — polygons of the canopy footprint (NYC uses its 2017 LiDAR
   canopy). This *is* the cover field: without it `tiler ingest` has nothing to convolve and the
   map has no cover at all. A canopy height model to run `tiler ingest` against is optional: with
   none, every polygon keeps the 0 that reads as an unknown height.
2. **A tree inventory** — points, ideally with a standing/removed flag and a trunk diameter to
   size the crowns (without one, a city would need its own way to a crown radius). This feeds the
   **genus overlay**, not the cover. It is the part with no standard: every city publishes its own.
3. **A street centerline** — line geometry plus some road classification, so the non-walkable
   types can be dropped.
4. **A land mask** — a polygon to take the cover distribution over and to clip the canopy and OSM
   sources against (otherwise a bounding-box query pulls in the neighboring state's canopy and
   paths).
5. Its expected row counts, which the Socrata reader uses as a floor to catch a page the
   server quietly cut short.

The **OSM sources already work anywhere** — Overpass is queried by bounding box, not by
city. The estimator, the encoders and the tiler are all city-agnostic; only the source fetchers and
the crown allometry are not.

San Francisco is the second city, and what it took is in `scripts/sf.ts`. DataSF is a Socrata
deployment, so the reading is shared and most of the work was a field remap; three things were not,
and each is the kind of thing a third city should expect to hit:

- **The walkability filter has no counterpart.** CSCL has `rw_type`, one code per kind of way. SF's
  centerline has `classcode`, which is only a road hierarchy and says nothing about whether a person
  may walk. The field that does is `layer` — and it names the PAPER layers, streets that exist on
  the map and not on the ground. `PAPER_WATER` would have put walking edges out in the bay.
- **The width is published from the other side.** NYC gives a curb-to-curb `streetwidth` and the
  pavement is offset half of it. SF gives the width of the *sidewalk*, so the roadway is recovered
  as the right-of-way polygon's area over its centerline's length, less two sidewalks — a median of
  26 ft against New York's 30.
- **The survey is a table, not polygons.** The existence gate needs an authoritative per-side answer
  to "is there pavement here", because OSM's silence is ambiguous. NYC probes planimetric polygons;
  SF publishes a `side` column. So `sidewalks.ts` takes a `Survey` function and each city supplies
  its own.

And two traps worth stating plainly. The land mask must be the **shoreline-clipped** polygons, not
the county's legal boundary — San Francisco County reaches 45 km offshore to the Farallon Islands,
and `boxOf(land)` feeds the manifest bounds, every Overpass query and the whole tile plan. And a
tree register's coordinates are only as good as its geocoder: 55 SF street trees carry a placeholder
in the north Pacific, which is why the ingest land-clips the points before taking the city's bounds
over them.

### The Bay Area's second half: the East Bay

`sf` is San Francisco *and* the East Bay under one id, twelve kilometers of water apart and joined
only by the ferry edges `scripts/ferries.ts` builds — the arrangement Staten Island already has. The
id stays `sf`, because it names every artifact on disk, every service-worker cache key and every link
anyone has already shared; the *name* is "Bay Area", because the region is what this grows into and
the two halves it holds today are where it starts rather than what it is.

The East Bay half is seven contiguous bayshore municipalities — Albany, Berkeley, Emeryville,
Oakland, Piedmont, Alameda and San Leandro. They are a set rather than a list: one Alameda County
centerline and one county address file cover exactly them, so this is one ingest the way New York's
five boroughs are; Piedmont is an enclave that would otherwise leave a hole in the middle of Oakland;
and stopping at San Leandro keeps `boxOf(land)` on the built-up shore instead of carrying it over the
ridge to Livermore. Hayward and everything south of it, the Livermore Valley cities and the
unincorporated pockets below San Leandro are out — a later decision, not an oversight.

##### The mask is drawn round the area, not round the cities

The line is not the city limits. The shadiest ground in the region is the regional parkland along the
ridge above Oakland, and every acre of it is unincorporated, so seven city limits cut all of it off.
`EAST_BAY_PARKLANDS` in `scripts/alameda.ts` adds it back, from CPAD — the state's protected-areas
register, which records a park as the parcels it was assembled from.

**A park is admitted only where every layer this region offers reaches it**, and one layer decides it.
Canopy is fine everywhere in these hills: the ALCC height model is Alameda *and* Contra Costa, and it
reads 95–100% covered cells over the parks with crowns to 226 ft. The county centerline runs past its
own county line (287 segments over Redwood, most of them unincorporated); OSM has the trails (407 foot
ways); and every county address point in Redwood already carries one of the seven municipal codes, so
the address filter drops nothing and search gains no hole. **The ground is what decides.** The 2021
Alameda County lidar the terrain is read from stops at about the county line, nothing else stages a
1 m mosaic over these hills, and a park the flight missed would route as flat under a blank terrain
overlay with nothing in the build to say so — the missing-square guard cannot catch it, because the
squares *are* staged and merely hold nodata inside. Sampled at 400 interior points per park:

| park | 3DEP ground | verdict |
| --- | ---: | --- |
| Reinhardt Redwood Regional Park | **99.5%** | in |
| Roberts Regional Recreation Area | **100%** | in |
| Tilden Regional Park | 50.0% | out |
| Tilden Nature Area | 18.5% | out |
| Sibley Volcanic Regional Preserve | 14.5% | out |
| Huckleberry Botanic Regional Preserve | 16.0% | out |

Half of Tilden and five sixths of Sibley have no ground at all, which is why the two parks that
prompted this are the two it could not take. Anthony Chabot (88.2%) and Lake Chabot (83.8%) are out
for the same reason and one more: they are the first ground east of `boxOf(land)`, and taking them
would carry the whole tile plan over the ridge. Claremont Canyon, Leona Heights and Temescal all
measure 100% and are named nowhere, because Oakland's and Berkeley's limits already have them.

Roberts is in for the reason Piedmont is: it sits inside Redwood, and leaving it out would put a hole
in the park rather than a boundary around it.

Two cleanups make this arrive as ground rather than as geometry. CPAD's 61 holdings do not quite meet
each other, so the parkland is unioned on its own, its interior rings dropped and its specks under
1 ha discarded — three of them, the largest 1,724 m². And CPAD's park edge and the county's city edge
are the same line surveyed twice, leaving eleven gaps along it, the largest 25,491 m²; those are
filled. Neither touches water: the seven limits less the tidal polygons come out as four pieces with
**zero** interior rings, measured, so every hole in this mask is two sources disagreeing about a line.
The result is 226.85 km² of East Bay land becoming **234.54 km²** — 7.69 km² added — still four
polygons with no holes, and `boxOf(land)` unmoved to the digit, so no tile the plan cuts changes shape.

One layer does **not** follow the mask out there, and it is worth saying which. The building
footprints are clipped to Overture's outlines for the same seven municipalities and are read before
the mask exists, so the 26 structures inside these two parks — restrooms, a shed, a training center, a
car park, across 1,905 acres — are not read and cast no shade. The shade that matters in a redwood
forest is the canopy's, and that is measured.

Which brings the third trap, after the two above: **nobody publishes a shoreline-clipped boundary
here.** Alameda County's city limits are legal limits, and Oakland's, Berkeley's and Alameda's run
out over their tidelands as far as −122.347, most of the way to Yerba Buena Island. So the shoreline
is *subtracted* rather than read — Census TIGER areal hydrography, codes H2051 (bay, estuary, gulf or
sound) and H2053 (ocean), which between them are San Francisco Bay, the Oakland Estuary that
separates Alameda island from Oakland, San Leandro Bay and Sea Plane Harbor. Lakes and reservoirs
carry their own codes and are deliberately left in the land: Lake Merritt has no streets on it, and
punching it out would only add rings. Southern Marin needs no subtracting at all — Sausalito is
nearer the Ferry Building than San Leandro is, so the bounding rectangle reaches it, but no Marin
polygon is read, and it is absent for exactly the reason New Jersey is absent from New York.

#### The pedestrian network here is thinner, and that is the honest headline

Read this before trusting an East Bay route. The graph's per-side existence gate wants two
independent sources — OSM's own sidewalk ways, and the city's own survey — because OSM's silence is
ambiguous between a mapping gap and genuinely bare curb. **In the East Bay there is no municipal
survey at all.** Neither Alameda County nor Oakland's nor Berkeley's open-data portals publish one;
the searches that turned up New York's planimetric ROW polygons and San Francisco's 2014 Sidewalk
Widths study turn up damage service-requests here and nothing else. What stands in its place is
OSM's own `sidewalk=*` road tag ("The sidewalk tags on the road itself", above) — the same per-side
statement, from the same project as the ways, in the form this region actually uses. Because the
*ways* here are half mapped:

| place | OSM sidewalk ways | crossing ways | road ways | sidewalk : road |
| --- | ---: | ---: | ---: | ---: |
| San Francisco | 14,629 | 13,353 | 12,733 | **1.15** |
| Berkeley | 1,212 | 1,096 | 2,938 | **0.41** |
| Oakland | 3,248 | 3,212 | 10,009 | **0.32** |

Counted inside each place's OSM admin boundary on 2026-08-27, over the same way classes the SWLK and
STRT extracts use (`footway=sidewalk`, `footway=crossing`, and
`residential|primary|secondary|tertiary|unclassified|living_street` for the roads). Splitting
granularity varies between mappers, so the ratio is the number to read and not the raw counts. Only
Oakland and Berkeley were measured; Alameda, Albany, Emeryville, Piedmont and San Leandro were not,
and there is no reason to expect them to be better.

**The road tags are what the ways alone were missing here.** Over the East Bay's 2,709 km of
offsettable centerline — 5,418 km of side — they state 2,050 km of side paved (37.8%), 600 km bare
(11.1%), and leave 2,767 km (51.1%) unstated. Read into the per-side bits, that is the difference
between the first two rows below:

| region | both sides | one side | neither |
| --- | ---: | ---: | ---: |
| **East Bay**, ways only | 2,097 streets / 219 km (9.7%) | 1,297 / 150 km (6.0%) | 18,228 / 2,339 km (**84.3%**) |
| **East Bay**, ways + tags | 10,077 / 1,169 km (46.6%) | 1,877 / 220 km (8.7%) | 9,668 / 1,319 km (**44.7%**) |
| San Francisco, before | 12,016 / 1,400 km (82.0%) | 1,105 / 135 km (7.5%) | 1,524 / 198 km (10.4%) |
| San Francisco, after | 12,472 / 1,452 km (85.2%) | 1,152 / 141 km (7.9%) | 1,021 / 140 km (7.0%) |
| New York, before and after | 78,181 / 8,217 km (73.6%) | 16,688 / 1,372 km (15.7%) | 11,396 / 932 km (10.7%) |

San Francisco moves because the widths study has no row for about 6% of its segments and the tags
answer those; New York does not move at all — its polygon probe answers every side, so it never
reaches them, and its `STRT` record table came back byte-for-byte identical.

What is left is a real hole rather than an unread source: **44.7% of East Bay streets, 1,319 of its
2,709 km, still have no statement from anybody** — no drawn way, no tag. On those, a street is demoted to its centerline as a
path edge: never deleted, so you can still walk it, but the route is drawn down the middle of the
road rather than along a pavement, and nothing per-side (the shade bake, the tree cover, the shed
placement) has two sides to distinguish. Expect more of that here than in either existing city.

One reading is still deliberately not taken. `sidewalk=separate` — "the pavement is drawn as its own
way" — is 9,580 of the region's tag values, and reading it as an affirmative would take the East
Bay's paved sides from 37.8% to 45.6% of side-km. It is left as no statement because it is a pointer
at the drawn ways, which the mapped bits already read, and it points at nothing where the way was
never drawn.

**The existence gate's two build guards are now per region**, on the pattern of the ferry wait cap.
The region reads **0.357** dropped sidewalk km, down from 0.581 before the tags, and a
90th-percentile **0.84** demoted share over its 1,294 half-kilometer cells, down from 0.988. Both
guards were calibrated at 0.30 against two cities that have a municipal survey, and a region where
half the streets have no statement from anybody is the case they were never held against: what they
were catching here is the hole in OSM, not a bad build. So the Bay Area gets ceilings of its own —
**0.39** and **0.88**, just over what it measures rather than at a round number, so a real regression
still trips them — and the pair sit in `existence_ceilings` in `crates/tiler/src/graph.rs` with the
measured figures beside them. Compare a later build against 0.357 and 0.84, not against the
ceilings; OSM gaining sidewalk statements moves both down, so an upward move of any size is worth
opening. New York keeps 0.30 and is untouched: 0.144 dropped, 0.094 at the cell 90th percentile,
97.2% of alley km demoted, 25 phantom sidewalks, all to the digit what it read before. San
Francisco does NOT keep it — the widened region kept the `sf` id, so the city builds as part of the
Bay Area and is guarded by the region's looser pair. Its own streets are surveyed and would hold
0.30 easily; a regression confined to them could hide under 0.39 diluted by the East Bay's
coverage. Splitting the measurement per city is the fix if that ever matters.

**As built on 2026-08-30, over the widened mask**, the region reads **0.3576** dropped against its
0.39 ceiling and **0.8288** at the cell 90th percentile against 0.88, over 1,306 cells — the parkland
brought 12 more cells and moved neither guard, which is the answer you would want: 58.9 km of trail
is 58.9 km of walking surface nobody had to state the existence of. New York re-ran in the same build
and came back **byte-for-byte identical**, 0.1439 and 0.0935 against its unchanged 0.30, same
`keyHash` 8a852e58375bbe41. The figures written beside the constants in `graph.rs` are the
pre-widening pair the ceilings were set from; these are what ships.


### St. Louis

`stl` is the third region (`scripts/stl.ts`): the City of St. Louis, the county's central corridor
and East St. Louis across the river. Every layer comes from a different kind of source than the
first two regions', so each is worth a line.

**The mask.** The city limits, unioned with each St. Louis County municipality whose centroid lies
between 38.56 and 38.69 N and east of -90.43, plus Beverly Hills, Uplands Park, Velda City and Velda
Village Hills, which sit on the corridor's north edge with centroids just above the band. Every hole
the union leaves is filled (four unincorporated pieces on 2026-11-26), East St. Louis comes in as
TIGER place `1722255`, and TIGER's river polygons (`H3010`) are cut out. Two land polygons result.

**Streets.** Three sources, one id space: the city's `BASEMAP` layer (ids as published), the
county's centerlines outside the city (+100,000,000) and IDOT's functional-class roads in East St.
Louis (+200,000,000), each with interstates and ramps left out. Some city interstate pieces are filed
as `Road` rather than `Interstate`; the limited-access code `A10` and the `Interstate` name catch
them. The city gives right-of-way width, not pavement, so the roadway is the right-of-way less 24 ft
of sidewalk where the right-of-way is 40 ft or more; an alley's pavement is its right-of-way. The
county's layer is read whole rather than by envelope: with an envelope its pages come back a few rows
short, which the paging reads as the last page.

**Trees.** The city register has no genus field, only a free-typed common name — 665 distinct strings
on 2026-11-26, misspellings included — so `scripts/stl-genus.ts` maps each to a genus by hand, and the
fetch throws on a name the table lacks. Forest Park's and Tower Grove Park's inventories carry a real
genus field; the Missouri Botanical Garden's plant records (HabitGroup 7, trees) and Olivette's street
trees name each tree in Latin, read for its first word. Olivette's STATUS has no published domain; its
rows read 1 tree, 2 stump, 3 and 5 vacant planting site, so only 1 is kept, less the few marked
Vacancy. The Garden's trees under glass (the Climatron, the display houses, the greenhouses) are left
out. A row whose genus is blank, "unknown", "stump" or a vacant site is dropped, and a register row
of any kind within 3 m of one of those three inventories' trunks is the same tree, so the inventory's
row stands. Neither the Garden nor Tower Grove records a trunk diameter; their trees take the 7 in
median. 96,416 register trees, 14,200 Forest Park, 6,767 Tower Grove, 4,090 Garden and 2,478 Olivette
trees, and 37,744 OSM trees; 75.7% of the region's trees and 77.2% of the city's carry a genus. Top
genera: Acer 22,473, Quercus 17,668, Pyrus 5,930, Ulmus 5,677.

**Canopy.** No one publishes canopy polygons here, so the East Bay route applies: EPA EnviroAtlas's
1 m land cover (classes 40, tree, and 91, woody wetland) is traced in 256 m blocks, cut to land:
290,414 polygons, 106.8 km². Mean cover over the land is 31.7%; over the city alone it is 20.2%,
the leafy county corridor making up the difference. The crown heights are Meta and WRI's global
canopy height map, in web mercator, resampled nearest-neighbor into float32 UTM 15N tiles under
`.cache/stl-chm/`, written only for blocks holding canopy on land (5,455 tiles).

**The sidewalk survey.** MSD maps public sidewalks (`IGDS_LAYER='PUBSIDEWALK'`) across the city and
county as one line per sidewalk. Each street is probed every 15 m on each side: from the assumed
sidewalk center, the nearest parallel line on that side, measured along the normal. A side is paved
when half its probes find a line within 4 m; the signed misses cluster within 3 m and the tail past
that is flat at about 1% a meter (`bun run scripts/stl.ts` prints the histograms). Alleys are bare
whatever their probes reach, and East St. Louis is unstated, left to OSM. Paved side-km: 67% of
city streets with a recorded width, 51% of those without, and 36% in the county corridor, whose
suburbs are largely without sidewalks.

**The existence gate's bounds are per region here too**, and St. Louis needs all four. It measures
54.0% of derived sidewalk km dropped and a 0.803 p90 cell demoted share — the county corridor's
missing sidewalks and 937 km of alley, whose sides count in the denominator. 90.9% of alley km
demotes, under the 95% floor: 8% of alley km runs within reach of an arterial's OSM sidewalk, which
the OSM match then credits to the alley. And the alley-mouth walk counts only OSM-drawn sidewalk ways
as pavement, which OSM draws on a fifth of the streets here, so its p90 is 262 m against New York's
120 m bound. The ceilings in `scripts/write-plan.ts` sit just past those four measurements.

**Elevation.** USGS 3DEP staged 1 m DEMs: `MO_SaintLouis_2017` and, for East St. Louis,
`IL_HicksDome_FluorsparDistrict_2019_D19`. Both are staged in UTM 15N, Illinois included, so no
zone-16 projection is needed. Tile `x74y430` carries one LZW chunk with no end code; the DEM reader
leaves such a chunk as nodata for the hole fill rather than failing the tile. Tile `x74y429` holds
about 2,000 cells reading near 0 m on the riverfront by the McKinley Bridge, an upstream artifact.

**Landmarks, districts and murals** (`scripts/stl-heritage.ts`, `scripts/historic.ts`). Three
registers list landmarks: the city's (127 city landmarks, 15 National Historic Landmarks and 370
National Register sites), the county's (238, 17 marked demolished and left out) and, for East St.
Louis, the National Park Service's National Register points, whose `City` is spelled both "East St.
Louis" and "East Saint Louis". The city files many buildings twice, once per designation, and
shortens or lengthens the name between them ("Campbell House"/"Robert G. Campbell House"), so a
point is the same site as an earlier one when it lies within 40 m and every distinctive word of the
shorter name is in the longer; "building", "house", "company" and the like don't count. A respelled
pair ("Covent"/"Convent of the Sisters of St. Joseph") stays two points: matching on any one shared
word merged distinct neighbors. National landmarks are read
first, then city landmarks, then the National Register, so the first name kept is the more curated.
On 2026-11-26: 454 of the city's 512 (54 duplicates, 4 off land), 92 of the county's 221 standing
(129 lie outside the corridor) and all 5 of East St. Louis's, 551 in all. The county's 18 districts
include 9 landmark subdivisions (Ames Place, Carrswold, Webster Park …); the format has no district
type, so they are drawn as districts. Ferguson's and Florissant's fall outside the corridor, leaving
125 with the city's 109. The Regional Arts Commission's 28 murals join OSM's 539 works, 20 of which
sit within 30 m of a mural and drop; an untitled mural is named for its artist.

**Not yet here:** buildings (`data/buildings/stl.bin` is empty), search, addresses and places.
