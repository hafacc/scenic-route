// The trees switched off in the pollen layer, by key; the same set drives pollen routing.

const STORAGE_KEY = "scenic-route:pollen-off";

const NONE: ReadonlySet<string> = new Set();

// Swapped for a new Set on change, so a subscriber sees a fresh reference exactly then.
let off: ReadonlySet<string> = load();
const listeners = new Set<() => void>();

function load(): ReadonlySet<string> {
  try {
    const stored = globalThis.localStorage?.getItem(STORAGE_KEY);
    const parsed: unknown = stored ? JSON.parse(stored) : null;
    return Array.isArray(parsed)
      ? new Set(parsed.filter((key) => typeof key === "string"))
      : NONE;
  } catch {
    return NONE;
  }
}

function adopt(next: ReadonlySet<string>): void {
  off = next;
  try {
    globalThis.localStorage?.setItem(STORAGE_KEY, JSON.stringify([...next]));
  } catch {
    // Storage may be full or blocked; the choice still holds for this page.
  }
  for (const listener of listeners) {
    listener();
  }
}

// The keys switched off.
export function getPollenOff(): ReadonlySet<string> {
  return off;
}

// Switches one key on or off.
export function togglePollen(key: string): void {
  const next = new Set(off);
  if (!next.delete(key)) {
    next.add(key);
  }
  adopt(next);
}

// Switches every key on, or every one of `keys` off.
export function setAllPollen(on: boolean, keys: readonly string[]): void {
  adopt(on ? NONE : new Set(keys));
}

// Replaces the set, as a shared link does.
export function setPollenOff(keys: readonly string[]): void {
  adopt(new Set(keys));
}

// Calls `listener` on every change; returns the unsubscribe.
export function subscribePollenFilter(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
