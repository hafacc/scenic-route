import { afterAll, describe, expect, test } from "bun:test";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { hashData } from "./data-units";
import { FakeBucket } from "./fake-bucket";
import { publishFeeds, shedHold, stageFeed } from "./feeds";
import { putObject } from "./r2";
import {
  DATA_GENERATION,
  type DataPointer,
  dataPointerKey,
  finishDeploy,
  type Manifest,
  uploadUnits,
} from "./r2-deploy";

const roots: string[] = [];
afterAll(async () => {
  for (const root of roots) {
    await rm(root, { recursive: true, force: true });
  }
});

async function tree(files: Record<string, string>): Promise<string> {
  const root = await mkdtemp(join(tmpdir(), "r2-deploy-"));
  roots.push(root);
  await write(root, files);
  return root;
}

async function write(
  root: string,
  files: Record<string, string>,
): Promise<void> {
  for (const [path, body] of Object.entries(files)) {
    await mkdir(dirname(join(root, path)), { recursive: true });
    await writeFile(join(root, path), body);
  }
}

const quiet = (): void => {};

const DATA = {
  "routing/nyc.bin": "graph nyc",
  "routing/sf.bin": "graph sf",
  "tiles/shade/nyc/12/1/2/3.webp": "bin 12 a",
  "tiles/shade/nyc/12/1/2/4.webp": "bin 12 b",
  "tiles/shade/nyc/.stamp-shade": "tiler stamp",
  "sheds/nyc/sheds.tsv": "sheds",
};

describe("hashing public/ into units", () => {
  test("a unit's hash moves with its bytes and its paths, and nothing else", async () => {
    const before = await hashData(await tree(DATA));
    expect(Object.keys(before.deploy)).toEqual([
      "routing/nyc.bin",
      "routing/sf.bin",
      "tiles/shade/nyc/12",
    ]);
    expect(Object.keys(before.feeds)).toEqual(["sheds/nyc"]);
    expect(before.deploy["tiles/shade/nyc/12"]).toMatchObject({ files: 2 });
    expect(before.feeds["sheds/nyc"].files).toBe(1);

    const changed = await hashData(
      await tree({ ...DATA, "routing/sf.bin": "graph sf, rebuilt" }),
    );
    expect(changed.deploy["routing/sf.bin"].hash).not.toBe(
      before.deploy["routing/sf.bin"].hash,
    );
    expect(changed.deploy["routing/nyc.bin"]).toEqual(
      before.deploy["routing/nyc.bin"],
    );

    // A tiler stamp changing moves nothing.
    const stamped = await hashData(
      await tree({
        ...DATA,
        "tiles/shade/nyc/.stamp-shade": "new stamp",
      }),
    );
    expect(stamped).toEqual(before);

    const { "tiles/shade/nyc/12/1/2/4.webp": moved, ...rest } = DATA;
    const renamed = await hashData(
      await tree({ ...rest, "tiles/shade/nyc/12/1/2/5.webp": moved }),
    );
    expect(renamed.deploy["tiles/shade/nyc/12"].hash).not.toBe(
      before.deploy["tiles/shade/nyc/12"].hash,
    );
  });
});

