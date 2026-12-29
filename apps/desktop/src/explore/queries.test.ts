import { expect, it } from "vitest";
import { sameGiftStorePlaces } from "./queries";

const q = { text: "", scope: "all" as const, payment: "giftCard" as const, at: null, radiusKm: null, bounds: null, territory: null, sort: "name" as const };
const ny = { lat: 40.7, lon: -74 };
const la = { lat: 34, lon: -118.2 };

it("lets a search's gift card stores stand in for the next one's, never another place's", () => {
  expect(sameGiftStorePlaces(q, { ...q, text: "wal" })).toBe(true);
  expect(sameGiftStorePlaces(q, { ...q, at: ny })).toBe(true);
  const nearby = { ...q, scope: "nearby" as const, at: ny, radiusKm: 30 };
  for (const other of [q, { ...nearby, at: la }, { ...nearby, radiusKm: 80 }, { ...nearby, bounds: { south: 1, west: 1, north: 2, east: 2 } }]) expect(sameGiftStorePlaces(nearby, other)).toBe(false);
  expect(sameGiftStorePlaces(q, { ...q, territory: "New York" })).toBe(false);
});
