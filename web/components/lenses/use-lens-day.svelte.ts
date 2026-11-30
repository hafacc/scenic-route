// The picked day, as the lenses read it to hide a seasonal one; it moves when this year's dates land.
import { subscribePollenFeed } from "../../src/pollen/feed";
import {
  getResolvedDay,
  parseDay,
  subscribeRouteTime,
} from "../../src/route-time/store";
import { fromStore, type StoreValue } from "../external-store.svelte";

/** The picked day, a new Date whenever the day or a city's pollen dates change. */
export function useLensDay(): StoreValue<Date> {
  const day = fromStore(subscribeRouteTime, getResolvedDay);
  // Any city's feed arriving can change which lenses show, so the count stands in for them all.
  let feeds = $state(0);
  $effect(() =>
    subscribePollenFeed(() => {
      feeds += 1;
    }),
  );
  const date = $derived.by(() => {
    void feeds;
    return parseDay(day.current);
  });
  return {
    get current() {
      return date;
    },
  };
}
