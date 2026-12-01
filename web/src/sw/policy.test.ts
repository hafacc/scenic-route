import { afterEach, expect, jest, test } from "bun:test";
import { isFeedPath, shadeKey, unitOf } from "../data/units";
import {
  anyFeedCopy,
  chunked,
  coversACity,
  dataKey,
  dropsMost,
  fileRequest,
  freshThenStored,
  isGraph,
  NETWORK_WAIT_MS,
  outdated,
  pageFor,
  staleFeeds,
  storedIsFresh,
  WEATHER_FRESH_MS,
} from "./policy";

// Paths are filed relative to the worker's scope, which in production is the origin root.
const SCOPE = "https://scenic.hafa.cc/";
// Where a deployed shell reads its data.
const DATA = "https://data.scenic.hafa.cc/";

function filed(path: string, hash = "0123456789abcdef") {
  return fileRequest(`${DATA}d/${hash}/${path}`, SCOPE, [], DATA);
}

test("the exported app goes in the shell store", () => {
  for (const path of [
    "",
    "index.html",
    "manifest.webmanifest",
    "explorer",
    "explorer.html",
    "_app/immutable/entry/start.abc123.js",
    // The routing worker is a content-hashed chunk too.
    "_app/immutable/workers/worker-7kq3ldz9.js",
    "icons/icon-512.png",
    "licenses/Apache-2.0.txt",
    // The map's glyphs, so names draw offline; a space in the font's folder arrives encoded.
    "fonts/Noto%20Sans%20Regular/0-255.pbf",
  ]) {
    expect(fileRequest(`${SCOPE}${path}`, SCOPE)).toEqual({
      path,
      store: "shell",
      fresh: false,
    });
  }
});

test("routing is its own store, so a shade binge cannot evict the graph", () => {
  expect(filed("routing/nyc.bin")?.store).toBe("routing");
  expect(filed("routing/shade/nyc/12.bin")?.store).toBe("routing");
  // The tree cover is cut from the graph's own edges, so it is kept where the graph is.
  expect(filed("routing/nyc.canopy.bin")).toEqual({
    path: "routing/nyc.canopy.bin",
    hash: "0123456789abcdef",
    store: "routing",
    fresh: false,
  });
});

test("the search files and the feeds are kept with the graph, not with the evictable tiles", () => {
  for (const path of [
    "addresses/nyc.bin.gz",
    "search/nyc.bin.gz",
    "sheds/nyc/sheds.tsv",
    "ferry-schedule/nyc.bin",
    "transit-schedule/stl.bin",
    "pollen/nyc.json",
  ]) {
    expect(filed(path)?.store).toBe("routing");
    expect(filed(path)?.fresh).toBe(false);
  }
});

test("data the worker has never heard of still lands in the overlay store", () => {
  expect(filed("some-future-layer/nyc.bin")).toEqual({
    path: "some-future-layer/nyc.bin",
    hash: "0123456789abcdef",
    store: "overlay",
    fresh: false,
  });
});

test("the feed pointer is the one network-first file", () => {
  expect(fileRequest(`${DATA}live/feeds.json`, SCOPE, [], DATA)).toEqual({
    path: "live/feeds.json",
    store: "routing",
    fresh: true,
  });
});

test("nothing on the site's origin is data any more", () => {
  for (const path of ["routing/nyc.bin", "tiles/shade/nyc/12/1/2/3.webp"]) {
    expect(fileRequest(`${SCOPE}${path}`, SCOPE, [], DATA)).toBeNull();
  }
});

test("a local export reads hashed data off its own origin", () => {
  expect(fileRequest(`${SCOPE}d/abcd/routing/nyc.bin`, SCOPE)?.store).toBe(
    "routing",
  );
  expect(fileRequest(`${SCOPE}live/feeds.json`, SCOPE)?.fresh).toBe(true);
  expect(fileRequest(`${SCOPE}index.html`, SCOPE)?.store).toBe("shell");
});

