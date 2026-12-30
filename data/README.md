# The committed sources

Build *inputs*, not build output: `web/scripts/tree-data-fetch.ts` writes them from the upstream
sources, and `scripts/build-tiles` renders them into the tiles and chunks the client actually
fetches. None of these files is ever served to a browser. Layouts are documented in
`web/scripts/README.md`.

| file | what | source |
| --- | --- | --- |
| `trees/nyc.bin` | 925,338 tree points (899,394 standing ForMS street trees + 25,944 OSM `natural=tree`), each with its crown and genus — the genus overlay | NYC ForMS "Forestry Tree Points" (`hn5i-inap`) + **OpenStreetMap** |
| `pollen/nyc.bin`, `pollen/sf.bin`, `pollen/stl.bin`, `pollen/phl.bin` | 892,698 / 240,313 / 122,310 / 150,212 inventory trees with a genus, each with its crown, its pollen slot (a named wind-pollinated genus, "other wind-pollinated", or none) and a relative pollen emission from its crown area — the pollen map's and pollen routing's source; build-only, written by `bun run build-pollen-sources` | the same tree inventories as `trees/<id>.bin`, without the OSM trees (they carry no genus) |
| `streets/nyc.bin` | the walkable street network, with the canopy cover at every vertex and, per side, whether OSM maps a sidewalk there and whether the planimetric layer paves it | NYC CSCL street centerline (`inkn-q76z`) + NYC planimetric SIDEWALK polygons (`52n9-sdep`) + **OpenStreetMap** |
| `land/nyc.bin` | shoreline-clipped borough boundaries | NYC borough boundaries (`gthc-hcne`) |
| `canopy/nyc.bin` | measured 2017 LiDAR tree-canopy polygons — the cover source | NYC OTI / NYC Parks |
| `paths/nyc.bin` | OSM pedestrian/park ways (footway, path, greenway, steps…), park drives (roads closed to through motor traffic) and cemetery lanes, with the canopy cover at every vertex | **OpenStreetMap** |
| `sidewalks/nyc.bin` | the OSM ways describing a street's own pavement — `footway=sidewalk`, `footway=crossing`, `footway=traffic_island` — the set the paths extract excludes | **OpenStreetMap** |
| `ferries/nyc.bin` | the time-independent ferry graph (stops, crossings, per-segment crossing+wait time and drawing geometry) — OSM- and canopy-independent | NYC DOT Staten Island Ferry GTFS + NYC Ferry (Hornblower) GTFS |
| `ferries/siferry-gtfs.zip`, `ferries/nycferry-gtfs.zip` | the two raw GTFS feeds, frozen so a later time-of-day pass can re-derive from the exact feeds a build read | NYC DOT + NYC Ferry (Hornblower) |
| `subway/nyc.bin` | the 29 subway route lines (28 subway routes + the Staten Island Railway) with the color, bullet-text color and both names the MTA publishes for each, and the 496 stations with the routes calling at each — drawn only, read by no routing input | MTA subway GTFS (`rrgtfsfeeds.s3.amazonaws.com/gtfs_subway.zip`) |
| `subway/sf.bin` | San Francisco's 14 rail lines — Muni's six Metro lines, the F historic streetcar and the three cable cars, plus the four BART lines that run through the city — as 42 polylines clipped to the city's land, with each agency's own colors and names, and the 268 stations with the routes calling at each; the same `SBWY` layout as `subway/nyc.bin`, drawn only, read by no routing input | SFMTA Muni GTFS (`muni-gtfs.apps.sfmta.com`) + BART GTFS (`bart.gov/dev/schedules`) |
| `landmarks/nyc.bin` | ~1,530 designated landmark sites (points) — the "passes a landmark" routing discount | NYC LPC Individual Landmark Sites (`buis-pvji`) |
| `art/nyc.bin` | public-art points (murals, sculpture, installations) — the "passes public art" routing discount | NYC PDC Outdoor Public Art Inventory (`2pg3-gcaa`) + **OpenStreetMap** (`tourism=artwork`) |
| `highways/nyc.bin` | big roads (motorway through tertiary, ramps folded in) and above-ground rail as polylines, each with a class byte and a severity byte — the road/rail proximity *penalty*, weighted by each road's traffic count | **OpenStreetMap** + FHWA HPMS 2024 (AADT) |
| `buildings/nyc.bin` | 867,920 building footprints, each with its roof height and base (ground) elevation — the source for the future building-shade factor (not yet read by routing) | NYC Building Footprints (`5zhs-2jue`) |
| `landuse/nyc.bin` | 788,591 tax lots, each tagged with its land-use class (1-3 residential, 4 mixed, 5 commercial) — the commercial-vs-residential signal for the "commercial area" overlay | NYC PLUTO (`64uk-42ks`) |
| `dining/nyc.bin` | outdoor-dining points (licensed sidewalk/roadway cafés + OSM `outdoor_seating`) — a "cute" signal for the commercial overlay | NYC Dining Out (`fpeh-f7ci`) + **OpenStreetMap** |
| `openstreets/nyc.bin` | non-school Open Streets corridors, sampled every ~10 m along each — a "cute" signal for the commercial overlay | NYC DOT Open Streets (`uiay-nctu`) |
| `trees/stl.bin` | 161,676 tree points — 96,416 standing trees from the City of St. Louis register, 14,200 from the Forest Park inventory, 6,767 from Tower Grove Park's, 4,090 outdoor trees from the Missouri Botanical Garden's plant records, 2,478 from Olivette's street tree inventory and 37,744 OSM `natural=tree` — each with its crown and genus | City of St. Louis Forestry (`CITY_TREES.geojson`, `FORESTRY/FORESTRY_TREES/MapServer/4`), Tower Grove Park (`TowerGroveParkTreesAll_WFL`), Missouri Botanical Garden (`MBG/MBG_Plants_view_only`), City of Olivette (`Street_Tree_Inventory`) + **OpenStreetMap** |
| `streets/stl.bin` | 31,628 street segments — the city's, the county corridor's and East St. Louis's — with the canopy cover at every vertex and the per-side sidewalk bits; the survey bits come from MSD's public sidewalk lines | City of St. Louis `BASEMAP/MapServer/0`, St. Louis County `OpenData/FeatureServer/1`, IDOT functional class roads, MSD `Sidewalks/FeatureServer/0` + **OpenStreetMap** |
| `land/stl.bin` | the city, the county's central corridor and East St. Louis, less the rivers | City of St. Louis city limits, St. Louis County municipalities, US Census TIGER |
| `canopy/stl.bin` | 290,414 canopy polygons (106.8 km²) traced from a 1 m land-cover raster, with their heights | US EPA EnviroAtlas St. Louis land cover; heights from Meta and WRI's canopy height map (CC BY 4.0) |
| `paths/stl.bin`, `sidewalks/stl.bin`, `highways/stl.bin` | as for New York | **OpenStreetMap** |
| `landmarks/stl.bin` | 551 designated sites — 454 from the city's register (city landmarks, National Historic Landmarks and National Register sites), 92 of the county's standing landmarks and 5 National Register sites in East St. Louis, one point per building where two registers list it | City of St. Louis `PDA/Historic_Landmarks/FeatureServer/3`, St. Louis County `County_Landmarks`, National Park Service National Register points |
| `art/stl.bin` | 547 public-art points: the city's 28 murals and 519 OSM works | St. Louis Regional Arts Commission murals (`CDA/RAC_Murals/MapServer/14`) + **OpenStreetMap** |
| `historic/stl.bin` | 125 historic districts (109 in the city, 16 in the county corridor) dissolved to 79 polygons; committed plainly, not in LFS | City of St. Louis `PDA/Historic_Districts/MapServer/0`, St. Louis County `County_Landmarks_-_Districts_and_Subdivisions` |
| `buildings/stl.bin` | 181,344 building footprints, each with its roof height and base elevation — 99,540 from the city's own layer, 72,695 from the county corridor and 9,131 from East St. Louis — the walls building shade is cast from | City of St. Louis `BASEMAP/MapServer/3` + Overture footprints (ODbL), heights measured from USGS 3DEP LiDAR |
| `trees/phl.bin` | 154,204 tree points — 150,212 from the city's 2026 inventory and 3,992 OSM `natural=tree` — each with its crown and genus; Upper Darby's and Camden's are OSM's | Philadelphia Parks & Recreation (`ppr_tree_inventory_2026`) + **OpenStreetMap** |
| `streets/phl.bin` | 45,626 street segments — the city's, Upper Darby's and Camden's — with the canopy cover at every vertex and the per-side sidewalk bits; the survey bits come from DVRPC's sidewalk lines | City of Philadelphia `Street_Centerline` and `Curbs`, PennDOT local and state roads, New Jersey `Tran_road`, DVRPC `pedestriannetwork_lines` + **OpenStreetMap** |
| `land/phl.bin` | the city, Upper Darby with Millbourne and East Lansdowne, and Camden, less the rivers | City of Philadelphia `City_Limits`, US Census TIGER |
| `canopy/phl.bin` | 304,871 canopy polygons (80.8 km²) traced from the city's 2018 canopy polygons and, beyond it, a 1 m land-cover raster, with their heights | City of Philadelphia `TreeCanopyChange_2008_2018`, US EPA EnviroAtlas Philadelphia land cover; heights from Meta and WRI's canopy height map (CC BY 4.0) |
| `paths/phl.bin`, `sidewalks/phl.bin`, `highways/phl.bin` | as for New York | **OpenStreetMap** |
| `landmarks/phl.bin` | 533 National Register sites | National Park Service National Register points (CC BY 4.0) |
| `art/phl.bin` | 709 public-art points: 426 from the city's two inventories and 283 OSM works | City of Philadelphia `Percent_for_Art_Public`, `PPR_Art_Monuments_point` + **OpenStreetMap** |
| `historic/phl.bin` | 45 local historic districts dissolved to 334 polygons; committed plainly, not in LFS | City of Philadelphia `HistoricDistricts_Local` |
| `industrial/phl.bin` | 7,124 industrial lots | City of Philadelphia `Land_Use` (2023), DVRPC land use (2023) |
| `buildings/phl.bin` | 574,354 building footprints with their roof heights — 545,848 the city's, 17,143 Upper Darby's and 11,363 Camden's | City of Philadelphia `LI_BUILDING_FOOTPRINTS`, DVRPC 2015 structures, and Overture footprints (ODbL) with heights measured from USGS 3DEP LiDAR |
| `landuse/phl.bin` | 540,799 lots, each tagged with New York's land-use class | City of Philadelphia `Land_Use` (2023) |
| `dining/phl.bin` | 430 outdoor-dining points: 325 active licenses, moved onto their address's street, and 105 OSM `outdoor_seating` | City of Philadelphia `SidewalkCafes_and_Streeteries_Public` + **OpenStreetMap** |
| `subway/phl.bin`, `transit/phl.bin` | SEPTA's L, B, T, G, D and M lines and PATCO, drawn and timed whole: 14 routes | SEPTA GTFS, PATCO GTFS, entrances + **OpenStreetMap** |

