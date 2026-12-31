import { afterAll, expect, test } from "bun:test";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { FakeBucket } from "./fake-bucket";
import { POINTER_KEY, type Pointer, publishFeeds } from "./feeds";
import { type Run, SEARCH_FOLDERS, updateSearch } from "./update-search";

const CITIES = ["nyc", "sf", "stl"];
const roots: string[] = [];

afterAll(async () => {
  for (const root of roots) {
    await rm(root, { recursive: true, force: true });
  }
});

async function write(
  root: string,
  cities: readonly string[],
  month: string,
): Promise<void> {
  for (const folder of SEARCH_FOLDERS) {
    await mkdir(join(root, folder), { recursive: true });
    for (const city of cities) {
      await writeFile(
        join(root, folder, `${city}.bin.gz`),
        `${folder} ${city} ${month}`,
      );
    }
  }
}

function pointer(bucket: FakeBucket): Pointer {
  const stored = bucket.objects.get(POINTER_KEY);
  return JSON.parse(new TextDecoder().decode(stored?.body));
}

for (const failing of ["update-addresses", "update-search-index", "test"]) {
  test(`a city whose ${failing} fails keeps its live files, and the rest move`, async () => {
    const root = await mkdtemp(join(tmpdir(), "update-search-"));
    roots.push(root);
    const bucket = new FakeBucket();
    await write(root, CITIES, "november");
    await publishFeeds(bucket, root, SEARCH_FOLDERS, { log: () => {} });
    const before = pointer(bucket);
    const puts = bucket.puts().length;

    const run: Run = async (command, env) => {
      const city = env.TEST_CITY ?? env.SEARCH_CITIES ?? command[3];
      await write(root, [city], "december");
      return !(city === "nyc" && command.includes(failing));
    };
    expect(await updateSearch(CITIES, root, run)).toEqual(["nyc"]);
    await publishFeeds(bucket, root, SEARCH_FOLDERS, { log: () => {} });

    const after = pointer(bucket);
    for (const folder of SEARCH_FOLDERS) {
      const unit = (city: string): string => `${folder}/${city}.bin.gz`;
      expect(after.feeds[unit("nyc")]).toBe(before.feeds[unit("nyc")]);
      expect(after.feeds[unit("sf")]).not.toBe(before.feeds[unit("sf")]);
      expect(after.feeds[unit("stl")]).not.toBe(before.feeds[unit("stl")]);
    }
    expect(
      bucket
        .puts()
        .slice(puts)
        .filter((key) => key.includes("nyc")),
    ).toEqual([]);
  });
}