test("the worker never serves itself", () => {
  expect(fileRequest(`${SCOPE}sw.js`, SCOPE)).toBeNull();
});

test("another origin is left alone entirely", () => {
  for (const url of [
    "https://basemaps.cartocdn.com/light_all/14/4825/6162.png",
    "https://firestore.googleapis.com/v1/projects/scenic/databases",
    "https://hafa.cc/scenic-route/index.html",
    "https://raw.githubusercontent.com/hafacc/scenic-route/main/public/sheds/nyc/sheds.tsv",
    `${DATA}done/0123456789abcdef`,
  ]) {
    expect(fileRequest(url, SCOPE, [], DATA)).toBeNull();
  }
});

test("a data URL gives up its hash and path, and nothing else does", () => {
  expect(dataKey(`${DATA}d/abcd/routing/nyc.bin?x=1`, DATA)).toEqual({
    hash: "abcd",
    path: "routing/nyc.bin",
  });
  expect(dataKey(`${DATA}d/abcd/`, DATA)).toBeNull();
  expect(dataKey(`${DATA}d//routing/nyc.bin`, DATA)).toBeNull();
  expect(dataKey(`${DATA}live/feeds.json`, DATA)).toBeNull();
});

test("a query string does not become part of the path", () => {
  expect(
    fileRequest(`${DATA}d/abcd/trees/nyc.bin?v=3`, SCOPE, [], DATA)?.path,
  ).toBe("trees/nyc.bin");
});

test("the three shade shapes give up their city and bin", () => {
  expect(shadeKey("tiles/shade/nyc/12/16/19301/24650.webp")).toEqual({
    city: "nyc",
    bin: 12,
  });
  expect(shadeKey("tiles/tree-shade/sf/7/14/2620/6333.webp")).toEqual({
    city: "sf",
    bin: 7,
  });
  expect(shadeKey("routing/shade/nyc/57.bin")).toEqual({
    city: "nyc",
    bin: 57,
  });
});

// Filing it under a bin would let the purge delete the map it purges by.
test("the bin manifests are not themselves bins", () => {
  expect(shadeKey("tiles/shade/nyc/buckets.json")).toBeNull();
  expect(shadeKey("routing/shade/nyc/bins.json")).toBeNull();
});

test("nothing else claims to be shade", () => {
  for (const path of [
    "tiles/canopy/14/4825/6162.webp",
    "routing/nyc.bin",
    "casters/5232/6162.bin",
  ]) {
    expect(shadeKey(path)).toBeNull();
  }
});

test("a fragment does not become part of the path either", () => {
  expect(
    fileRequest(`${SCOPE}#at=40.7484,-73.9857,17&layers=shade`, SCOPE),
  ).toEqual({ path: "", store: "shell", fresh: false });
});

test("a city graph is recognizable, so eviction can leave it alone", () => {
  expect(isGraph("routing/nyc.bin")).toBe(true);
  expect(isGraph("routing/sf.bin")).toBe(true);
  expect(isGraph("routing/nyc.stranded.bin")).toBe(true); // tiny, so it shares the graph's fate
  expect(isGraph("routing/nyc.canopy.bin")).toBe(true); // read once like the graph it is keyed to
  expect(isGraph("routing/shade/nyc/12.bin")).toBe(false);
  expect(isGraph("casters/5232/6162.bin")).toBe(false);
});

const CITIES = [
  { west: -74.2555, south: 40.4968, east: -73.6995, north: 40.9155 }, // New York
  { west: -122.5141, south: 37.6655, east: -122.114, north: 37.9059 }, // the Bay Area
];

