// Share-link cases for the apps: hashes and what the web reads from them, states and the hash it writes.
// The inputs are taken from src/url-state.test.ts; every output is computed here by src/url-state.ts.

import { LENSES } from "../src/lenses/lenses";
import type { RouteWeights } from "../src/routing/cost";
import {
  type Camera,
  carriesState,
  DEFAULT_LENS_STATE,
  DEFAULT_ROUTE_STATE,
  DEFAULT_WEIGHTS,
  decodeDestQuery,
  decodeLenses,
  decodeRoute,
  decodeView,
  encodeLenses,
  encodeLensShare,
  encodeRoute,
  encodeView,
  formatHash,
  hashParams,
  type LensUrlState,
  type RouteUrlState,
} from "../src/url-state";

const ROUTE_HASHES: readonly string[] = [
  "",
  "#pin=40.741895,-73.989308",
  "#shade=-0.5",
  "#to=40.712776,-74.005973&tree=0.12",
  "#to=nowhere&tree=lots&time=x",
  "#tree=9&shade=-4",
  "#crossings=0",
  "#crossings=1",
  "#at=40.7,-74,15",
  "#ferries=0",
  "#sheds=0",
  "#bridge=0.75",
  "#to=,",
  "#to=",
  "#to=,-73.9",
  "#to=40.7,",
  "#to= , ",
  "#from=,&pin=,",
  "#to=abc,def",
  "#to=91,0",
  "#to=0,181",
  "#to=0,0",
  "#tree=",
  "#time=abc",
  "#time=",
  "#time=9.5",
  "#time=30",
  "#date=2026-13-45",
  "#date=2026-02-30",
  "#date=2027-02-29",
  "#date=2028-02-29",
  "#date=tomorrow",
  "#from=40.7,-74&to=40.75,-73.98&tree=0.9&shade=-1&crossings=1",
];

// Read against the reader's own settings (`stored`), which fill in what the link leaves out.
const STORED_ROUTE_HASHES: readonly string[] = [
  "#ninth=0.5&art=0.9",
  "#to=40.75,-73.98",
];
const STORED_LENS_HASHES: readonly string[] = [
  "#to=40.75,-73.98",
  "#to=40.785091,-73.968285&lens=naturalist&alt=2&sun=neutral&hills=any&ferries=1",
];

const LENS_HASHES: readonly string[] = [
  "",
  "#to=40.75,-73.98&time=14&date=2026-12-21",
  "#lens=rain&sun=sun",
  "#ferries=0",
  "#from=40.7,-74&to=40.75,-73.98&tree=0.9&shade=-1&crossings=1",
  "#lens=cartographer&sun=moonlight&hills=lots&alt=third",
  "#alt=",
  "#to=40.785091,-73.968285&lens=naturalist&alt=2&sun=neutral&hills=any&ferries=1",
  ...LENSES.map((lens) => `#lens=${lens.id}`),
];

const VIEW_HASHES: readonly string[] = [
  "#tree=0.5",
  "#at=40.7128,-74.006,15.5&layers=shade&city=nyc",
  "#at=40.7128,-74.006,15.5&layers&city=nyc",
  "#at=40.7128,-74.006,15.5&layers=pollen&city=nyc&pollen-off=Quercus,unnamed",
  "#at=,,14",
  "#at=40.7,-73.9,",
];

const STATE_HASHES: readonly string[] = [
  "#at=40.7,-73.9,14&layers=canopy&city=nyc",
  "#about",
  "#tree=0.5",
  "#lens=quiet&about",
];

// The reader's own settings, which fill in what a link leaves out.
const STORED_ROUTE: RouteUrlState = {
  ...DEFAULT_ROUTE_STATE,
  weights: { ...DEFAULT_WEIGHTS, tree: 0.25 },
};
const STORED_LENS: LensUrlState = {
  ...DEFAULT_LENS_STATE,
  lens: "streetlife",
  toggles: { sun: "shade", hills: "none", ferries: false, familiar: "neutral" },
};