describe("uploading a deploy", () => {
  test("only units with no marker go up, each with its marker last", async () => {
    const root = await tree(DATA);
    const units = await hashData(root);
    const bucket = new FakeBucket();
    const first = await uploadUnits(bucket, root, units, quiet);
    expect(first.map(({ unit }) => unit)).toEqual([
      "routing/nyc.bin",
      "routing/sf.bin",
      "tiles/shade/nyc/12",
    ]);
    const shade = units.deploy["tiles/shade/nyc/12"].hash;
    const puts = bucket.puts();
    expect(puts.indexOf(`done/${shade}`)).toBeGreaterThan(
      puts.indexOf(`d/${shade}/tiles/shade/nyc/12/1/2/4.webp`),
    );
    // Feeds and stamps never go up with a deploy.
    expect(puts.some((key) => key.includes("sheds/"))).toBe(false);
    expect(puts.some((key) => key.includes(".stamp"))).toBe(false);
    expect(
      bucket.objects.get(`d/${shade}/tiles/shade/nyc/12/1/2/3.webp`),
    ).toMatchObject({
      contentType: "image/webp",
      cacheControl: "public, max-age=31536000, immutable",
    });

    // The same build again uploads nothing.
    const before = bucket.puts().length;
    expect(await uploadUnits(bucket, root, units, quiet)).toEqual([]);
    expect(bucket.puts().length).toBe(before);

    // One changed graph uploads that graph alone.
    await write(root, { "routing/sf.bin": "graph sf, rebuilt" });
    const next = await hashData(root);
    const second = await uploadUnits(bucket, root, next, quiet);
    expect(second.map(({ unit }) => unit)).toEqual(["routing/sf.bin"]);
    expect(bucket.puts().length - before).toBe(2);
  });

  test("a unit cut short before its marker is sent again whole", async () => {
    const root = await tree(DATA);
    const units = await hashData(root);
    const bucket = new FakeBucket();
    const shade = units.deploy["tiles/shade/nyc/12"].hash;
    // An earlier run put one file and died.
    await putObject(bucket, `d/${shade}/tiles/shade/nyc/12/1/2/3.webp`, "x");
    await uploadUnits(bucket, root, units, quiet);
    expect(
      new TextDecoder().decode(
        bucket.objects.get(`d/${shade}/tiles/shade/nyc/12/1/2/3.webp`)?.body,
      ),
    ).toBe("bin 12 a");
    expect(bucket.objects.has(`done/${shade}`)).toBe(true);
  });

  test("retention keeps the live deploy and the one before it", async () => {
    const root = await tree(DATA);
    const bucket = new FakeBucket();
    const deploys: Manifest[] = [];
    for (const [day, graph] of ["one", "two", "three"].entries()) {
      await write(root, { "routing/sf.bin": `graph sf ${graph}` });
      const units = await hashData(root);
      await uploadUnits(bucket, root, units, quiet);
      const manifest: Manifest = {
        sha: `${day}`.repeat(40),
        at: "",
        base: "https://data.test/",
        units: units.deploy,
        pendingFeeds: {},
      };
      deploys.push(manifest);
      await finishDeploy(
        bucket,
        manifest,
        new Date(Date.UTC(2026, 10, 27 + day)),
        {},
        quiet,
      );
    }
    const [oldest, previous, live] = deploys.map(
      ({ units }) => units["routing/sf.bin"].hash,
    );
    expect(bucket.objects.has(`done/${oldest}`)).toBe(false);
    expect(bucket.objects.has(`d/${oldest}/routing/sf.bin`)).toBe(false);
    for (const hash of [previous, live]) {
      expect(bucket.objects.has(`done/${hash}`)).toBe(true);
      expect(bucket.objects.has(`d/${hash}/routing/sf.bin`)).toBe(true);
    }
    // Units every deploy shares stay.
    const nyc = deploys[0].units["routing/nyc.bin"].hash;
    expect(bucket.objects.has(`d/${nyc}/routing/nyc.bin`)).toBe(true);
    const manifests = [...bucket.objects.keys()].filter((key) =>
      key.startsWith("manifests/"),
    );
    expect(manifests).toEqual([
      "manifests/20261128T000000Z-111111111111.json",
      "manifests/20261129T000000Z-222222222222.json",
    ]);
  });
});