test("a basemap tile over a city is cached, under a key without its API key", () => {
  // z15 over midtown Manhattan.
  expect(
    fileRequest(
      "https://api.protomaps.com/tiles/v4/15/9649/12315.mvt?key=abc123",
      SCOPE,
      CITIES,
    ),
  ).toEqual({
    path: "tiles/v4/15/9649/12315.mvt",
    store: "overlay",
    fresh: false,
    cacheKey: "https://api.protomaps.com/tiles/v4/15/9649/12315.mvt",
  });
});

test("a basemap tile somewhere else is not cached at all", () => {
  for (const tile of [
    "15/17000/11000", // the Atlantic
    "15/5000/12000", // the Pacific
    "15/9649/12000", // upstate, north of the New York box
  ]) {
    expect(
      fileRequest(
        `https://api.protomaps.com/tiles/v4/${tile}.mvt?key=abc123`,
        SCOPE,
        CITIES,
      ),
    ).toBeNull();
  }
});

test("the wind forecast is kept with the routing data, under its URL without a query", () => {
  expect(
    fileRequest("https://api.weather.gov/gridpoints/OKX/33,35?x=1", SCOPE),
  ).toEqual({
    path: "gridpoints/OKX/33,35",
    store: "routing",
    fresh: false,
    cacheKey: "https://api.weather.gov/gridpoints/OKX/33,35",
    freshForMs: WEATHER_FRESH_MS,
  });
  expect(
    fileRequest("https://api.weather.gov/points/40.7306,-73.9866", SCOPE)
      ?.store,
  ).toBe("routing");
});

test("any other third-party host is left alone", () => {
  for (const url of [
    "https://example.com/forecast.json",
    "https://api.weather.gov.example.com/gridpoints/OKX/33,35",
  ]) {
    expect(fileRequest(url, SCOPE, CITIES, DATA)).toBeNull();
  }
});

test("a stored forecast answers alone only within the hour", () => {
  const now = 10 * WEATHER_FRESH_MS;
  expect(storedIsFresh(now - 59 * 60 * 1000, now, WEATHER_FRESH_MS)).toBe(true);
  expect(storedIsFresh(now - WEATHER_FRESH_MS, now, WEATHER_FRESH_MS)).toBe(
    false,
  );
  expect(storedIsFresh(null, now, WEATHER_FRESH_MS)).toBe(false);
  // A clock set back can't make a copy fresh for longer than an hour.
  expect(storedIsFresh(now + 1000, now, WEATHER_FRESH_MS)).toBe(false);
});

test("a low-zoom tile that merely covers a city is kept", () => {
  expect(coversACity("tiles/v4/0/0/0.mvt", CITIES)).toBe(true);
  expect(coversACity("tiles/v4/4/4/6.mvt", CITIES)).toBe(true); // eastern US
  expect(coversACity("tiles/v4/4/8/6.mvt", CITIES)).toBe(false); // north Africa
});

test("nothing else on that host is a tile", () => {
  expect(coversACity("tiles/v4.json", CITIES)).toBe(false);
  expect(coversACity("tiles/v4/15/9649/12315.mvt/extra", CITIES)).toBe(false);
});

// Reverse geocoding reads only files under the scope.
test("no outside host is cached to name a point", () => {
  expect(
    fileRequest(
      "https://nominatim.openstreetmap.org/reverse?lat=40.7&lon=-74",
      SCOPE,
    ),
  ).toBeNull();
});

test("a navigation to explorer is answered by explorer's own page", () => {
  expect(pageFor("explorer")).toBe("explorer.html");
  expect(pageFor("explorer.html")).toBe("explorer.html");
  for (const path of ["", "index.html", "404.html"]) {
    expect(pageFor(path)).toBe("index.html");
  }
});

