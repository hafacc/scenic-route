import { describe, expect, test } from "bun:test";
import {
  DeleteObjectsCommand,
  GetObjectCommand,
  ListObjectsV2Command,
  PutObjectCommand,
} from "@aws-sdk/client-s3";
import { FakeBucket } from "./fake-bucket";
import {
  deletePrefix,
  getJson,
  listPrefix,
  putJsonIfMatch,
  putObject,
} from "./r2";

describe("the bucket helpers", () => {
  test("a put carries the content type and cache control for its key", async () => {
    const bucket = new FakeBucket();
    await putObject(bucket, "d/0123/tiles/shade/nyc/1/2/3.webp", "x");
    await putObject(bucket, "live/feeds.json", "{}");
    await putObject(bucket, "done/0123", "{}");
    expect(
      bucket.objects.get("d/0123/tiles/shade/nyc/1/2/3.webp"),
    ).toMatchObject({
      contentType: "image/webp",
      cacheControl: "public, max-age=31536000, immutable",
    });
    expect(bucket.objects.get("live/feeds.json")).toMatchObject({
      contentType: "application/json",
      cacheControl: "public, max-age=300",
    });
    expect(bucket.objects.get("done/0123")).toMatchObject({
      contentType: "application/octet-stream",
      cacheControl: "no-cache",
    });
  });

  test("a listing follows continuation tokens", async () => {
    const bucket = new FakeBucket({ pageSize: 2 });
    for (const name of ["a", "b", "c", "d", "e"]) {
      await putObject(bucket, `done/${name}`, name);
    }
    await putObject(bucket, "other/z", "z");
    const listed = await listPrefix(bucket, "done/");
    expect(listed.map(({ key }) => key)).toEqual([
      "done/a",
      "done/b",
      "done/c",
      "done/d",
      "done/e",
    ]);
    expect(bucket.calls(ListObjectsV2Command)).toBe(3);
  });

  test("deleting a prefix removes only its keys", async () => {
    const bucket = new FakeBucket();
    await putObject(bucket, "d/aa/one.bin", "1");
    await putObject(bucket, "d/aa/two.bin", "2");
    await putObject(bucket, "d/ab/one.bin", "3");
    expect(await deletePrefix(bucket, "d/aa/")).toBe(2);
    expect([...bucket.objects.keys()]).toEqual(["d/ab/one.bin"]);
    expect(bucket.calls(DeleteObjectsCommand)).toBe(1);
  });

  test("a missing key reads as null", async () => {
    expect(await getJson(new FakeBucket(), "live/feeds.json")).toBeNull();
  });

  test("conditional writes refuse a stale or absent ETag", async () => {
    const bucket = new FakeBucket();
    expect(
      await putJsonIfMatch(bucket, "live/feeds.json", { at: 1 }, null),
    ).toBe(true);
    expect(
      await putJsonIfMatch(bucket, "live/feeds.json", { at: 2 }, null),
    ).toBe(false);
    const first = await getJson<{ at: number }>(bucket, "live/feeds.json");
    expect(first?.value).toEqual({ at: 1 });
    expect(
      await putJsonIfMatch(
        bucket,
        "live/feeds.json",
        { at: 3 },
        first?.etag ?? "",
      ),
    ).toBe(true);
    expect(
      await putJsonIfMatch(
        bucket,
        "live/feeds.json",
        { at: 4 },
        first?.etag ?? "",
      ),
    ).toBe(false);
    expect((await getJson(bucket, "live/feeds.json"))?.value).toEqual({
      at: 3,
    });
    expect(bucket.calls(PutObjectCommand)).toBe(4);
    expect(bucket.calls(GetObjectCommand)).toBe(2);
  });
});
