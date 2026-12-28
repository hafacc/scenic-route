import { execFileSync } from "node:child_process";
import { statSync } from "node:fs";
import { readFile } from "node:fs/promises";
import type { IncomingMessage, ServerResponse } from "node:http";
import { join } from "node:path";
import adapter from "@sveltejs/adapter-static";
import { sveltekit } from "@sveltejs/kit/vite";
import tailwindcss from "@tailwindcss/vite";
import { Features } from "lightningcss";
import {
  createLogger,
  defineConfig,
  loadEnv,
  type Plugin,
  type UserConfig,
} from "vite";
import { cacheControl, contentType } from "./scripts/content-type.ts";
import { dataConfig } from "./scripts/data-config.ts";
import {
  DATA_UNITS_PATH,
  hashesOf,
  PUBLIC_DIR,
  readDataUnits,
} from "./scripts/data-units.ts";

// Every `process.env.NEXT_PUBLIC_*` that src/ reads (the names predate Vite); an unset one must still compile to `undefined`.
const PUBLIC_ENV = ["NEXT_PUBLIC_PROTOMAPS_KEY"];

// The same stamp scripts/build-sw.ts gives the worker, so one deploy has one version.
function version(): string {
  const fromCi = process.env.GITHUB_SHA;
  if (fromCi) {
    return fromCi;
  }
  return execFileSync("git", ["rev-parse", "HEAD"], {
    cwd: import.meta.dirname,
    encoding: "utf8",
  }).trim();
}

// Warnings are errors: Vite's and Rolldown's reach this logger, Svelte's reach `onwarn` below.
let warned = false;
const logger = createLogger();
const { warn, warnOnce } = logger;
logger.warn = (message, options) => {
  warned = true;
  warn(message, options);
};
logger.warnOnce = (message, options) => {
  warned = true;
  warnOnce(message, options);
};

// Fails at the end rather than on the first warning, so one build prints them all.
const failOnWarning: Plugin = {
  name: "fail-on-warning",
  apply: "build",
  closeBundle() {
    if (warned) {
      throw new Error("the build warned, and warnings are errors");
    }
  },
};

// The path under public/ a request names, hashed (`d/<hash>/<path>`, the hash ignored) or plain.
function dataPath(pathname: string): string | null {
  const hashed = /^d\/[^/]+\/(.+)$/.exec(pathname);
  if (hashed) {
    return hashed[1];
  }
  const head = pathname.split("/", 1)[0];
  const isDir = (): boolean => {
    try {
      return statSync(join(PUBLIC_DIR, head)).isDirectory();
    } catch {
      return false;
    }
  };
  return head !== "" && pathname.includes("/") && isDir() ? pathname : null;
}

function send(
  response: ServerResponse,
  status: number,
  key: string,
  body: Uint8Array | string,
): void {
  response.statusCode = status;
  response.setHeader("Content-Type", contentType(key));
  response.setHeader("Cache-Control", cacheControl(key));
  response.end(body);
}

// public/ as the bucket would serve it, with the bucket's headers: sirv would label every `*.gz` with a
// Content-Encoding, so the browser would inflate the search files the app inflates itself.
// A missing file is a real 404, never the app's page, since the sparse pyramids depend on it.
async function serveData(
  request: IncomingMessage,
  response: ServerResponse,
  next: () => void,
): Promise<void> {
  if (request.method !== "GET" && request.method !== "HEAD") {
    next();
    return;
  }
  const pathname = decodeURIComponent(
    new URL(request.url ?? "/", "http://local").pathname,
  ).slice(1);
  if (pathname === "live/feeds.json") {
    const units = await readDataUnits().catch(() => null);
    if (units === null) {
      send(response, 404, pathname, `no ${DATA_UNITS_PATH}`);
    } else {
      send(
        response,
        200,
        pathname,
        JSON.stringify({ feeds: hashesOf(units.feeds) }),
      );
    }
    return;
  }
  // A unit's marker exists while the last data-units run names it, as the bucket keeps it while a manifest does.
  const marker = /^done\/([0-9a-f]+)$/.exec(pathname);
  if (marker) {
    const units = await readDataUnits().catch(() => null);
    const named =
      units !== null &&
      Object.values(units.deploy).some(({ hash }) => hash === marker[1]);
    send(response, named ? 200 : 404, pathname, named ? "{}" : "");
    return;
  }
  const path = dataPath(pathname);
  if (path === null) {
    next();
    return;
  }
  const body = path.split("/").some((segment) => segment.startsWith("."))
    ? null
    : await readFile(join(PUBLIC_DIR, path)).catch(() => null);
  if (body === null) {
    send(response, 404, pathname, "");
  } else {
    send(response, 200, pathname, body);
  }
}