test("one city's graph and one shade bin are units apart from the rest", () => {
  expect(unitOf("routing/nyc.bin")).toBe("routing/nyc.bin");
  expect(unitOf("routing/nyc.canopy.bin")).toBe("routing/nyc.canopy.bin");
  expect(unitOf("routing/shade/nyc/12.bin")).toBe("routing/shade/nyc/12.bin");
  expect(unitOf("tiles/shade/nyc/12/16/19301/24650.webp")).toBe(
    "tiles/shade/nyc/12",
  );
  expect(unitOf("tiles/tree-shade/sf/7/14/2620/6333.webp")).toBe(
    "tiles/tree-shade/sf/7",
  );
  expect(unitOf("tiles/shade/nyc/buckets.json")).toBe("tiles/shade/nyc");
  // The low-zoom tree cover is a per-city pyramid like the rest: one unit a city, kept with the overlays.
  expect(unitOf("tiles/tree-cover/sf/12/655/1583.webp")).toBe(
    "tiles/tree-cover/sf",
  );
  expect(filed("tiles/tree-cover/sf/12/655/1583.webp")?.store).toBe("overlay");
  expect(unitOf("tiles/elevation/sf/11/327/791.webp")).toBe(
    "tiles/elevation/sf",
  );
  expect(unitOf("casters/5232/6162.bin")).toBe("casters/5232");
  expect(unitOf("trees/nyc.bin")).toBe("trees/nyc.bin");
  expect(unitOf("sheds/nyc/sheds.tsv")).toBe("sheds/nyc");
  // The pollen dates are a feed, one unit a city; each pollen field layer is a unit.
  expect(unitOf("pollen/nyc.json")).toBe("pollen/nyc.json");
  expect(isFeedPath("pollen/nyc.json")).toBe(true);
  expect(unitOf("tiles/pollen-field/2/14/4825/6162.webp")).toBe(
    "tiles/pollen-field/2",
  );
  expect(unitOf("routing/pollen/nyc/7.bin.gz")).toBe("routing/pollen/nyc");
  expect(unitOf("routing/pollen/nyc/index.json")).toBe("routing/pollen/nyc");
});

const UNITS = {
  "routing/nyc.bin": "aaaa",
  "routing/sf.bin": "bbbb",
  "tiles/shade/nyc/12": "cccc",
  "casters/5232": "dddd",
};

const at = (hash: string, path: string): string => `${DATA}d/${hash}/${path}`;

test("a deploy keeps what it didn't change", () => {
  for (const url of [
    at("aaaa", "routing/nyc.bin"),
    at("cccc", "tiles/shade/nyc/12/16/19301/24650.webp"),
    at("dddd", "casters/5232/6162.bin"),
  ]) {
    expect(outdated(url, SCOPE, DATA, UNITS)).toBe(false);
  }
});

test("a deploy drops what it changed or no longer serves", () => {
  expect(outdated(at("eeee", "routing/sf.bin"), SCOPE, DATA, UNITS)).toBe(true);
  expect(
    outdated(at("ffff", "routing/shade/nyc/3.bin"), SCOPE, DATA, UNITS),
  ).toBe(true);
});

test("feeds, the pointer, the basemap and the worker's markers outlive a deploy", () => {
  for (const url of [
    at("1111", "sheds/nyc/sheds.tsv"),
    at("2222", "search/nyc.bin.gz"),
    `${DATA}live/feeds.json`,
    "https://api.protomaps.com/tiles/v4/15/9649/12315.mvt",
    "https://api.weather.gov/gridpoints/OKX/33,35",
    `${SCOPE}__sw/shade-season/nyc`,
  ]) {
    expect(outdated(url, SCOPE, DATA, {})).toBe(false);
  }
});

test("copies from before the data moved off the site all go", () => {
  for (const url of [
    `${SCOPE}routing/nyc.bin`,
    `${SCOPE}tiles/shade/nyc/12/16/19301/24650.webp`,
    `${SCOPE}__sw/stamps`,
    "https://raw.githubusercontent.com/hafacc/scenic-route/main/public/sheds/nyc/sheds.tsv",
  ]) {
    expect(outdated(url, SCOPE, DATA, UNITS)).toBe(true);
  }
});

