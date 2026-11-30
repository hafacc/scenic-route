import { expect, test } from "bun:test";
import { FERRY_ROUTE_TYPE } from "./ferries";
import {
  buildTimetable,
  decodeTimetable,
  encodeTimetable,
  stopFeeds,
} from "./ferry-schedule";
import type { GtfsFeed } from "./gtfs";
import { EXCEPTION_REMOVED, type Exception } from "./schedule-record";

const DAILY = {
  monday: "1",
  tuesday: "1",
  wednesday: "1",
  thursday: "1",
  friday: "1",
  saturday: "1",
  sunday: "1",
};

// A summer timetable and the winter one that takes over from it on November 2.
function seasonsFeed(): GtfsFeed {
  const trips = ["summer", "winter"];
  return {
    routes: [
      {
        route_id: "r",
        route_type: FERRY_ROUTE_TYPE,
        route_short_name: "",
        route_long_name: "East River",
      },
    ],
    trips: trips.map((season) => ({
      trip_id: season,
      route_id: "r",
      service_id: season,
    })),
    stops: ["a", "b"].map((stop) => ({
      stop_id: stop,
      stop_name: `Pier ${stop}`,
      stop_lat: "40.7",
      stop_lon: "-74",
    })),
    stopTimes: trips.flatMap((season, index) =>
      ["a", "b"].map((stop, order) => ({
        trip_id: season,
        stop_id: stop,
        stop_sequence: `${order}`,
        arrival_time: `0${8 + index}:${order}0:00`,
        departure_time: `0${8 + index}:${order}0:00`,
      })),
    ),
    calendar: [
      {
        service_id: "summer",
        ...DAILY,
        start_date: "20260501",
        end_date: "20261101",
      },
      {
        service_id: "winter",
        ...DAILY,
        start_date: "20261102",
        end_date: "20270228",
      },
    ],
    calendarDates: [],
    shapes: [],
    frequencies: [],
    transfers: [],
  };
}

const SOURCE = {
  id: "f",
  name: "Ferries",
  cacheKey: "f",
  zipFile: "f.zip",
  url: "",
};

function removedDays(exceptions: readonly Exception[], key: string): number[] {
  return exceptions
    .filter(
      ({ serviceKey, type }) =>
        serviceKey === key && type === EXCEPTION_REMOVED,
    )
    .map(({ day }) => day);
}

test("a season's timetable is closed once the next one takes over", () => {
  const { services, exceptions } = buildTimetable([
    { source: SOURCE, feed: seasonsFeed() },
  ]);
  expect(services.map(({ key }) => key)).toEqual(["f:summer", "f:winter"]);
  const closed = removedDays(exceptions, "f:summer");
  expect(closed.slice(0, 7)).toEqual([
    20261102, 20261103, 20261104, 20261105, 20261106, 20261107, 20261108,
  ]);
  expect(closed).toHaveLength(6 * 7);
  expect(exceptions).toHaveLength(closed.length);
});

test("a season published early, without the current one, takes over on its first day", () => {
  const both = [{ source: SOURCE, feed: seasonsFeed() }];
  const summer = buildTimetable(both);
  const standing = decodeTimetable(
    encodeTimetable(summer, 20261001, 0),
    stopFeeds(both),
  );

  const feed = seasonsFeed();
  feed.trips = feed.trips.filter(({ service_id }) => service_id === "winter");
  feed.stopTimes = feed.stopTimes.filter(({ trip_id }) => trip_id === "winter");
  feed.calendar = feed.calendar.filter(
    ({ service_id }) => service_id === "winter",
  );
  const { lanes, services, exceptions } = buildTimetable(
    [{ source: SOURCE, feed }],
    new Set(),
    { records: [standing], today: 20261020 },
  );
  expect(services).toEqual([
    { key: "f:winter", mask: 0b1111111, startDay: 20261102, endDay: 20270228 },
    { key: "f:~0000", mask: 0b1111111, startDay: 20260501, endDay: 20261101 },
  ]);
  expect(removedDays(exceptions, "f:~0000")[0]).toBe(20261102);
  expect(lanes.find(({ serviceKey }) => serviceKey === "f:~0000")).toEqual({
    ...summer.lanes[0],
    serviceKey: "f:~0000",
  });
});