const FULL_WEIGHTS: RouteWeights = {
  tree: 0.42,
  ferry: 0.9,
  landmark: 0.75,
  art: 0.3,
  hill: 0.4,
  highway: 0.05,
  commercial: 0.6,
  industrial: 0.35,
  pollen: 0,
  historic: 0.55,
  bridge: 0.65,
  shade: -0.85,
  shelter: 0.25,
  familiar: 0,
  transit: 1.5,
  allowFerries: false,
  allowTransit: true,
  allowSheds: false,
  allowCrossings: true,
};
const PLACES = {
  start: { lat: 40.712776, lng: -74.005974 },
  dest: { lat: 40.785091, lng: -73.968285 },
  pin: { lat: 40.741895, lng: -73.989308 },
};

const ROUTE_STATES: readonly RouteUrlState[] = [
  DEFAULT_ROUTE_STATE,
  { ...DEFAULT_ROUTE_STATE, pin: PLACES.pin },
  {
    ...DEFAULT_ROUTE_STATE,
    weights: { ...DEFAULT_WEIGHTS, shade: -0.5 },
  },
  {
    ...DEFAULT_ROUTE_STATE,
    dest: { lat: 40.7127763456, lng: -74.0059731111 },
    weights: { ...DEFAULT_WEIGHTS, tree: 0.123456 },
  },
  {
    ...DEFAULT_ROUTE_STATE,
    weights: { ...DEFAULT_WEIGHTS, bridge: 0.75 },
  },
  {
    ...PLACES,
    weights: FULL_WEIGHTS,
    customHour: 14.25,
    customDay: "2026-12-21",
  },
];

const LENS_STATES: readonly LensUrlState[] = [
  DEFAULT_LENS_STATE,
  { ...DEFAULT_LENS_STATE, customHour: 14.25, customDay: "2026-12-21" },
  {
    ...DEFAULT_LENS_STATE,
    lens: "rain",
    toggles: { ...DEFAULT_LENS_STATE.toggles, sun: "sun" },
  },
  {
    ...DEFAULT_LENS_STATE,
    toggles: { ...DEFAULT_LENS_STATE.toggles, ferries: false },
  },
  { ...DEFAULT_LENS_STATE, dest: PLACES.dest, alt: 2 },
  {
    ...PLACES,
    lens: "historic",
    alt: 2,
    toggles: {
      sun: "shade",
      hills: "some",
      ferries: false,
      familiar: "neutral",
    },
    customHour: null,
    customDay: null,
  },
  ...LENSES.map((lens) => ({ ...DEFAULT_LENS_STATE, lens: lens.id })),
];

interface ViewArguments {
  camera: Camera;
  overlays: string[];
  city: string;
  pollenOff: string[];
}

const CAMERA: Camera = { center: { lat: 40.7128, lng: -74.006 }, zoom: 15.5 };
const VIEW_STATES: readonly ViewArguments[] = [
  { camera: CAMERA, overlays: ["shade"], city: "nyc", pollenOff: [] },
  { camera: CAMERA, overlays: [], city: "nyc", pollenOff: [] },
  {
    camera: CAMERA,
    overlays: ["pollen"],
    city: "nyc",
    pollenOff: ["unnamed", "Quercus"],
  },
  { camera: CAMERA, overlays: ["pollen"], city: "nyc", pollenOff: [] },
  { camera: CAMERA, overlays: ["shade"], city: "nyc", pollenOff: ["Quercus"] },
  {
    camera: { center: { lat: 37.7749123456, lng: -122.4194 }, zoom: 12.345 },
    overlays: ["canopy", "elevation"],
    city: "sf",
    pollenOff: [],
  },
];

// Whole lens-mode links: the lens keys, a pin, the camera and region, the pollen trees, a looked-up text.
const LINK_HASHES: readonly string[] = [
  "#pin=40.741895,-73.989308",
  "#to=40.785091,-73.968285&lens=pollen&alt=1&sun=sun&hills=none&ferries=1&at=40.7128,-74.006,15.5&city=nyc&pollen-off=Quercus,unnamed",
  "#q=4651%20Maryland%20Ave&city=stl",
  "#q=%20%20",
  "#from=38.64,-90.26&to=38.65,-90.25&at=38.645,-90.255,16&city=stl",
  "#lens=historic&alt=0",
  "#at=40.7,-73.9,14&city=nyc",
];