describe("the data generation's pointer", () => {
  // Uploads the tree with sf's graph as `graph` and finishes it as a deploy of `generation`.
  async function deploy(
    bucket: FakeBucket,
    root: string,
    graph: string,
    generation: number,
    day: number,
  ): Promise<Manifest> {
    await write(root, { "routing/sf.bin": `graph sf ${graph}` });
    const units = await hashData(root);
    await uploadUnits(bucket, root, units, quiet);
    const manifest: Manifest = {
      sha: `${day}`.repeat(40),
      at: new Date(Date.UTC(2026, 10, 27 + day)).toISOString(),
      base: "https://data.test/",
      generation,
      units: units.deploy,
      pendingFeeds: {},
    };
    await finishDeploy(
      bucket,
      manifest,
      new Date(Date.UTC(2026, 10, 27 + day)),
      {},
      quiet,
    );
    return manifest;
  }

  function readPointer(
    bucket: FakeBucket,
    generation: number,
  ): DataPointer | null {
    const stored = bucket.objects.get(dataPointerKey(generation));
    return stored
      ? (JSON.parse(new TextDecoder().decode(stored.body)) as DataPointer)
      : null;
  }

  test("finish writes the generation's pointer: the shell's unit map, the base and the feed pointer", async () => {
    const root = await tree(DATA);
    const bucket = new FakeBucket();
    const manifest = await deploy(bucket, root, "one", DATA_GENERATION, 0);
    expect(dataPointerKey(DATA_GENERATION)).toBe(
      `live/data-${DATA_GENERATION}.json`,
    );
    expect(readPointer(bucket, DATA_GENERATION)).toEqual({
      generation: DATA_GENERATION,
      base: "https://data.test/",
      units: Object.fromEntries(
        Object.entries(manifest.units).map(([unit, { hash }]) => [unit, hash]),
      ),
      feeds: "live/feeds.json",
      at: manifest.at,
    });
    expect(bucket.objects.get(dataPointerKey(DATA_GENERATION))).toMatchObject({
      contentType: "application/json",
      cacheControl: "no-cache",
    });
  });

  test("the newest pointer of each of the last two generations keeps its units; older pointers go", async () => {
    const root = await tree(DATA);
    const bucket = new FakeBucket();
    const sf = (manifest: Manifest): string =>
      manifest.units["routing/sf.bin"].hash;
    const firstOld = await deploy(bucket, root, "old a", 1, 0);
    const frozen = await deploy(bucket, root, "old b", 1, 1);
    // Three deploys of the next generation push generation 1 out of the kept manifests.
    const next = [
      await deploy(bucket, root, "new a", 2, 2),
      await deploy(bucket, root, "new b", 2, 3),
      await deploy(bucket, root, "new c", 2, 4),
    ];
    // Generation 1's pointer stopped at its last deploy, whose graph stays for the apps reading it.
    expect(readPointer(bucket, 1)?.units["routing/sf.bin"]).toBe(sf(frozen));
    expect(bucket.objects.has(`d/${sf(frozen)}/routing/sf.bin`)).toBe(true);
    expect(bucket.objects.has(`done/${sf(frozen)}`)).toBe(true);
    // An older deploy of that generation, and one its own pointer moved past, go.
    expect(bucket.objects.has(`d/${sf(firstOld)}/routing/sf.bin`)).toBe(false);
    expect(bucket.objects.has(`d/${sf(next[0])}/routing/sf.bin`)).toBe(false);
    for (const manifest of next.slice(1)) {
      expect(bucket.objects.has(`d/${sf(manifest)}/routing/sf.bin`)).toBe(true);
    }

    // A third generation leaves only the last two generations' pointers keeping units.
    const third = await deploy(bucket, root, "newest", 3, 5);
    expect(bucket.objects.has(`d/${sf(frozen)}/routing/sf.bin`)).toBe(false);
    // Its pointer goes with them, so an app that old finds none rather than one naming deleted files.
    expect(bucket.objects.has(dataPointerKey(1))).toBe(false);
    expect(readPointer(bucket, 2)?.units["routing/sf.bin"]).toBe(sf(next[2]));
    for (const manifest of [next[2], third]) {
      expect(bucket.objects.has(`d/${sf(manifest)}/routing/sf.bin`)).toBe(true);
    }
  });
});

