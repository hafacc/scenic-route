<script module lang="ts">
import * as SunCalc from "suncalc";
import { untrack } from "svelte";
import { activeCity } from "../src/cities";
import { fetchData } from "../src/data/url";
import { SHADE_FADE_MS } from "../src/map/style";
import { tileZoom } from "../src/map/zoom";
import { reportLayerData } from "../src/overlays/status";
import {
  getResolvedDate,
  isPickerOpen,
  subscribeRouteTime,
} from "../src/route-time/store";
import { loadGraph } from "../src/routing/graph";
import { loadSheds, shedDay } from "../src/routing/sheds";
import { canopyTau } from "../src/shade/phenology";
import { declinationOf, hourAngleOf, seasonBand } from "../src/shade/sun";
import { projectX, projectY } from "../src/tiles/mercator";
import type { ShadeParams, TileCoords } from "../src/tiles/protocol";
import { shedDecks } from "../src/tiles/shed-decks";
import {
  paramsRequest,
  prefetchShadeTiles,
  refreshSource,
  sendShedDecks,
  setLayersVisible,
  showImageOverlay,
} from "../src/tiles/source";
import { useCity } from "./city-context";
import { getMap } from "./map-context";

// Drawn by the tile worker so overzoom resamples across tile edges and composites once.

// Two sources take turns, so the outgoing sun position stays up until the incoming one has drawn.
const SLOTS = ["shade-a", "shade-b"] as const;

// Keep in sync with SHADE_MAX_ZOOM in scripts/shade-schedule.ts.
const MAX_NATIVE_ZOOM = 14;
// One past the deepest baked level: deeper wastes costly levels, shallower pulls 4x the chunks.
const VECTOR_ZOOM = MAX_NATIVE_ZOOM + 1;

// Bins are sun positions only at their synthesis latitude, so schedule and pyramid are per city.
const scheduleUrl = (cityId: string): string =>
  `tiles/shade/${cityId}/buckets.json`;
const tileUrl = (cityId: string): string =>
  `tiles/shade/${cityId}/{bin}/{z}/{x}/{y}.webp`;
const treeTileUrl = (cityId: string): string =>
  `tiles/tree-shade/${cityId}/{bin}/{z}/{x}/{y}.webp`;
const TILE_SIZE = 256;
const HORIZON_DEG = 0.5; // degrees; at or below, the sun is down

// suncalc@2.0.1 returns altitude/azimuth in degrees; azimuth is clockwise from north.
const sun = SunCalc as unknown as {
  getPosition: (
    date: Date,
    lat: number,
    lng: number,
  ) => { altitude: number; azimuth: number };
};

// (declination, hourAngle) is what the client selects on; the sun position is in degrees.
interface Bin {
  index: number;
  season: number;
  hourAngle: number;
  elevation: number;
  azimuth: number;
}

const schedules = new Map<string, Promise<Bin[]>>();
// Its own token, so the schedule's verdict stays apart from the per-bin tile layers'.
const SCHEDULE_TOKEN = Symbol("shade schedule");

function loadSchedule(cityId: string): Promise<Bin[]> {
  const cached = schedules.get(cityId);
  if (cached) {
    return cached;
  }
  const promise: Promise<Bin[]> = fetchData(scheduleUrl(cityId))
    .then((response) => {
      reportLayerData("shade", SCHEDULE_TOKEN, true);
      return response.ok ? response.json() : [];
    })
    // An empty schedule mounts nothing, so no tile ever errors; report it here instead.
    .catch(() => {
      reportLayerData("shade", SCHEDULE_TOKEN, false);
      schedules.delete(cityId);
      return [] as Bin[];
    });
  schedules.set(cityId, promise);
  return promise;
}

function currentSun(): { elevation: number; azimuth: number } {
  const position = sun.getPosition(
    getResolvedDate(),
    activeCity().center.lat,
    activeCity().center.lng,
  );
  return {
    elevation: position.altitude,
    azimuth: ((position.azimuth % 360) + 360) % 360,
  };
}

// Defined below the horizon too, so the prefetch can order the day's bins around a night-time pick.
function currentHourAngle(): number {
  const { elevation, azimuth } = currentSun();
  const declination = declinationOf(
    elevation,
    azimuth,
    activeCity().center.lat,
  );
  return hourAngleOf(elevation, azimuth, activeCity().center.lat, declination);
}