All of these are tracked in **Git LFS** (see `.gitattributes`).

The sidewalk-shed artifact is **not** here and nothing under `data/` feeds it: it is derived output,
rewritten daily by a job that publishes it to the data bucket (`web/scripts/README.md` documents it),
as are the timetables and the search files. None of them is in git, and **none may ever go in LFS** —
LFS keeps every rewrite whole, so a megabyte a day costs ~400 MB of quota a year. `bun run
pull-feeds` fetches the live copies into `web/public/`.

> **`sl commit` does not run git-lfs clean filters.** It commits the raw multi-megabyte blob and
> says nothing. Commit these with `git commit`, then `git lfs push --object-id origin <oid>`.

## Licensing

The code in this repository is MIT. The data here is not all MIT, and the difference matters.

**`paths/nyc.bin` is derived from OpenStreetMap and is therefore licensed under the
[ODbL 1.0](https://opendatacommons.org/licenses/odbl/1-0/)**, © OpenStreetMap contributors. It is an
extract of OSM geometry — a *Derivative Database* in ODbL's terms — so its share-alike clause applies
to it: reuse it, and what you build from it stays open under the same terms. `trees/nyc.bin` also
folds in OSM `natural=tree` points alongside the NYC ForMS census, so the same ODbL terms reach it.
The same reaches **`sidewalks/nyc.bin`** (OSM sidewalk, crossing and traffic-island ways extracted
wholesale), **`art/nyc.bin`** (which folds in OSM `tourism=artwork`), **`highways/nyc.bin`**
(highways and rail extracted wholesale from OSM), and **`dining/nyc.bin`** (which folds in OSM
`outdoor_seating`). It reaches **`streets/nyc.bin`** too, for four bits a record: CSCL's own
geometry carries no OSM, but the per-side "OSM maps a sidewalk here" bits are derived from the
sidewalk extract, and this repository's line has been to let share-alike follow the derivation
rather than argue de-minimis. In `streets/sf.bin` the other two bits reach OSM as well, since the
East Bay's "a survey says there is pavement here" bits come from OSM's `sidewalk=*` road tags rather
than from a municipal survey — the same line, drawn the same way.

`landmarks/nyc.bin`, `buildings/nyc.bin`, `landuse/nyc.bin`, and `openstreets/nyc.bin` are pure
**NYC Open Data** (no OSM), so they carry no share-alike obligation — see below.

`subway/sf.bin` carries no OSM either, and its two feeds are licensed rather than merely published.
**BART**'s GTFS is public with no restriction. **SFMTA**'s comes with a license agreement in the zip
that permits redistribution and derived works, forbids using Muni's or the City's trademarks, logos
and maps, and requires every derivative to bear this notice:

> Reproduced with permission granted by the City and County of San Francisco. The information has
> been provided by means of a nonexclusive, limited, and revocable license granted by the City and
> County of San Francisco.
>
> The City and County of San Francisco does not guarantee the accuracy, adequacy, completeness or
> usefulness of any information. The City and County of San Francisco provides this information "as
> is," without warranty of any kind, express or implied, including but not limited to warranties of
> merchantability or fitness for a particular purpose, and assumes no responsibility for anyone's use
> of the information.

What the file carries is the feed's own route colors, names, shapes and stop positions — data, not
Muni's map or wordmark — so the trademark clause bites on how the overlay is *drawn* and named, not
on the ingest.

The rendered map is a different matter. Tiles and street chunks are *Produced Works*, which ODbL
covers with attribution alone — which the app gives, in the map's attribution control.

The **ferry** sources are not from OSM. The **Staten Island Ferry** feed is NYC DOT's, published on
NYC Open Data terms (Local Law 11 of 2012, no usage restriction). The **NYC Ferry** feed (operated
by Hornblower for NYCEDC, served through Connexionz) ships with **no explicit license** in the feed —
it is a public GTFS feed published for consumption by transit apps; there is no share-alike clause,
and the app attributes "NYC Ferry" as a courtesy. `ferries/nyc.bin` mixes the two, so it inherits
neither OSM's ODbL nor any restriction.

`trees/berkeley-trees.json.gz` is not an artifact but a **frozen source**: a copy of Berkeley's
`Trees_Test` ArcGIS layer, 46,732 rows of longitude, latitude, species and trunk diameter, taken
because the layer is an unmaintained staging table nobody should build on. `web/scripts/README.md`
explains it; `bun run scripts/east-bay-trees.ts --snapshot` rewrites it. It is deliberately **not**
in LFS — it is under a megabyte and written once.

`canopy/sf.bin` holds two surveys: San Francisco's own 2013 Urban Forest Plan canopy analysis, from
DataSF, and the East Bay's, traced from the **Alameda and Contra Costa 1-meter lidar canopy height
model** (East Bay Regional Parks / CAL FIRE / USGS / Tukman Geospatial). The latter is **public
domain** — Pacific Veg Map, which publishes it, states that "all of the map data accessible via this
site is in the public domain and is freely accessible to all" — so it carries no share-alike
obligation and the credit in the About dialog is a courtesy.

The St. Louis files mix three kinds of terms. The **canopy heights** in `canopy/stl.bin` come from
Meta and the World Resources Institute's High Resolution Canopy Height Maps, **CC BY 4.0**, so their
credit in the About dialog is a license condition. The canopy footprint is US EPA EnviroAtlas's,
federal and public domain. The City of St. Louis, St. Louis County, the Metropolitan St. Louis
Sewer District, the City of Olivette, the Missouri Botanical Garden and Tower Grove Park publish their
layers with **no stated license at all**, so the credit given to each
is a courtesy, and the terms are unsettled rather than open. East St. Louis's landmarks are the
National Park Service's National Register points, federal and public domain. The OSM-derived files and bits follow
the ODbL as above.

The Philadelphia files mix five. The **canopy heights** and the **National Register points** are **CC BY
4.0**, so their credits in the About dialog are license conditions. The EPA's land cover, the USGS LiDAR
and the Census outlines are federal and public domain. The City of Philadelphia publishes its layers
"as is", some of them with "all rights in the City's databases" reserved, and states no license and no
bar on reuse; DVRPC, PennDOT, the NJ Office of GIS and PATCO state no license either, so their credits are courtesies and
the terms are unsettled rather than open. **SEPTA**'s developer agreement grants "a non-exclusive,
limited and revocable right to use, reproduce and redistribute the Trip Planning Data" and forbids
commercial use of its trademarks, so `subway/phl.bin` and `transit/phl.bin` carry its route names and
colors but no logo or map. Camden's buildings are Overture's and so ODbL, as are the OSM-derived files and bits.

Everything else here comes from **NYC Open Data**, which carries no usage restrictions (Local Law
11 of 2012); attribution is a courtesy rather than an obligation, and the app gives it anyway.
