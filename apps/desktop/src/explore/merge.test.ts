import { describe, expect, it } from "vitest";
import type { MerchantSummary } from "../api/generated/types";
import type { UnifiedMerchant } from "../screens/giftCards/model";
import { mergeStoreRows, rowDiscount, type MergeQuery } from "./merge";

const dir = (name: string, extra: Partial<MerchantSummary> = {}): MerchantSummary => ({
  merchantId: name.toLowerCase(),
  rowId: 1,
  name,
  kind: "online",
  payment: "giftCard",
  discountBps: 0,
  locations: 0,
  nearest: null,
  hasLogo: false,
  ...extra,
});

const gift = (key: string, name: string, bestDiscountBps = 0): UnifiedMerchant => ({
  key,
  name,
  currency: "USD",
  bestDiscountBps,
  minCents: null,
  maxCents: null,
  hasFixed: false,
  hasRange: true,
  ctx: null,
  ctxOffers: [],
  piggy: null,
  bitrefill: null,
  cardsrelayOffers: [],
});

const q = (over: Partial<MergeQuery> = {}): MergeQuery => ({ text: "", scope: "online", payment: "any", sort: "name", located: false, territory: null, ...over });
const names = (rows: { name: string }[]) => rows.map((r) => r.name);

describe("mergeStoreRows", () => {
  it("gives a directory merchant its provider offer, matched across a country suffix", () => {
    const { rows, count } = mergeStoreRows([dir("Hudson Market")], true, [gift("hudson market", "Hudson Market USA", 500)], q());
    expect(rows).toHaveLength(1);
    expect(rows[0].gift?.bestDiscountBps).toBe(500);
    expect(rowDiscount(rows[0])).toBe(500);
    expect(count).toBe(0);
  });

  it("never gives a provider's card to a merchant the directory lists as paid in Dash: the same name twice instead", () => {
    const { rows, count } = mergeStoreRows([dir("Corner Roast", { payment: "dash" })], true, [gift("corner roast", "Corner Roast", 650)], q());
    expect(rows.map((r) => r.key)).toEqual(["d:corner roast", "g:corner roast"]);
    expect(rows[0].gift).toBeNull();
    expect(count).toBe(1);
  });

  it("lists the brand whose card pays at the store searched for, when the directory has no such store", () => {
    const albertsons = gift("albertsons", "Albertsons");
    expect(mergeStoreRows([], true, [albertsons, gift("safeway", "Safeway")], q({ text: "Shaw's" })).rows.map((r) => r.key)).toEqual(["g:albertsons"]);
    // Nearby and in a map's area too: the card pays in stores, though the directory has no place for them.
    for (const over of [{ scope: "nearby" }, { scope: "all", bounded: true }] as const) {
      expect(names(mergeStoreRows([], true, [albertsons, gift("shawsheen", "Shawsheen Books")], q({ text: "shaws", ...over })).rows)).toEqual(["Albertsons"]);
      expect(mergeStoreRows([], true, [albertsons], q(over)).rows).toEqual([]);
    }
    expect(mergeStoreRows([], true, [albertsons], q({ text: "shaws", payment: "dash" })).rows).toEqual([]);
    // After what the search names itself.
    expect(names(mergeStoreRows([dir("Starlight")], true, [albertsons, gift("starbucks", "Starbucks")], q({ text: "star" })).rows)).toEqual(["Starbucks", "Starlight", "Albertsons"]);
    expect(mergeStoreRows([dir("Albertson's/Safeway")], true, [albertsons], q({ text: "safeway" })).rows.map((r) => r.gift?.key)).toEqual(["albertsons"]);
  });

  it("matches a name that is the whole-word start of exactly one provider's name, and nothing looser", () => {
    const one = mergeStoreRows([dir("Starlight")], true, [gift("starlight cinemas", "Starlight Cinemas")], q());
    expect(one.rows.map((r) => r.key)).toEqual(["d:starlight"]);
    expect(one.rows[0].gift?.name).toBe("Starlight Cinemas");
    // Two candidates: no guess.
    const two = mergeStoreRows([dir("Starlight")], true, [gift("starlight cinemas", "Starlight Cinemas"), gift("starlight bowling", "Starlight Bowling")], q());
    expect(two.rows.find((r) => r.directory)?.gift).toBeNull();
    // Part of a word does not match.
    expect(mergeStoreRows([dir("Star")], true, [gift("starbucks", "Starbucks")], q()).rows.find((r) => r.directory)?.gift).toBeNull();
    // Nor a longer directory name: "Target Optical" is not Target.
    expect(mergeStoreRows([dir("Target Optical")], true, [gift("target", "Target")], q()).rows.find((r) => r.directory)?.gift).toBeNull();
  });

  it("shows only the saving the store page sells, never the directory's, and never moves a row already shown", () => {
    const disc = q({ sort: "discount" });
    // The directory's 9.5% is a provider's that is off: the live offer is 4.8%.
    const adidas = dir("adidas", { discountBps: 950 });
    const { rows } = mergeStoreRows([adidas, dir("Bean", { discountBps: 600 })], true, [gift("adidas", "adidas", 480), gift("bean", "Bean", 600)], disc);
    expect(rows.map((r) => [r.name, rowDiscount(r)])).toEqual([
      ["Bean", 600],
      ["adidas", 480],
    ]);
    // A smaller saving than the directory's waits for its place on a later page.
    const paragon = dir("Paragon", { discountBps: 800 });
    const offers = [gift("adidas", "adidas", 480), gift("paragon", "Paragon", 800)];
    const page1 = mergeStoreRows([adidas, paragon], false, offers, disc);
    expect(names(page1.rows)).toEqual(["Paragon"]);
    // Held back, it can still lead the list as a favorite.
    expect(names(page1.held)).toEqual(["adidas"]);
    expect(names(mergeStoreRows([adidas, paragon, dir("Bean", { discountBps: 0, payment: "dash" })], false, offers, disc).rows)).toEqual(["Paragon", "adidas", "Bean"]);
    // A larger one keeps the directory's place: it never lands above rows already shown.
    const a = dir("A", { discountBps: 800 });
    const b = dir("B", { discountBps: 600 });
    const live = [gift("a", "A", 800), gift("b", "B", 600), gift("c", "C", 700)];
    const known = [dir("A"), dir("B"), dir("C")];
    expect(names(mergeStoreRows([a, b], false, live, disc, known).rows)).toEqual(["A", "B"]);
    expect(names(mergeStoreRows([a, b, dir("C", { discountBps: 300 })], false, live, disc, known).rows)).toEqual(["A", "B", "C"]);
    // No live offer: no saving, and its place is among the rows without one.
    const gone = dir("Gone", { discountBps: 950 });
    expect(names(mergeStoreRows([gone, a], false, [gift("a", "A", 800)], disc, [dir("A"), dir("Gone")]).rows)).toEqual(["A"]);
    const dash = dir("Bean", { payment: "dash" });
    const all = mergeStoreRows([gone, a, dash], false, [gift("a", "A", 800)], disc, [dir("A"), dir("Gone")]).rows;
    expect(all.map((r) => [r.name, rowDiscount(r)])).toEqual([
      ["A", 800],
      ["Gone", 0],
      ["Bean", 0],
    ]);
  });

  it("places provider-only merchants in name order, and holds the later ones until the last page", () => {
    const catalog = [gift("acme", "Acme"), gift("zebra", "Zebra")];
    const partial = mergeStoreRows([dir("Bean"), dir("Moon")], false, catalog, q());
    expect(names(partial.rows)).toEqual(["Acme", "Bean", "Moon"]);
    // Without the directory's gift card stores only what is shown counts: Zebra may yet be a
    // directory merchant on a later page.
    expect(partial.count).toBe(1);
    expect(names(mergeStoreRows([dir("Bean"), dir("Moon")], true, catalog, q()).rows)).toEqual(["Acme", "Bean", "Moon", "Zebra"]);
  });

  it("counts exactly from the first page once the directory's gift card stores are known", () => {
    const catalog = [gift("acme", "Acme"), gift("zebra", "Zebra"), gift("yak", "Yak")];
    // Zebra is a directory merchant on a page not loaded yet: it is not a row of its own.
    const first = mergeStoreRows([dir("Bean"), dir("Moon")], false, catalog, q(), [dir("Zebra")]);
    expect(first.count).toBe(2);
    const last = mergeStoreRows([dir("Bean"), dir("Moon"), dir("Zebra")], true, catalog, q(), [dir("Zebra")]);
    expect(names(last.rows)).toEqual(["Acme", "Bean", "Moon", "Yak", "Zebra"]);
    expect(last.count).toBe(2);
  });

  it("knows a gift card store on a page not loaded yet, so a favorite there still leads the list", () => {
    const catalog = [gift("bean", "Bean"), gift("walmart", "Walmart"), gift("zebra", "Zebra")];
    const stores = [dir("Bean"), dir("No Offer"), dir("Walmart")];
    const first = mergeStoreRows([dir("Bean")], false, catalog, q(), stores);
    expect(names(first.rows)).toEqual(["Bean"]);
    expect(first.held.map((r) => r.key)).toEqual(["d:walmart", "g:zebra"]);
    expect(first.count).toBe(1);
    // Its page loaded, the row keeps its key and is listed once.
    const last = mergeStoreRows([dir("Bean"), dir("Walmart")], true, catalog, q(), stores);
    expect(last.rows.map((r) => r.key)).toEqual(["d:bean", "d:walmart", "g:zebra"]);
    expect(last.held).toEqual([]);
  });

  it("shows provider-only merchants as online: not Nearby, not with Pay with Dash or a region", () => {
    const catalog = [gift("acme", "Acme")];
    for (const over of [{ scope: "nearby" as const }, { payment: "dash" as const }, { territory: "New York" }])
      expect(mergeStoreRows([], true, catalog, q(over)).rows).toEqual([]);
    expect(names(mergeStoreRows([], true, catalog, q({ scope: "all" })).rows)).toEqual(["Acme"]);
  });

  it("puts them after every place with a distance when sorted by distance", () => {
    const near = dir("Zed Cafe", { kind: "physical", nearest: { id: 1, address: [], city: null, territory: null, coord: { lat: 0, lon: 0 }, distanceKm: 1, phone: null } });
    const { rows } = mergeStoreRows([near, dir("Moon")], true, [gift("acme", "Acme")], q({ scope: "all", sort: "distance", located: true }));
    expect(names(rows)).toEqual(["Zed Cafe", "Acme", "Moon"]);
  });

  it("searches provider-only merchants by name, and keeps a second card under the same name", () => {
    const catalog = [gift("acme", "Acme"), gift("acme#bitrefill:x", "Acme"), gift("other", "Other")];
    expect(names(mergeStoreRows([], true, catalog, q({ text: "ac" })).rows)).toEqual(["Acme", "Acme"]);
    // Matched to the directory, the first offer rides on its row; the second stays its own.
    const { rows } = mergeStoreRows([dir("Acme")], true, catalog, q({ text: "ac" }));
    expect(rows.map((r) => r.key)).toEqual(["d:acme", "g:acme#bitrefill:x"]);
  });

  it("puts a place without coordinates first when sorted by distance, as the directory does", () => {
    const placeless = dir("Zed", { kind: "physical", nearest: { id: 1, address: [], city: null, territory: null, coord: { lat: 0, lon: 0 }, distanceKm: null, phone: null } });
    expect(names(mergeStoreRows([placeless, dir("Moon")], true, [gift("acme", "Acme")], q({ scope: "all", sort: "distance", located: true })).rows)).toEqual(["Zed", "Acme", "Moon"]);
  });

  it("sorts an online-and-in-store merchant without coordinates with the online ones", () => {
    const both = dir("Bo", { kind: "both", nearest: { id: 1, address: [], city: null, territory: null, coord: { lat: 0, lon: 0 }, distanceKm: null, phone: null } });
    const near = dir("Zed Cafe", { kind: "physical", nearest: { id: 2, address: [], city: null, territory: null, coord: { lat: 0, lon: 0 }, distanceKm: 1, phone: null } });
    expect(names(mergeStoreRows([near, both], true, [gift("acme", "Acme")], q({ scope: "all", sort: "distance", located: true })).rows)).toEqual(["Zed Cafe", "Acme", "Bo"]);
  });

  it("keys each nearby search location uniquely and attaches the live gift card offer to every location", () => {
    const a = dir("Starbucks", { merchantId: "sbux", rowId: 10, kind: "both" });
    const b = dir("Starbucks", { merchantId: "sbux", rowId: 11, kind: "both" });
    const { rows, count } = mergeStoreRows([a, b], true, [gift("starbucks", "Starbucks", 350), gift("acme", "Acme", 200)], q({ scope: "nearby", text: "star" }));
    expect(rows.map((r) => r.key)).toEqual(["d:sbux:10", "d:sbux:11"]);
    expect(rows.every((r) => r.gift?.bestDiscountBps === 350)).toBe(true);
    expect(count).toBe(0);
  });

  it("omits provider-only online rows when browsing a map viewport on All, and keeps per-row keys on placeholder frames", () => {
    const a = dir("Starbucks", { merchantId: "sbux", rowId: 10, kind: "both" });
    const b = dir("Starbucks", { merchantId: "sbux", rowId: 11, kind: "both" });
    const bounded = mergeStoreRows([a, b], true, [gift("starbucks", "Starbucks", 350), gift("acme", "Acme", 200)], q({ scope: "all", text: "star", bounded: true }));
    expect(bounded.rows.map((r) => r.key)).toEqual(["d:sbux:10", "d:sbux:11"]);
    expect(bounded.count).toBe(0);
    // Even if scope flips back while placeholder data still holds duplicate brands, keys stay unique.
    const placeholder = mergeStoreRows([a, b], true, [gift("starbucks", "Starbucks", 350)], q({ scope: "nearby", text: "" }));
    expect(placeholder.rows.map((r) => r.key)).toEqual(["d:sbux:10", "d:sbux:11"]);
  });
});