test("a unit hash is the map's own key, never an inherited property", () => {
  expect(outdated(at("x", "toString"), SCOPE, DATA, {})).toBe(true);
});

test("a changed pointer drops the feed copies it no longer names", () => {
  const urls = [
    at("old1", "sheds/nyc/sheds.tsv"),
    at("new1", "sheds/nyc/sheds.tsv"),
    at("keep", "search/nyc.bin.gz"),
    at("aaaa", "routing/nyc.bin"),
    `${DATA}live/feeds.json`,
  ];
  expect(staleFeeds(urls, DATA, new Set(["new1", "keep"]))).toEqual([
    at("old1", "sheds/nyc/sheds.tsv"),
  ]);
});

test("an unnamed feed copy stays until the named one of its file is stored", () => {
  const urls = [
    at("old1", "transit-schedule/nyc.bin"),
    at("old2", "sheds/nyc/sheds.tsv"),
    at("new2", "sheds/nyc/sheds.tsv"),
  ];
  expect(staleFeeds(urls, DATA, new Set(["new1", "new2"]))).toEqual([
    at("old2", "sheds/nyc/sheds.tsv"),
  ]);
  expect(anyFeedCopy(urls, DATA, "transit-schedule/nyc.bin")).toBe(
    at("old1", "transit-schedule/nyc.bin"),
  );
  expect(anyFeedCopy(urls, DATA, "ferry-schedule/nyc.bin")).toBeUndefined();
});

test("a sweep drops the whole cache only when it loses most of it", () => {
  expect(dropsMost(0, 0)).toBe(false);
  expect(dropsMost(5, 10)).toBe(false);
  expect(dropsMost(6, 10)).toBe(true);
  expect(dropsMost(1, 1)).toBe(true);
});

test("deletes are batched in order, with a short last batch", () => {
  expect(chunked([1, 2, 3, 4, 5], 2)).toEqual([[1, 2], [3, 4], [5]]);
  expect(chunked([], 64)).toEqual([]);
});

const SCRIPT = new Request(`${SCOPE}_app/immutable/workers/tiles-abc123.js`);

// Keyed by URL and holding `SCRIPT`'s copy, so a read or write under another key finds nothing.
function scriptCache(stored: Response | undefined) {
  const puts: Promise<void>[] = [];
  const held = new Map<string, Response>();
  if (stored) {
    held.set(SCRIPT.url, stored);
  }
  return {
    puts,
    cache: {
      match: async (request: Request) => held.get(request.url),
      put: async (request: Request, response: Response) => {
        held.set(request.url, response);
      },
    },
    keep: (put: Promise<void>) => {
      puts.push(put);
    },
    held: () => held.get(SCRIPT.url),
  };
}

test("a worker script the network has is served from it and stored", async () => {
  const { cache, keep, puts, held } = scriptCache(new Response("old"));
  const served = await freshThenStored(
    SCRIPT,
    async () => new Response("new"),
    cache,
    keep,
  );
  expect(await served.text()).toBe("new");
  expect(puts).toHaveLength(1);
  await puts[0];
  expect(await held()?.text()).toBe("new");
});

test("a worker script a deploy took away is served from the stored copy", async () => {
  const { cache, keep, puts } = scriptCache(new Response("old"));
  const served = await freshThenStored(
    SCRIPT,
    async () => new Response("gone", { status: 404 }),
    cache,
    keep,
  );
  expect(await served.text()).toBe("old");
  // The 404 is not kept over the working copy.
  expect(puts).toHaveLength(0);
});

test("a worker script asked for offline is served from the stored copy", async () => {
  const { cache, keep } = scriptCache(new Response("old"));
  const served = await freshThenStored(
    SCRIPT,
    async () => {
      throw new TypeError("offline");
    },
    cache,
    keep,
  );
  expect(await served.text()).toBe("old");
});

