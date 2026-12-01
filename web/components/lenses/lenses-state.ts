// The deck's state, typed here so the page and its two slots share it.
import type { LensId, Toggles } from "../../src/lenses/lenses";
import type { EndpointsKey } from "../../src/lenses/selection";
import type { ShellDeck } from "../shell-types";
import type { CardView } from "./route-cards";

export interface LensesState {
  // What the reader picked; a city that doesn't offer it substitutes its own first lens.
  lensId: LensId;
  toggles: Toggles;
  alt: number | null;
  cards: readonly CardView[];
  // A sweep is running; a dragged pin holds the plan the same way, which the slots add from the shell.
  planning: boolean;
  planningLine: string | null;
  // The landed plan rides no trains because no subway timetable could be read.
  transitMissing: boolean;
  // A destination field just emptied on the directions screen; a question, not a way back.
  directionsOpen: boolean;
  onLens: (id: LensId) => void;
  onToggles: (toggles: Toggles) => void;
  onSelect: (index: number) => void;
  onHover: (index: number | null) => void;
  onBack: () => void;
  // Plans again, which reads the subway timetable again.
  onRetry: () => void;
  onClose: () => void;
  // True when an endpoint moved, which replans.
  onEndpoints: (key: EndpointsKey | null) => boolean;
}

// Replanning leaves no chosen route to peek at, so the shrunk card comes back.
export function expand(shell: ShellDeck): void {
  if (shell.minimized) {
    shell.onToggleMinimize();
  }
}