interface LinkArguments {
  state: LensUrlState;
  camera: Camera | null;
  city: string;
  pricesPollen: boolean;
  pollenOff: string[];
}

const LINK_STATES: readonly LinkArguments[] = [
  {
    state: { ...DEFAULT_LENS_STATE, pin: PLACES.pin },
    camera: null,
    city: "nyc",
    pricesPollen: false,
    pollenOff: [],
  },
  {
    state: { ...DEFAULT_LENS_STATE, ...PLACES, lens: "pollen", alt: 1 },
    camera: CAMERA,
    city: "nyc",
    pricesPollen: true,
    pollenOff: ["unnamed", "Quercus"],
  },
  {
    state: { ...DEFAULT_LENS_STATE, dest: PLACES.dest, lens: "rain" },
    camera: CAMERA,
    city: "nyc",
    pricesPollen: false,
    pollenOff: ["Quercus"],
  },
  {
    state: { ...DEFAULT_LENS_STATE, dest: PLACES.dest, alt: 0 },
    camera: {
      center: { lat: 38.6451234567, lng: -90.2551234567 },
      zoom: 16.789,
    },
    city: "stl",
    pricesPollen: false,
    pollenOff: [],
  },
];

/** Share-link decode and encode cases, with the outputs src/url-state.ts gives. */
export function exportUrlState(): unknown {
  return {
    defaults: { lenses: DEFAULT_LENS_STATE, route: DEFAULT_ROUTE_STATE },
    stored: { lenses: STORED_LENS, route: STORED_ROUTE },
    decode: {
      // Against the default state unless `stored` is set, then against the reader's own settings.
      route: [
        ...ROUTE_HASHES.map((hash) => ({
          hash,
          state: decodeRoute(hashParams(hash)),
        })),
        ...STORED_ROUTE_HASHES.map((hash) => ({
          hash,
          stored: true,
          state: decodeRoute(hashParams(hash), STORED_ROUTE),
        })),
      ],
      lenses: [
        ...LENS_HASHES.map((hash) => ({
          hash,
          state: decodeLenses(hashParams(hash)),
        })),
        ...STORED_LENS_HASHES.map((hash) => ({
          hash,
          stored: true,
          state: decodeLenses(hashParams(hash), STORED_LENS),
        })),
      ],
      view: VIEW_HASHES.map((hash) => ({
        hash,
        state: decodeView(hashParams(hash)),
      })),
      // A whole lens-mode link, read by all three readers.
      links: LINK_HASHES.map((hash) => ({
        hash,
        lenses: decodeLenses(hashParams(hash)),
        view: decodeView(hashParams(hash)),
        query: decodeDestQuery(hashParams(hash)),
      })),
    },
    encode: {
      route: ROUTE_STATES.map((state) => ({
        state,
        hash: formatHash(encodeRoute(state)),
      })),
      lenses: LENS_STATES.map((state) => ({
        state,
        hash: formatHash(encodeLenses(state)),
      })),
      view: VIEW_STATES.map((view) => ({
        ...view,
        hash: formatHash(
          encodeView(view.camera, view.overlays, view.city, view.pollenOff),
        ),
      })),
      // The lens-mode share link, as the lens controls compose it.
      links: LINK_STATES.map((link) => ({
        ...link,
        hash: formatHash(
          encodeLensShare(
            link.state,
            link.camera,
            link.city,
            link.pricesPollen,
            link.pollenOff,
          ),
        ),
      })),
    },
    // Whether a link says more than where to look, which decides if it replaces the reader's route.
    carriesState: STATE_HASHES.map((hash) => ({
      hash,
      carries: carriesState(hash),
    })),
  };
}