test("with no stored copy the network's own answer or failure stands", async () => {
  const missing = scriptCache(undefined);
  const served = await freshThenStored(
    SCRIPT,
    async () => new Response("gone", { status: 404 }),
    missing.cache,
    missing.keep,
  );
  expect(served.status).toBe(404);
  const offline = scriptCache(undefined);
  await expect(
    freshThenStored(
      SCRIPT,
      async () => {
        throw new TypeError("offline");
      },
      offline.cache,
      offline.keep,
    ),
  ).rejects.toThrow("offline");
});

afterEach(() => {
  jest.useRealTimers();
});

// A network the test answers by hand, and a served response watched without awaiting it.
function slowNetwork() {
  let answer: (response: Response) => void = () => {};
  let fail: (error: unknown) => void = () => {};
  const pending = new Promise<Response>((resolve, reject) => {
    answer = resolve;
    fail = reject;
  });
  return { load: () => pending, answer, fail };
}

function watched(serving: Promise<Response>) {
  const state: { served: Response | null } = { served: null };
  void serving.then((response) => {
    state.served = response;
  });
  return state;
}

// Past the cache lookup that precedes the timer, and past the race once a timer or the network fires.
async function settle(): Promise<void> {
  for (let turn = 0; turn < 10; turn += 1) {
    await Promise.resolve();
  }
}

test("a network answering inside the limit is served and stored over the copy", async () => {
  jest.useFakeTimers();
  const { cache, keep, puts, held } = scriptCache(new Response("old"));
  const network = slowNetwork();
  const serving = freshThenStored(SCRIPT, network.load, cache, keep);
  const state = watched(serving);
  await settle();
  jest.advanceTimersByTime(NETWORK_WAIT_MS - 1);
  await settle();
  expect(state.served).toBeNull();
  network.answer(new Response("new"));
  expect(await (await serving).text()).toBe("new");
  expect(puts).toHaveLength(1);
  await puts[0];
  expect(await held()?.text()).toBe("new");
  // The limit passing afterwards changes nothing.
  jest.advanceTimersByTime(NETWORK_WAIT_MS);
  await settle();
  expect(puts).toHaveLength(1);
});

test("a network slower than the limit is answered from the copy, and still refreshes it", async () => {
  jest.useFakeTimers();
  const { cache, keep, puts, held } = scriptCache(new Response("old"));
  const network = slowNetwork();
  const serving = freshThenStored(SCRIPT, network.load, cache, keep);
  const state = watched(serving);
  await settle();
  jest.advanceTimersByTime(NETWORK_WAIT_MS - 1);
  await settle();
  expect(state.served).toBeNull();
  jest.advanceTimersByTime(1);
  expect(await (await serving).text()).toBe("old");
  // Handed to `waitUntil` at the limit, so the worker outlives the late write.
  expect(puts).toHaveLength(1);
  network.answer(new Response("new"));
  await puts[0];
  expect(await held()?.text()).toBe("new");
});

test("a network that never answers is answered from the copy, and nothing fails later", async () => {
  jest.useFakeTimers();
  const { cache, keep, puts, held } = scriptCache(new Response("old"));
  const serving = freshThenStored(
    SCRIPT,
    () => new Promise<Response>(() => {}),
    cache,
    keep,
  );
  await settle();
  jest.advanceTimersByTime(NETWORK_WAIT_MS);
  expect(await (await serving).text()).toBe("old");
  jest.advanceTimersByTime(NETWORK_WAIT_MS * 100);
  await settle();
  expect(puts).toHaveLength(1);
  expect(held()).toBeDefined();
  expect(jest.getTimerCount()).toBe(0);
});