// Season band first, then the nearest hour-angle step, so scrubbing walks the bins in order.
function pickBin(bins: Bin[], elevation: number, azimuth: number): Bin | null {
  const declination = declinationOf(
    elevation,
    azimuth,
    activeCity().center.lat,
  );
  const hourAngle = hourAngleOf(
    elevation,
    azimuth,
    activeCity().center.lat,
    declination,
  );
  const season = seasonBand(declination);
  let best: Bin | null = null;
  let bestKey = Number.POSITIVE_INFINITY;
  for (const bin of bins) {
    // The band penalty dwarfs any hour-angle span, so the matching band wins outright.
    const penalty = bin.season === season ? 0 : 1e6;
    const key = penalty + Math.abs(bin.hourAngle - hourAngle);
    if (key < bestKey) {
      bestKey = key;
      best = bin;
    }
  }
  return best;
}
</script>

<script lang="ts">
const map = getMap();
const current = useCity();
const cityId = $derived(current().id);

// One of the two sources: the bin it draws, and its detach while it is on.
interface Slot {
  sourceId: (typeof SLOTS)[number];
  bin: number;
  ready: boolean;
  hide: (() => void) | null;
}

$effect(() => {
  const id = cityId;
  // Whose trees these are decides whether the crowns thin in winter.
  const city = untrack(current);

  let canceled = false;
  let bins: Bin[] = [];
  let activeIndex = -1;
  // Held until the bin changes, or scrubbed tiles won't line up with their neighbors.
  let sweepSun = currentSun();
  let drawnTau = canopyTau(getResolvedDate(), city);
  const slots: Slot[] = SLOTS.map((sourceId) => ({
    sourceId,
    bin: -1,
    ready: false,
    hide: null,
  }));
  // The slot faded fully in, which a new bin never takes over.
  let visible: Slot | null = null;
  // Each fade-out's timer, so a slot taken up again mid-fade is not switched off under its new bin.
  const retiring = new Map<Slot, number>();

  const setOpacity = (slot: Slot, opacity: number): void => {
    map.setPaintProperty(slot.sourceId, "raster-opacity", opacity);
  };

  const release = (slot: Slot): void => {
    window.clearTimeout(retiring.get(slot));
    retiring.delete(slot);
    slot.hide?.();
    slot.hide = null;
    if (visible === slot) {
      visible = null;
    }
    slot.bin = -1;
    slot.ready = false;
    setOpacity(slot, 0);
  };

  // Fade a slot out, then switch it off, unless it was taken up again mid-fade.
  const retire = (slot: Slot): void => {
    if (!slot.hide || retiring.has(slot)) {
      return;
    }
    setOpacity(slot, 0);
    retiring.set(
      slot,
      window.setTimeout(() => {
        retiring.delete(slot);
        if (!canceled && slot.bin !== activeIndex) {
          release(slot);
        }
      }, SHADE_FADE_MS),
    );
  };

  // The previous slot stays visible until the target has drawn, so nothing flashes blank.
  const show = (bin: Bin): Slot => {
    const showing = slots.find((slot) => slot.bin === bin.index);
    if (showing) {
      window.clearTimeout(retiring.get(showing));
      retiring.delete(showing);
      return showing;
    }
    // An idle slot, or failing that one still loading or fading out.
    const slot =
      slots.find((candidate) => candidate !== visible && !candidate.hide) ??
      slots.find((candidate) => candidate !== visible) ??
      slots[0];
    release(slot);
    const { index, elevation, azimuth } = bin;
    // Captured, since a bin rescrubbed within the fade could paint from a sun 72 minutes off.
    const castFrom = sweepSun;
    slot.bin = index;
    const params = (): ShadeParams => ({
      kind: "shade",
      // Captured, since a switch flips the global city before cleanup detaches this layer.
      url: tileUrl(id),
      treeUrl: treeTileUrl(id),
      bin: index,
      maxNativeZoom: MAX_NATIVE_ZOOM,
      tau: canopyTau(getResolvedDate(), city),
      intensity: Math.max(0, Math.sin((elevation * Math.PI) / 180)),
      vectorZoom: VECTOR_ZOOM,
      binElevation: elevation,
      binAzimuth: azimuth,
      sunElevation: castFrom.elevation,
      sunAzimuth: castFrom.azimuth,
    });
    slot.hide = showImageOverlay(
      map,
      slot.sourceId,
      paramsRequest(params),
      "shade",
      () => {
        if (!slot.ready && slot.bin === index) {
          slot.ready = true;
          crossfade();
        }
      },
    );
    return slot;
  };

  const crossfade = (): void => {
    if (canceled) {
      return;
    }
    const target = slots.find((slot) => slot.bin === activeIndex);
    if (target?.ready) {
      visible = target;
      setOpacity(target, 1);
      for (const slot of slots) {
        if (slot !== target) {
          retire(slot);
        }
      }
    }
  };

  // One date has one declination, so read at noon, where the band is unambiguous.
  const pickedBand = (): number => {
    const noon = getResolvedDate();
    noon.setHours(12, 0, 0, 0);
    const position = sun.getPosition(
      noon,
      activeCity().center.lat,
      activeCity().center.lng,
    );
    const azimuth = ((position.azimuth % 360) + 360) % 360;
    return seasonBand(
      declinationOf(position.altitude, azimuth, activeCity().center.lat),
    );
  };

  // The tile level raster sources pick for the view, rounding as they do.
  const viewZoom = (): number => Math.round(tileZoom(map.getZoom()));

  // Plus, where magnified, the ring of neighbors a draw samples for its margin.
  const viewSources = (): TileCoords[] => {
    const view = viewZoom();
    const zoom = Math.min(view, MAX_NATIVE_ZOOM);
    const ring = view > MAX_NATIVE_ZOOM ? 1 : 0;
    const bounds = map.getBounds();
    const left = Math.floor(projectX(bounds.getWest(), zoom) / TILE_SIZE);
    const right = Math.floor(projectX(bounds.getEast(), zoom) / TILE_SIZE);
    const top = Math.floor(projectY(bounds.getNorth(), zoom) / TILE_SIZE);
    const bottom = Math.floor(projectY(bounds.getSouth(), zoom) / TILE_SIZE);
    const last = 2 ** zoom - 1;
    const coords: TileCoords[] = [];
    for (
      let y = Math.max(0, top - ring);
      y <= Math.min(last, bottom + ring);
      y++
    ) {
      for (
        let x = Math.max(0, left - ring);
        x <= Math.min(last, right + ring);
        x++
      ) {
        coords.push({ x, y, z: zoom });
      }
    }
    return coords;
  };

  // While the popover is open, the worker decodes the picked date's band nearest-first.
  const syncPrefetch = (): void => {
    // Past the handoff the sweep uses sun-independent caster chunks already cached.
    if (isPickerOpen() && bins.length > 0 && viewZoom() < VECTOR_ZOOM) {
      const band = pickedBand();
      const hourAngle = currentHourAngle();
      const ordered = bins
        .filter((bin) => bin.season === band)
        .sort(
          (left, right) =>
            Math.abs(left.hourAngle - hourAngle) -
            Math.abs(right.hourAngle - hourAngle),
        );
      prefetchShadeTiles({
        type: "shade-prefetch",
        url: tileUrl(id),
        treeUrl: treeTileUrl(id),
        bins: ordered.map(({ index }) => index),
        coords: viewSources(),
      });
    }
  };

  const refreshLive = (): void => {
    for (const slot of slots) {
      if (slot.hide) {
        refreshSource(slot.sourceId);
      }
    }
  };

  // Deck geometry hangs off the routing graph here; past the handoff, a deck exceeds a pixel.
  let deckDay = Number.NaN;
  const syncSheds = (): void => {
    const day = shedDay(getResolvedDate());
    if (viewZoom() < VECTOR_ZOOM || day === deckDay) {
      return;
    }
    deckDay = day;
    Promise.all([loadGraph(id), loadSheds(id)]).then(
      ([graph, history]) => {
        if (!canceled && deckDay === day) {
          sendShedDecks(shedDecks(graph, history, day));
          refreshLive();
        }
      },
      () => {},
    );
  };

  const apply = (): void => {
    syncPrefetch();
    syncSheds();
    if (bins.length === 0) {
      return;
    }
    const { elevation, azimuth } = currentSun();
    const bin =
      elevation > HORIZON_DEG ? pickBin(bins, elevation, azimuth) : null;
    const target = bin ? bin.index : -1;
    const tau = canopyTau(getResolvedDate(), city);
    if (target === activeIndex) {
      // Tau is baked into the pixels, and a date can cross half of leaf-fall within one bin.
      if (tau !== drawnTau) {
        drawnTau = tau;
        const active = slots.find((slot) => slot.bin === target);
        if (active) {
          refreshSource(active.sourceId);
        }
      }
      return;
    }
    activeIndex = target;
    drawnTau = tau;
    sweepSun = { elevation, azimuth };
    if (!bin) {
      for (const slot of slots) {
        retire(slot);
      }
      return;
    }
    show(bin);
    crossfade();
  };

  for (const slot of slots) {
    setOpacity(slot, 0);
  }
  loadSchedule(id).then((loaded) => {
    if (!canceled) {
      bins = loaded;
      apply();
    }
  });
  const unsubscribe = subscribeRouteTime(apply);
  // A zoom past the handoff is what first asks for the sheds.
  const moved = (): void => {
    syncPrefetch();
    syncSheds();
  };
  map.on("moveend", moved);

  return () => {
    canceled = true;
    unsubscribe();
    map.off("moveend", moved);
    for (const slot of slots) {
      release(slot);
    }
    setLayersVisible(map, SLOTS, false);
  };
});
</script>
