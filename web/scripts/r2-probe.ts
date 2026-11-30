// Checks, once, that the bucket and its CDN behave as the data hosting assumes; run by r2-probe.yml.
// Writes only under probe/ and deletes it at the end.

import { createHash, randomBytes } from "node:crypto";
import { request } from "node:https";
import { brotliDecompressSync, gunzipSync, gzipSync } from "node:zlib";
import {
  deletePrefix,
  getJson,
  PUBLIC_BASE,
  putJsonIfMatch,
  putObject,
  r2Client,
} from "./r2";

const ALLOWED_ORIGIN = "https://scenic.hafa.cc";
const FOREIGN_ORIGIN = "https://example.com";
const IMMUTABLE = "public, max-age=31536000, immutable";
const POINTER = "public, max-age=300";
const PREFIX = `probe/${Date.now()}/`;

interface Sample {
  name: string;
  body: Uint8Array;
  cacheControl: string;
  // Whether the edge is expected to compress it on the way out.
  compressible: boolean;
}

function tsvLines(bytes: number): Uint8Array {
  const rows: string[] = [];
  let length = 0;
  for (let row = 0; length < bytes; row += 1) {
    const line = `${row}\t2026-11-27\t${(row * 7919) % 100_003}\tSIDEWALK SHED\n`;
    rows.push(line);
    length += line.length;
  }
  return new TextEncoder().encode(rows.join(""));
}

const SAMPLES: Sample[] = [
  {
    name: "sample.bin",
    body: randomBytes(64 * 1024),
    cacheControl: IMMUTABLE,
    compressible: false,
  },
  {
    name: "sample.bin.gz",
    body: gzipSync(tsvLines(256 * 1024)),
    cacheControl: IMMUTABLE,
    compressible: false,
  },
  {
    name: "sample.webp",
    body: randomBytes(16 * 1024),
    cacheControl: IMMUTABLE,
    compressible: false,
  },
  {
    name: "sample.tsv",
    body: tsvLines(2 * 1024 * 1024),
    cacheControl: IMMUTABLE,
    compressible: true,
  },
  {
    name: "feeds.json",
    body: new TextEncoder().encode(
      JSON.stringify({ feeds: { "sheds/nyc": "0123456789abcdef" } }),
    ),
    cacheControl: POINTER,
    compressible: true,
  },
];

interface Answer {
  status: number;
  headers: Record<string, string>;
  body: Buffer;
}

// node:https rather than fetch, which would inflate the body and hide what the edge sent.
function get(url: string, origin: string): Promise<Answer> {
  return new Promise((resolve, reject) => {
    const asked = request(
      url,
      { headers: { Origin: origin, "Accept-Encoding": "gzip, br" } },
      (response) => {
        const chunks: Buffer[] = [];
        response.on("data", (chunk: Buffer) => chunks.push(chunk));
        response.on("end", () =>
          resolve({
            status: response.statusCode ?? 0,
            headers: Object.fromEntries(
              Object.entries(response.headers).map(([name, value]) => [
                name,
                String(value),
              ]),
            ),
            body: Buffer.concat(chunks),
          }),
        );
        response.on("error", reject);
      },
    );
    asked.on("error", reject);
    asked.end();
  });
}

const SHOWN = [
  "content-type",
  "cache-control",
  "content-encoding",
  "content-length",
  "access-control-allow-origin",
  "cf-cache-status",
  "age",
  "etag",
];

function sha(bytes: Uint8Array): string {
  return createHash("sha256").update(bytes).digest("hex").slice(0, 16);
}

const failures: string[] = [];

function gate(ok: boolean, what: string): void {
  console.log(`${ok ? "PASS" : "FAIL"} ${what}`);
  if (!ok) {
    failures.push(what);
  }
}

function inflate(answer: Answer): Uint8Array {
  const encoding = answer.headers["content-encoding"];
  if (encoding === "gzip") {
    return gunzipSync(answer.body);
  } else if (encoding === "br") {
    return brotliDecompressSync(answer.body);
  } else {
    return answer.body;
  }
}