// The export's own files first, as Pages serves them: SvelteKit's preview would answer sw.js with
// static/'s no-op stub, and the worker's precache names pages it does not serve by file name.
async function serveExport(
  request: IncomingMessage,
  response: ServerResponse,
  next: () => void,
): Promise<void> {
  const pathname = decodeURIComponent(
    new URL(request.url ?? "/", "http://local").pathname,
  ).slice(1);
  const body =
    pathname === "" || pathname.split("/").includes("..")
      ? null
      : await readFile(join(import.meta.dirname, "out", pathname)).catch(
          () => null,
        );
  if (body === null) {
    next();
  } else {
    response.setHeader("Content-Type", exportType(pathname));
    response.setHeader("Cache-Control", "no-cache");
    response.end(body);
  }
}

function exportType(path: string): string {
  const types: Record<string, string> = {
    ".html": "text/html; charset=utf-8",
    ".js": "text/javascript",
    ".css": "text/css",
    ".json": "application/json",
    ".webmanifest": "application/manifest+json",
    ".svg": "image/svg+xml",
    ".png": "image/png",
    ".txt": "text/plain; charset=utf-8",
    ".xml": "application/xml",
    ".wasm": "application/wasm",
  };
  return types[path.slice(path.lastIndexOf("."))] ?? "application/octet-stream";
}

const localData: Plugin = {
  name: "local-data",
  configureServer(server) {
    server.middlewares.use((request, response, next) => {
      void serveData(request, response, next);
    });
  },
  configurePreviewServer(server) {
    server.middlewares.use((request, response, next) => {
      void serveExport(request, response, () => {
        void serveData(request, response, next);
      });
    });
  },
};

export default defineConfig(async ({ command, mode }): Promise<UserConfig> => {
  const env = loadEnv(mode, import.meta.dirname, "NEXT_PUBLIC_");
  // `svelte-kit sync` and svelte-check load this config but bundle nothing, so they need no unit map.
  const bundles = !process.argv.some((argument) =>
    /^sync$|\bsvelte-check$/.test(argument),
  );
  const data = bundles ? await dataConfig(command) : null;
  return {
    plugins: [
      localData,
      tailwindcss(),
      sveltekit({
        adapter: adapter({ pages: "out", assets: "out", strict: true }),
        // public/ is the data build folder alone, served by `localData` and never copied into out/.
        files: { assets: "static" },
        paths: {
          relative: false,
        },
        version: { name: version() },
        onwarn(warning, defaultHandler) {
          warned = true;
          defaultHandler(warning);
        },
      }),
      failOnWarning,
    ],
    customLogger: logger,
    // An origin the bucket's CORS list allows, as is preview's 4173.
    server: { port: 5173 },
    // The workers are bundled apart, and take none of `build`'s options.
    worker: {
      format: "es",
      rolldownOptions: { checks: { bundlerTimings: false } },
    },
    // Or the minifier turns the `min-width` queries Tailwind lowered back into range syntax.
    css: { lightningcss: { include: Features.MediaRangeSyntax } },
    build: {
      // Vite's defaults start at Firefox 114, which needs no fallback for `oklch()`; these keep it.
      cssTarget: ["chrome111", "edge111", "firefox111", "safari16.4"],
      // Every asset stays a file: MapLibre's worker must load from a same-origin URL, never a data URI.
      assetsInlineLimit: 0,
      // MapLibre GL is about 1.1 MB minified as one chunk, loaded lazily with the map.
      chunkSizeWarningLimit: 1200,
      rolldownOptions: {
        // Plugin time as a share of the build is the machine's speed, not a fault in the code.
        checks: { bundlerTimings: false },
        output: {
          codeSplitting: {
            // Firebase gets its own chunk, shared by both pages and still loaded eagerly.
            groups: [
              {
                name: "firebase",
                test: /[\\/]node_modules[\\/]@?firebase[\\/]/,
              },
            ],
          },
        },
      },
    },
    define: {
      "process.env.NODE_ENV": JSON.stringify(
        command === "build" ? "production" : "development",
      ),
      ...Object.fromEntries(
        PUBLIC_ENV.map((name) => [
          `process.env.${name}`,
          JSON.stringify(env[name]) ?? "undefined",
        ]),
      ),
      // Where a built shell reads its data, and the unit hashes it names; both undefined under `vite dev`.
      "process.env.DATA_BASE": data ? JSON.stringify(data.base) : "undefined",
      "process.env.DATA_UNITS": data ? JSON.stringify(data.units) : "undefined",
    },
  };
});