test("a late failure or a late 404 leaves the copy alone and rejects nothing", async () => {
  jest.useFakeTimers();
  for (const late of ["fails", "gone"] as const) {
    const old = new Response("old");
    const { cache, keep, puts, held } = scriptCache(old);
    const network = slowNetwork();
    const serving = freshThenStored(SCRIPT, network.load, cache, keep);
    await settle();
    jest.advanceTimersByTime(NETWORK_WAIT_MS);
    expect(await serving).toBe(old);
    if (late === "fails") {
      network.fail(new TypeError("reset"));
    } else {
      network.answer(new Response("gone", { status: 404 }));
    }
    await expect(puts[0]).resolves.toBeUndefined();
    expect(held()).toBe(old);
  }
});

test("with no stored copy the network is waited on however long", async () => {
  jest.useFakeTimers();
  const { cache, keep, puts, held } = scriptCache(undefined);
  const network = slowNetwork();
  const serving = freshThenStored(SCRIPT, network.load, cache, keep);
  const state = watched(serving);
  await settle();
  // No timer is even set, since there is nothing to fall back to.
  expect(jest.getTimerCount()).toBe(0);
  jest.advanceTimersByTime(NETWORK_WAIT_MS * 100);
  await settle();
  expect(state.served).toBeNull();
  network.answer(new Response("new"));
  expect(await (await serving).text()).toBe("new");
  await puts[0];
  expect(await held()?.text()).toBe("new");
});

test("with no stored copy a stalled network that then fails still rejects", async () => {
  jest.useFakeTimers();
  const { cache, keep } = scriptCache(undefined);
  const network = slowNetwork();
  const serving = freshThenStored(SCRIPT, network.load, cache, keep);
  await settle();
  jest.advanceTimersByTime(NETWORK_WAIT_MS * 100);
  network.fail(new TypeError("offline"));
  await expect(serving).rejects.toThrow("offline");
});

test("a rejection or a 404 inside the limit falls back at once, not at the limit", async () => {
  jest.useFakeTimers();
  for (const early of ["fails", "gone"] as const) {
    const { cache, keep, puts } = scriptCache(new Response("old"));
    const network = slowNetwork();
    const serving = freshThenStored(SCRIPT, network.load, cache, keep);
    await settle();
    if (early === "fails") {
      network.fail(new TypeError("offline"));
    } else {
      network.answer(new Response("gone", { status: 404 }));
    }
    // No timer is advanced: the copy is served as soon as the network settles.
    expect(await (await serving).text()).toBe("old");
    expect(puts).toHaveLength(0);
    expect(jest.getTimerCount()).toBe(0);
  }
});

test("the pointer's error falls back to the copy, as does a failure", async () => {
  const gone = scriptCache(new Response("old"));
  const served = await freshThenStored(
    SCRIPT,
    async () => new Response("gone", { status: 500 }),
    gone.cache,
    gone.keep,
  );
  expect(await served.text()).toBe("old");
  expect(gone.puts).toHaveLength(0);
});

test("a store that cannot be read does not cost the network's answer", async () => {
  const { keep } = scriptCache(undefined);
  const served = await freshThenStored(
    SCRIPT,
    async () => new Response("new"),
    {
      match: async () => {
        throw new Error("no storage");
      },
      put: async () => {},
    },
    keep,
  );
  expect(await served.text()).toBe("new");
});

test("a 404 passes through over the stored copy only when the caller asks", async () => {
  const gone = async () => new Response(null, { status: 404 });
  const failing = async (): Promise<Response> => {
    throw new TypeError("offline");
  };
  const masked = scriptCache(new Response("old"));
  expect(
    await (
      await freshThenStored(SCRIPT, gone, masked.cache, masked.keep)
    ).text(),
  ).toBe("old");
  const passed = scriptCache(new Response("old"));
  const served = await freshThenStored(
    SCRIPT,
    gone,
    passed.cache,
    passed.keep,
    { goneWins: true },
  );
  expect(served.status).toBe(404);
  const offline = scriptCache(new Response("old"));
  const fallback = await freshThenStored(
    SCRIPT,
    failing,
    offline.cache,
    offline.keep,
    { goneWins: true },
  );
  expect(await fallback.text()).toBe("old");
});