describe("publishing the feeds", () => {
  const FEEDS = {
    "sheds/nyc/sheds.tsv": "day 1",
    "ferry-schedule/nyc.bin": "boats",
    "transit-schedule/nyc.bin": "trains",
  };

  function pointer(bucket: FakeBucket) {
    const stored = bucket.objects.get("live/feeds.json");
    return stored
      ? (JSON.parse(new TextDecoder().decode(stored.body)) as {
          feeds: Record<string, string>;
          previous: Record<string, string>;
          files: Record<string, string[]>;
        })
      : null;
  }

  test("only changed units upload, and the pointer moves once for all of them", async () => {
    const root = await tree(FEEDS);
    const bucket = new FakeBucket();
    const folders = ["sheds", "ferry-schedule", "transit-schedule"];
    await publishFeeds(bucket, root, folders, { log: quiet });
    const first = pointer(bucket);
    expect(Object.keys(first?.feeds ?? {}).sort()).toEqual([
      "ferry-schedule/nyc.bin",
      "sheds/nyc",
      "transit-schedule/nyc.bin",
    ]);
    expect(first?.files["sheds/nyc"]).toEqual(["sheds/nyc/sheds.tsv"]);
    expect(bucket.objects.get("live/feeds.json")?.cacheControl).toBe(
      "public, max-age=300",
    );

    // Unchanged bytes write nothing at all.
    const before = bucket.puts().length;
    await publishFeeds(bucket, root, folders, { log: quiet });
    expect(bucket.puts().length).toBe(before);

    // A new day's sheds: one file and the pointer.
    await write(root, { "sheds/nyc/sheds.tsv": "day 2" });
    await publishFeeds(bucket, root, folders, { log: quiet });
    const second = pointer(bucket);
    expect(bucket.puts().slice(before)).toEqual([
      `d/${second?.feeds["sheds/nyc"]}/sheds/nyc/sheds.tsv`,
      "live/feeds.json",
    ]);
    expect(second?.previous["sheds/nyc"]).toBe(first?.feeds["sheds/nyc"]);
    expect(second?.feeds["ferry-schedule/nyc.bin"]).toBe(
      first?.feeds["ferry-schedule/nyc.bin"],
    );

    // A third day deletes the first, keeping the current and the one before.
    await write(root, { "sheds/nyc/sheds.tsv": "day 3" });
    const { dropped } = await publishFeeds(bucket, root, folders, {
      log: quiet,
    });
    expect(dropped).toEqual([first?.feeds["sheds/nyc"] ?? ""]);
    const shedCopies = [...bucket.objects.keys()].filter((key) =>
      key.endsWith("sheds.tsv"),
    );
    expect(shedCopies).toHaveLength(2);
  });

  test("a rival write between the read and the swap is redone on top of it", async () => {
    const root = await tree(FEEDS);
    const bucket = new FakeBucket();
    await write(root, { "search/nyc.bin.gz": "index" });
    await publishFeeds(bucket, root, ["search"], { log: quiet });
    await write(root, { "sheds/nyc/sheds.tsv": "rival's day" });
    let rivals = 1;
    bucket.beforeSend = (command) => {
      const input = (command as { input?: { Key?: string; IfMatch?: string } })
        .input;
      // The monthly job lands its pointer just before this one's conditional write.
      if (input?.Key === "live/feeds.json" && input.IfMatch && rivals > 0) {
        rivals -= 1;
        const current = pointer(bucket);
        bucket.write(
          "live/feeds.json",
          JSON.stringify({
            ...current,
            feeds: { ...current?.feeds, "addresses/nyc.bin.gz": "feedface" },
          }),
        );
      }
    };
    await publishFeeds(bucket, root, ["sheds"], { log: quiet });
    const merged = pointer(bucket);
    expect(merged?.feeds["addresses/nyc.bin.gz"]).toBe("feedface");
    expect(merged?.feeds["search/nyc.bin.gz"]).toBeDefined();
    expect(merged?.feeds["sheds/nyc"]).toBeDefined();
    // The shed file went up once, not once per attempt.
    expect(
      bucket.puts().filter((key) => key.endsWith("sheds.tsv")),
    ).toHaveLength(1);
  });

  test("a feed missing locally is left in the pointer unless pruned", async () => {
    const bucket = new FakeBucket();
    await publishFeeds(bucket, await tree(FEEDS), ["ferry-schedule"], {
      log: quiet,
    });
    const empty = await tree({ "sheds/nyc/sheds.tsv": "x" });
    await publishFeeds(bucket, empty, ["ferry-schedule"], { log: quiet });
    expect(pointer(bucket)?.feeds["ferry-schedule/nyc.bin"]).toBeDefined();
    await publishFeeds(bucket, empty, ["ferry-schedule"], {
      prune: true,
      log: quiet,
    });
    expect(pointer(bucket)?.feeds["ferry-schedule/nyc.bin"]).toBeUndefined();
  });

  test("a deploy's re-placed sheds go up early and the pointer moves only in finish", async () => {
    const root = await tree(FEEDS);
    const bucket = new FakeBucket();
    await publishFeeds(bucket, root, ["sheds"], { log: quiet });
    const daily = pointer(bucket)?.feeds["sheds/nyc"];
    await write(root, { "sheds/nyc/sheds.tsv": "re-placed" });
    const { feeds } = await hashData(root);
    const staged = await stageFeed(
      bucket,
      root,
      "sheds/nyc",
      feeds["sheds/nyc"].hash,
    );
    expect(bucket.objects.has(`d/${staged.hash}/sheds/nyc/sheds.tsv`)).toBe(
      true,
    );
    expect(pointer(bucket)?.feeds["sheds/nyc"]).toBe(daily);

    const manifest: Manifest = {
      sha: "f".repeat(40),
      at: "",
      base: "https://data.test/",
      units: {},
      pendingFeeds: { "sheds/nyc": staged.hash },
    };
    await finishDeploy(
      bucket,
      manifest,
      new Date(Date.UTC(2026, 10, 27)),
      { "sheds/nyc": staged },
      quiet,
    );
    const moved = pointer(bucket);
    expect(moved?.feeds["sheds/nyc"]).toBe(staged.hash);
    expect(moved?.previous["sheds/nyc"]).toBe(daily);
    expect(moved?.files["sheds/nyc"]).toEqual(["sheds/nyc/sheds.tsv"]);
  });

  test("a daily publish after the deploy's pull is replaced by the re-placed file, with a warning", async () => {
    const root = await tree(FEEDS);
    const bucket = new FakeBucket();
    await publishFeeds(bucket, root, ["sheds"], { log: quiet });
    const pulled = pointer(bucket)?.feeds["sheds/nyc"] ?? "";
    await write(root, { "sheds/nyc/sheds.tsv": "re-placed" });
    const staged = await stageFeed(
      bucket,
      root,
      "sheds/nyc",
      (await hashData(root)).feeds["sheds/nyc"].hash,
    );
    // The daily job lands its day, placed on the old graph, before the deploy finishes.
    await write(root, { "sheds/nyc/sheds.tsv": "the next day, old graph" });
    await publishFeeds(bucket, root, ["sheds"], { log: quiet });
    const lines: string[] = [];
    await finishDeploy(
      bucket,
      {
        sha: "e".repeat(40),
        at: "",
        base: "https://data.test/",
        units: {},
        pendingFeeds: { "sheds/nyc": staged.hash },
      },
      new Date(Date.UTC(2026, 10, 27)),
      { "sheds/nyc": { ...staged, pulled } },
      (line) => lines.push(line),
    );
    expect(pointer(bucket)?.feeds["sheds/nyc"]).toBe(staged.hash);
    expect(lines.some((line) => line.startsWith("::warning::sheds/nyc"))).toBe(
      true,
    );
  });

  test("staged sheds no deploy went live with are swept, and ones the pointer names stay", async () => {
    const root = await tree(FEEDS);
    const bucket = new FakeBucket();
    await write(root, { "sheds/nyc/sheds.tsv": "a deploy that failed" });
    const failed = await stageFeed(
      bucket,
      root,
      "sheds/nyc",
      (await hashData(root)).feeds["sheds/nyc"].hash,
    );
    await write(root, { "sheds/nyc/sheds.tsv": "a deploy that went live" });
    const live = await stageFeed(
      bucket,
      root,
      "sheds/nyc",
      (await hashData(root)).feeds["sheds/nyc"].hash,
    );
    const finish = (sha: string, day: number, pending: string[]) =>
      finishDeploy(
        bucket,
        {
          sha: sha.repeat(40),
          at: "",
          base: "https://data.test/",
          units: {},
          pendingFeeds: pending.length ? { "sheds/nyc": live.hash } : {},
        },
        new Date(Date.UTC(2026, 10, day)),
        pending.length ? { "sheds/nyc": live } : {},
        quiet,
      );
    await finish("1", 27, ["sheds/nyc"]);
    expect(bucket.objects.has(`done/${failed.hash}`)).toBe(false);
    expect(bucket.objects.has(`d/${failed.hash}/sheds/nyc/sheds.tsv`)).toBe(
      false,
    );
    // Two more deploys age its manifest out; the pointer still names it.
    await finish("2", 28, []);
    await finish("3", 29, []);
    expect(bucket.objects.has(`d/${live.hash}/sheds/nyc/sheds.tsv`)).toBe(true);
  });

  // A deploy whose live graph is `graph`, as finish leaves it: its manifest and its version file.
  function deployed(bucket: FakeBucket, graph: string, stamp: string): void {
    const unit = `v${stamp}`;
    bucket.write(
      `d/${unit}/routing/nyc.version.json`,
      JSON.stringify({ hash: graph, keyHash: "k" }),
    );
    bucket.write(
      `manifests/${stamp}-aaaaaaaaaaaa.json`,
      JSON.stringify({
        units: { "routing/nyc.version.json": { hash: unit } },
      }),
    );
  }

  test("a shed file placed on a graph the live deploy no longer serves is held back", async () => {
    const root = await tree(FEEDS);
    const bucket = new FakeBucket();
    deployed(bucket, "old-graph", "20261127T000000Z");
    const hold = (placedOn: Record<string, string>) => (unit: string) =>
      unit.startsWith("sheds/")
        ? shedHold(bucket, unit, placedOn)
        : Promise.resolve(null);
    await publishFeeds(bucket, root, ["sheds", "ferry-schedule"], {
      hold: hold({ "sheds/nyc": "old-graph" }),
      log: quiet,
    });
    const first = pointer(bucket)?.feeds["sheds/nyc"];
    expect(first).toBeDefined();

    // The deploy flips and publishes between this job's pointer read and its swap.
    await write(root, {
      "sheds/nyc/sheds.tsv": "a day on the old graph",
      "ferry-schedule/nyc.bin": "new boats",
    });
    let deploys = 1;
    bucket.beforeSend = (command) => {
      const input = (command as { input?: { Key?: string; IfMatch?: string } })
        .input;
      if (input?.Key === "live/feeds.json" && input.IfMatch && deploys > 0) {
        deploys -= 1;
        deployed(bucket, "new-graph", "20261128T000000Z");
        bucket.write("live/feeds.json", JSON.stringify(pointer(bucket)));
      }
    };
    await publishFeeds(bucket, root, ["sheds", "ferry-schedule"], {
      hold: hold({ "sheds/nyc": "old-graph" }),
      log: quiet,
    });
    // The retry found the new deploy: the sheds stay where it put them, the timetable still moves.
    const after = pointer(bucket);
    expect(after?.feeds["sheds/nyc"]).toBe(first);
    expect(after?.previous["ferry-schedule/nyc.bin"]).toBeDefined();

    // Placed on the live graph, the next day's file goes up.
    await publishFeeds(bucket, root, ["sheds"], {
      hold: hold({ "sheds/nyc": "new-graph" }),
      log: quiet,
    });
    expect(pointer(bucket)?.feeds["sheds/nyc"]).not.toBe(first);
  });
});
