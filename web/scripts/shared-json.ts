// The files in shared/, which the native apps read: JSON with sorted keys, so a rerun writes no diff.

import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

/** The repo's shared/ folder, beside web/. */
export const SHARED_DIR = join(import.meta.dirname, "../../shared");
/** Where the exported fixtures go. */
export const FIXTURES_DIR = join(SHARED_DIR, "fixtures");

const INDENT = "  ";
// An array or object of plain values goes on one line while it fits; the files are read by people too.
const INLINE_WIDTH = 120;

function isPlain(value: unknown): boolean {
  return value === null || typeof value !== "object";
}

function render(value: unknown, depth: number): string {
  if (isPlain(value)) {
    const text = JSON.stringify(value);
    if (text === undefined) {
      throw new Error(`${String(value)} has no JSON form`);
    }
    return text;
  }
  const pad = INDENT.repeat(depth + 1);
  const close = INDENT.repeat(depth);
  if (Array.isArray(value)) {
    if (value.length === 0) {
      return "[]";
    }
    if (value.every(isPlain)) {
      const texts = value.map((item) => render(item, 0));
      const inline = `[${texts.join(", ")}]`;
      if (inline.length + pad.length <= INLINE_WIDTH) {
        return inline;
      }
      // Too long for one line: as many to a line as fit, rather than one apiece.
      const lines: string[] = [];
      let line = "";
      for (const text of texts) {
        if (
          line !== "" &&
          pad.length + line.length + text.length + 2 > INLINE_WIDTH
        ) {
          lines.push(`${pad}${line}`);
          line = "";
        }
        line = line === "" ? `${text},` : `${line} ${text},`;
      }
      lines.push(`${pad}${line.slice(0, -1)}`);
      return `[\n${lines.join("\n")}\n${close}]`;
    }
    const items = value.map((item) => `${pad}${render(item, depth + 1)}`);
    return `[\n${items.join(",\n")}\n${close}]`;
  }
  const entries = Object.entries(value as Record<string, unknown>)
    .filter(([, item]) => item !== undefined)
    .sort(([left], [right]) => (left < right ? -1 : left > right ? 1 : 0));
  if (entries.length === 0) {
    return "{}";
  }
  if (entries.every(([, item]) => isPlain(item))) {
    const fields = entries.map(
      ([key, item]) => `${JSON.stringify(key)}: ${render(item, 0)}`,
    );
    const inline = `{ ${fields.join(", ")} }`;
    if (inline.length + pad.length <= INLINE_WIDTH) {
      return inline;
    }
  }
  const lines = entries.map(
    ([key, item]) => `${pad}${JSON.stringify(key)}: ${render(item, depth + 1)}`,
  );
  return `{\n${lines.join(",\n")}\n${close}}`;
}

/** JSON with keys sorted at every level, undefined fields dropped and short plain arrays inline. */
export function stableJson(value: unknown): string {
  return `${render(value, 0)}\n`;
}

/** Writes `value` as stable JSON to `shared/fixtures/<name>`. */
export async function writeFixture(
  name: string,
  value: unknown,
): Promise<string> {
  const path = join(FIXTURES_DIR, name);
  await mkdir(dirname(path), { recursive: true });
  await writeFile(path, stableJson(value));
  return path;
}
