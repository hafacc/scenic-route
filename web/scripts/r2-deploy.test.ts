import { afterAll, describe, expect, test } from "bun:test";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { hashData } from "./data-units";
import { FakeBucket } from "./fake-bucket";
import { publishFeeds } from "./feeds";
import { putObject } from "./r2";
import { finishDeploy, type Manifest, uploadUnits } from "./r2-deploy";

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
  "sheds/nyc/inputs.json": "{}",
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

    // A stamp or the shed gate's record changing moves nothing.
    const stamped = await hashData(
      await tree({
        ...DATA,
        "tiles/shade/nyc/.stamp-shade": "new stamp",
        "sheds/nyc/inputs.json": '{"new": true}',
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
    // Feeds, stamps and the shed gate's record never go up with a deploy.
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
      };
      deploys.push(manifest);
      await finishDeploy(
        bucket,
        manifest,
        new Date(Date.UTC(2026, 10, 27 + day)),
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
});
