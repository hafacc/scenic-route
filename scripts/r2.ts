// The bucket the map's data is served from, through the S3 API; only CI holds the write key.

import {
  DeleteObjectsCommand,
  GetObjectCommand,
  ListObjectsV2Command,
  PutObjectCommand,
  S3Client,
} from "@aws-sdk/client-s3";
import { cacheControl, contentType } from "./content-type.ts";

export const BUCKET = "scenic-route";
// Public reads go through the CDN; writes and the pointer's conditional read never do.
export const PUBLIC_BASE = "https://data.scenic.hafa.cc/";

// The one method the helpers use, so tests can hand in a fake.
export interface S3Like {
  // biome-ignore lint/suspicious/noExplicitAny: each command has its own output type, and the helpers narrow it.
  send(command: any): Promise<any>;
}

const KEYS = ["R2_ACCOUNT_ID", "R2_ACCESS_KEY_ID", "R2_SECRET_ACCESS_KEY"];

/** Fails before any request when the job was not handed the secrets. */
export function r2Client(): S3Client {
  const missing = KEYS.filter((name) => !process.env[name]);
  if (missing.length > 0) {
    throw new Error(
      `${missing.join(", ")} unset: only the CI jobs hold the bucket's write key`,
    );
  }
  return new S3Client({
    region: "auto",
    endpoint: `https://${process.env.R2_ACCOUNT_ID}.r2.cloudflarestorage.com`,
    credentials: {
      accessKeyId: process.env.R2_ACCESS_KEY_ID ?? "",
      secretAccessKey: process.env.R2_SECRET_ACCESS_KEY ?? "",
    },
    // Newer SDKs add checksums by default that R2 does not all accept; nothing here needs them.
    requestChecksumCalculation: "WHEN_REQUIRED",
    responseChecksumValidation: "WHEN_REQUIRED",
  });
}

/** Content-Type by the path inside the key, Cache-Control by the key. */
export async function putObject(
  client: S3Like,
  key: string,
  body: Uint8Array | string,
  options: {
    ifMatch?: string;
    ifNoneMatch?: string;
    cacheControl?: string;
  } = {},
): Promise<void> {
  await client.send(
    new PutObjectCommand({
      Bucket: BUCKET,
      Key: key,
      Body: body,
      ContentType: contentType(key),
      CacheControl: options.cacheControl ?? cacheControl(key),
      IfMatch: options.ifMatch,
      IfNoneMatch: options.ifNoneMatch,
    }),
  );
}

export interface Listed {
  key: string;
  size: number;
}

/** List every key under a prefix, a page at a time. */
export async function listPrefix(
  client: S3Like,
  prefix: string,
): Promise<Listed[]> {
  const listed: Listed[] = [];
  let token: string | undefined;
  do {
    const page = await client.send(
      new ListObjectsV2Command({
        Bucket: BUCKET,
        Prefix: prefix,
        ContinuationToken: token,
      }),
    );
    for (const entry of page.Contents ?? []) {
      listed.push({ key: entry.Key, size: entry.Size ?? 0 });
    }
    token = page.IsTruncated ? page.NextContinuationToken : undefined;
  } while (token);
  return listed;
}

// The API takes at most 1,000 keys per call.
const DELETE_BATCH = 1000;

/** Delete the given keys, a thousand per request. */
export async function deleteKeys(
  client: S3Like,
  keys: readonly string[],
): Promise<void> {
  for (let start = 0; start < keys.length; start += DELETE_BATCH) {
    const batch = keys.slice(start, start + DELETE_BATCH);
    const result = await client.send(
      new DeleteObjectsCommand({
        Bucket: BUCKET,
        Delete: { Objects: batch.map((key) => ({ Key: key })), Quiet: true },
      }),
    );
    const failed = result.Errors ?? [];
    if (failed.length > 0) {
      throw new Error(
        `could not delete ${failed.length} keys, the first ${failed[0].Key}: ${failed[0].Message}`,
      );
    }
  }
}

/** Delete every key under a prefix. */
export async function deletePrefix(
  client: S3Like,
  prefix: string,
): Promise<number> {
  const keys = (await listPrefix(client, prefix)).map(({ key }) => key);
  await deleteKeys(client, keys);
  return keys.length;
}

function statusOf(error: unknown): number | undefined {
  return (error as { $metadata?: { httpStatusCode?: number } })?.$metadata
    ?.httpStatusCode;
}

/** Null for a missing key; the ETag is what a conditional write names. */
export async function getJson<Value>(
  client: S3Like,
  key: string,
): Promise<{ value: Value; etag: string } | null> {
  try {
    const response = await client.send(
      new GetObjectCommand({ Bucket: BUCKET, Key: key }),
    );
    const text: string = await response.Body.transformToString();
    return { value: JSON.parse(text) as Value, etag: response.ETag };
  } catch (error) {
    if (statusOf(error) === 404) {
      return null;
    } else {
      throw error;
    }
  }
}

/**
 * False when another writer got there first (412), so the caller re-reads and redoes its change.
 */
export async function putJsonIfMatch(
  client: S3Like,
  key: string,
  value: unknown,
  etag: string | null,
): Promise<boolean> {
  try {
    await putObject(
      client,
      key,
      `${JSON.stringify(value)}\n`,
      etag === null ? { ifNoneMatch: "*" } : { ifMatch: etag },
    );
    return true;
  } catch (error) {
    if (statusOf(error) === 412) {
      return false;
    } else {
      throw error;
    }
  }
}

/** Runs `work` over `items` with at most `limit` in flight. */
export async function pooled<Item>(
  items: readonly Item[],
  limit: number,
  work: (item: Item) => Promise<void>,
): Promise<void> {
  let next = 0;
  const lanes = Array.from(
    { length: Math.min(limit, items.length) },
    async () => {
      while (next < items.length) {
        const item = items[next];
        next += 1;
        await work(item);
      }
    },
  );
  await Promise.all(lanes);
}
