// An in-memory stand-in for the bucket's S3 API, for the uploader's tests.

import {
  DeleteObjectsCommand,
  GetObjectCommand,
  ListObjectsV2Command,
  PutObjectCommand,
} from "@aws-sdk/client-s3";
import type { S3Like } from "./r2";

export interface StoredObject {
  body: Uint8Array;
  contentType: string | undefined;
  cacheControl: string | undefined;
  etag: string;
}

function failure(status: number, name: string): Error {
  return Object.assign(new Error(name), {
    name,
    $metadata: { httpStatusCode: status },
  });
}

export class FakeBucket implements S3Like {
  readonly objects = new Map<string, StoredObject>();
  private readonly sent: unknown[] = [];
  private readonly pageSize: number;
  private version = 0;
  // Runs before each command, so a test can slip in a rival writer.
  beforeSend: ((command: unknown) => void) | null = null;

  constructor({ pageSize = 1000 }: { pageSize?: number } = {}) {
    this.pageSize = pageSize;
  }

  calls(kind: abstract new (...args: never[]) => unknown): number {
    return this.sent.filter((command) => command instanceof kind).length;
  }

  // The keys every PutObject named, in order.
  puts(): string[] {
    return this.sent
      .filter((command) => command instanceof PutObjectCommand)
      .map((command) => (command as PutObjectCommand).input.Key ?? "");
  }

  write(key: string, body: Uint8Array | string): void {
    const bytes =
      typeof body === "string" ? new TextEncoder().encode(body) : body;
    this.objects.set(key, {
      body: bytes,
      contentType: undefined,
      cacheControl: undefined,
      etag: `"v${(this.version += 1)}"`,
    });
  }

  // biome-ignore lint/suspicious/noExplicitAny: mirrors S3Like.
  async send(command: any): Promise<any> {
    this.beforeSend?.(command);
    this.sent.push(command);
    if (command instanceof PutObjectCommand) {
      const { Key, Body, ContentType, CacheControl, IfMatch, IfNoneMatch } =
        command.input;
      const key = Key ?? "";
      const existing = this.objects.get(key);
      if (IfNoneMatch === "*" && existing) {
        throw failure(412, "PreconditionFailed");
      }
      if (IfMatch !== undefined && existing?.etag !== IfMatch) {
        throw failure(412, "PreconditionFailed");
      }
      this.write(key, Body as Uint8Array | string);
      const stored = this.objects.get(key);
      if (stored) {
        stored.contentType = ContentType;
        stored.cacheControl = CacheControl;
      }
      return { ETag: stored?.etag };
    }
    if (command instanceof GetObjectCommand) {
      const stored = this.objects.get(command.input.Key ?? "");
      if (!stored) {
        throw failure(404, "NoSuchKey");
      }
      return {
        ETag: stored.etag,
        Body: {
          transformToString: async () => new TextDecoder().decode(stored.body),
        },
      };
    }
    if (command instanceof ListObjectsV2Command) {
      const prefix = command.input.Prefix ?? "";
      const keys = [...this.objects.keys()]
        .filter((key) => key.startsWith(prefix))
        .sort();
      const start = Number(command.input.ContinuationToken ?? 0);
      const page = keys.slice(start, start + this.pageSize);
      const next = start + page.length;
      return {
        Contents: page.map((key) => ({
          Key: key,
          Size: this.objects.get(key)?.body.length,
        })),
        IsTruncated: next < keys.length,
        NextContinuationToken: next < keys.length ? String(next) : undefined,
      };
    }
    if (command instanceof DeleteObjectsCommand) {
      for (const { Key } of command.input.Delete?.Objects ?? []) {
        this.objects.delete(Key ?? "");
      }
      return { Errors: [] };
    }
    throw new Error(`the fake bucket has no ${command.constructor.name}`);
  }
}
