import type { OverlayId } from "./registry";

// Renderers turn a 404 into an empty tile, so an error means unreachable rather than empty.

const EMPTY: ReadonlySet<OverlayId> = new Set();

// Keyed per map layer, since several stand behind one menu row and load independently.
const failing = new Map<OverlayId, Set<symbol>>();

let unreachable: ReadonlySet<OverlayId> = EMPTY;
const listeners = new Set<() => void>();

function republish(): void {
  const next = new Set(failing.keys());
  if (
    next.size === unreachable.size &&
    [...next].every((id) => unreachable.has(id))
  ) {
    return;
  }
  unreachable = next;
  for (const listener of listeners) {
    listener();
  }
}

function reportLayerStatus(
  overlay: OverlayId,
  layer: symbol,
  reachable: boolean,
): void {
  const layers = failing.get(overlay);
  if (reachable) {
    layers?.delete(layer);
    if (layers?.size === 0) {
      failing.delete(overlay);
    }
  } else if (layers) {
    layers.add(layer);
  } else {
    failing.set(overlay, new Set([layer]));
  }
  republish();
}

export function subscribeUnreachableLayers(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

// For a layer whose manifest fails, so it never mounts a tile to report through.
export function reportLayerData(
  overlay: OverlayId,
  token: symbol,
  reachable: boolean,
): void {
  reportLayerStatus(overlay, token, reachable);
}

// For a layer drawn from one file rather than tiles: says so when the file fails, and asks again once online.
export function loadLayerData<Data>(
  overlay: OverlayId,
  load: () => Promise<Data>,
  use: (data: Data) => void,
  network: Pick<
    EventTarget,
    "addEventListener" | "removeEventListener"
  > = globalThis,
): () => void {
  const token = Symbol(overlay);
  let state: "pending" | "ok" | "failed" | "removed" = "pending";
  // Only the newest attempt may settle the state: an older one arriving late is not news.
  let generation = 0;
  const attempt = (): void => {
    generation += 1;
    const mine = generation;
    state = "pending";
    load().then(
      (data) => {
        if (mine === generation && state === "pending") {
          state = "ok";
          use(data);
          reportLayerStatus(overlay, token, true);
        }
      },
      () => {
        if (mine === generation && state === "pending") {
          state = "failed";
          reportLayerStatus(overlay, token, false);
        }
      },
    );
  };
  // A phone regains signal many times a walk; data that loaded is not loaded again for it.
  const online = (): void => {
    if (state === "failed") {
      attempt();
    }
  };
  network.addEventListener("online", online);
  attempt();
  return () => {
    state = "removed";
    network.removeEventListener("online", online);
    // Removal isn't evidence about reachability.
    reportLayerStatus(overlay, token, true);
  };
}

export function unreachableLayers(): ReadonlySet<OverlayId> {
  return unreachable;
}

/** A badge for one map source: `report` its verdict after each burst of tiles; `detach` clears it. */
export function watchSourceStatus(overlay: OverlayId): {
  report: (reachable: boolean) => void;
  detach: () => void;
} {
  const token = Symbol(overlay);
  return {
    report: (reachable) => {
      reportLayerStatus(overlay, token, reachable);
    },
    // Removal isn't evidence about reachability.
    detach: () => {
      reportLayerStatus(overlay, token, true);
    },
  };
}
