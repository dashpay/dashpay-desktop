import { describe, expect, it } from "vitest";
import { boundsOf, groupPins, kmApart, nearOf, normalizeBounds } from "./cluster";

describe("groupPins", () => {
  it("keeps distant pins apart and merges close ones", () => {
    const groups = groupPins(
      [
        { id: "a", x: 0, y: 0 },
        { id: "b", x: 10, y: 0 },
        { id: "c", x: 200, y: 0 },
      ],
      40,
    );
    expect(groups.map((g) => g.ids)).toEqual([["a", "b"], ["c"]]);
    expect(groups[0]).toMatchObject({ x: 5, y: 0 });
  });

  it("never groups the selected place", () => {
    const groups = groupPins(
      [
        { id: "a", x: 0, y: 0 },
        { id: "b", x: 5, y: 0 },
        { id: "c", x: 8, y: 0 },
      ],
      40,
      "b",
    );
    expect(groups.map((g) => g.ids)).toEqual([["a", "c"], ["b"]]);
  });
});

describe("boundsOf", () => {
  it("spans every point", () => {
    expect(boundsOf([])).toBeNull();
    expect(
      boundsOf([
        { lat: 40.7, lon: -74 },
        { lat: 40.8, lon: -73.9 },
      ]),
    ).toEqual([
      [-74, 40.7],
      [-73.9, 40.8],
    ]);
  });
});

describe("nearOf", () => {
  const at = { lat: 40.75, lon: -73.99 };
  const p = (id: string, lat: number, lon: number) => ({ id, at: { lat, lon } });
  it("keeps what is within the radius and drops far places", () => {
    expect(nearOf([p("a", 40.76, -73.98), p("far", 34.05, -118.24)], at).map((x) => x.id)).toEqual(["a"]);
  });
  it("keeps nothing when none is close: the view stays on the chosen place", () => {
    expect(nearOf([p("la", 34.05, -118.24), p("chi", 41.88, -87.63)], at)).toEqual([]);
    expect(nearOf([], at)).toEqual([]);
  });
  it("measures roughly in kilometres", () => {
    expect(kmApart({ lat: 40.7484, lon: -73.9857 }, { lat: 40.7128, lon: -74.006 })).toBeCloseTo(4.3, 0);
  });
});

describe("normalizeBounds", () => {
  it("clamps latitudes, rounds coordinates, and preserves normal viewports", () => {
    expect(normalizeBounds({ lat: -95, lng: -75.1234567 }, { lat: 95, lng: -73.9876543 })).toEqual({
      south: -90,
      north: 90,
      west: -75.12346,
      east: -73.98765,
    });
  });

  it("wraps longitudes across the antimeridian and collapses world-wide zooms to [-180, 180]", () => {
    expect(normalizeBounds({ lat: -25, lng: 175 }, { lat: -15, lng: 190 })).toEqual({
      south: -25,
      north: -15,
      west: 175,
      east: -170,
    });
    expect(normalizeBounds({ lat: -60, lng: -240 }, { lat: 60, lng: 150 })).toEqual({
      south: -60,
      north: 60,
      west: -180,
      east: 180,
    });
  });
});