const client = r2Client();
try {
  for (const sample of SAMPLES) {
    await putObject(client, `${PREFIX}${sample.name}`, sample.body, {
      cacheControl: sample.cacheControl,
    });
  }
  gate(true, "credentials, endpoint and bucket accept writes");

  for (const sample of SAMPLES) {
    const url = `${PUBLIC_BASE}${PREFIX}${sample.name}`;
    console.log(
      `\n${url} (stored ${sample.body.length} bytes, ${sha(sample.body)})`,
    );
    for (const origin of [
      ALLOWED_ORIGIN,
      ALLOWED_ORIGIN,
      FOREIGN_ORIGIN,
      FOREIGN_ORIGIN,
      ALLOWED_ORIGIN,
    ]) {
      const answer = await get(url, origin);
      const shown = SHOWN.map(
        (name) => `${name}=${answer.headers[name] ?? "-"}`,
      ).join(" ");
      console.log(`  ${origin} ${answer.status} ${shown}`);
      const allowed = answer.headers["access-control-allow-origin"];
      if (origin === ALLOWED_ORIGIN) {
        gate(
          allowed === ALLOWED_ORIGIN,
          `${sample.name}: allow-origin for ${origin}`,
        );
      } else {
        gate(
          allowed === undefined,
          `${sample.name}: no allow-origin for ${origin}`,
        );
      }
      gate(answer.status === 200, `${sample.name}: 200`);
      gate(
        (answer.headers["content-type"] ?? "").startsWith(
          sample.name.endsWith(".json")
            ? "application/json"
            : sample.name.endsWith(".tsv")
              ? "text/plain"
              : sample.name.endsWith(".webp")
                ? "image/webp"
                : "application/octet-stream",
        ),
        `${sample.name}: Content-Type as stored`,
      );
      // Reported, not gated: the zone's Browser Cache TTL may raise a short max-age.
      if (answer.headers["cache-control"] !== sample.cacheControl) {
        console.log(
          `  NOTE ${sample.name}: stored Cache-Control "${sample.cacheControl}" arrived as "${answer.headers["cache-control"]}"`,
        );
      }
      const encoding = answer.headers["content-encoding"];
      if (sample.compressible) {
        gate(
          encoding === "gzip" || encoding === "br",
          `${sample.name}: compressed by the edge (else store sheds.tsv gzipped)`,
        );
      } else {
        gate(encoding === undefined, `${sample.name}: no Content-Encoding`);
      }
      gate(
        sha(inflate(answer)) === sha(sample.body),
        `${sample.name}: identical bytes`,
      );
    }
  }

  const missing = await get(
    `${PUBLIC_BASE}${PREFIX}absent.bin`,
    ALLOWED_ORIGIN,
  );
  console.log(
    `\nabsent.bin ${missing.status} allow-origin=${missing.headers["access-control-allow-origin"] ?? "-"}`,
  );
  gate(missing.status === 404, "a missing key is a 404");
  gate(
    missing.headers["access-control-allow-origin"] === ALLOWED_ORIGIN,
    "a 404 carries the allow-origin header",
  );

  const pointer = `${PREFIX}pointer.json`;
  gate(
    await putJsonIfMatch(client, pointer, { at: 1 }, null),
    "create with If-None-Match: * succeeds",
  );
  gate(
    !(await putJsonIfMatch(client, pointer, { at: 2 }, null)),
    "a second create is refused (412)",
  );
  const first = await getJson<{ at: number }>(client, pointer);
  gate(first?.value.at === 1, "the pointer reads back over the S3 API");
  gate(
    await putJsonIfMatch(client, pointer, { at: 3 }, first?.etag ?? ""),
    "a write naming the current ETag succeeds",
  );
  gate(
    !(await putJsonIfMatch(client, pointer, { at: 4 }, first?.etag ?? "")),
    "a write naming a stale ETag is refused (412)",
  );
  const last = await getJson<{ at: number }>(client, pointer);
  gate(last?.value.at === 3, "the refused write changed nothing");
} finally {
  const removed = await deletePrefix(client, PREFIX);
  console.log(`\ndeleted ${removed} probe objects`);
}

if (failures.length > 0) {
  console.log(`\n${failures.length} checks failed:\n${failures.join("\n")}`);
  process.exit(1);
} else {
  console.log("\nevery check passed");
}
