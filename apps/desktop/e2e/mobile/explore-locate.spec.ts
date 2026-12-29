import { expect, test, type Page, type TestInfo } from "./base";
import type { FixtureLocateCall } from "../../src/app/device";
import { flatten, pseudoCatalog } from "../../src/i18n/core";
import { en } from "../../src/i18n/en";
import { stubMapTiles } from "../helpers";
import { fromMore, openPhone, settle } from "./phone";

// Nearby on iOS and Android asks the OS for location automatically once when no place is set,
// instead of waiting for extra taps into "Where are you?" → "Use my location". Inside "Where are
// you?" (tested from ATMs where nothing auto-locates), "Use my location" asks the OS on every
// press, whatever it said before (app/device.ts `fixtureLocate` plays the OS): not asked yet, its
// prompt; allowed with Precise off, the precise prompt; allowed, a new fix. Refused where the OS
// asks no more, the same button opens the app's settings, then asks again; with location off for
// the whole phone, it opens the system's location switch where the shell can (Android). Nothing in
// the sheet moves between its states.

const osOf = (info: TestInfo) => (info.project.name.startsWith("android") ? "android" : "ios");
const calls = (page: Page) => page.evaluate(() => (window as { __dwLocate?: FixtureLocateCall[] }).__dwLocate ?? []);
/** Answers the fixture OS holds now (`&locateDelay`). */
const held = (page: Page) => page.evaluate(() => (window as { __dwLocateHeld?: number }).__dwLocateHeld ?? 0);
const settingsOpened = (page: Page) => page.evaluate(() => (window as { __dwAppSettingsOpened?: number }).__dwAppSettingsOpened ?? 0);
const switchOpened = (page: Page) => page.evaluate(() => (window as { __dwLocationSettingsOpened?: number }).__dwLocationSettingsOpened ?? 0);
/** The locate glyph's outer ring: the crosshair shows. */
const crosshair = (page: Page) => page.getByTestId("explore-locate").locator('svg circle[r="6"]');

async function openStores(page: Page, info: TestInfo, extra: string) {
  await stubMapTiles(page);
  await openPhone(page, "funded", "light", `&appSettings=1${extra}`, osOf(info));
  await fromMore(page, "explore-spend");
  await page.getByTestId("page-explore").waitFor();
}

async function openSheet(page: Page, info: TestInfo, extra: string) {
  await stubMapTiles(page);
  await openPhone(page, "funded", "light", `&appSettings=1${extra}`, osOf(info));
  await fromMore(page, "explore-atms");
  await page.getByTestId("page-explore").waitFor();
  await page.getByTestId("explore-atm-location").tap();
  await page.getByTestId("explore-place-sheet").waitFor();
}

/** Presses "Use my location"; true when it found a place (the sheet closes). */
async function press(page: Page) {
  await page.getByTestId("explore-locate").tap();
  const settled = page.locator('[data-testid="explore-place-sheet"]:not(:has([data-testid="explore-locate"][data-mode="locating"]))');
  await expect.poll(async () => (await page.getByTestId("explore-place-sheet").count()) === 0 || (await settled.count()) === 1).toBe(true);
  return (await page.getByTestId("explore-place-sheet").count()) === 0;
}

async function reopen(page: Page, bar = "explore-atm-location") {
  await page.getByTestId(bar).tap();
  await page.getByTestId("explore-place-sheet").waitFor();
}

test("Nearby asks the OS for location automatically on open without extra taps", async ({ page }, info) => {
  await openStores(page, info, "&locate=prompt&locateAnswer=approximate");
  await expect(page.getByTestId("explore-location")).toContainText("Your location");
  await expect(page.getByTestId("explore-merchant-row").first()).toBeVisible();
  await expect(page.getByTestId("explore-map")).toHaveAttribute("data-state", "ready");
  expect(await calls(page)).toEqual([{ asked: "permission", kind: "found" }]);
});

test("Nearby refused on open does not loop; iOS offers Settings and retries on return", async ({ page }, info) => {
  await openStores(page, info, "&locate=prompt&locateAnswer=deny");
  const first = osOf(info) === "android" ? "dismissed" : "denied";
  await expect(page.getByTestId("explore-need-place")).toBeVisible();
  expect(await calls(page)).toEqual([{ asked: "permission", kind: first }]);
  // Switching scopes and back to Nearby never re-prompts automatically.
  await page.getByTestId("explore-scope-all").tap();
  await page.getByTestId("explore-scope-nearby").tap();
  await expect(page.getByTestId("explore-need-place")).toBeVisible();
  expect(await calls(page)).toEqual([{ asked: "permission", kind: first }]);
  if (first === "denied") {
    await expect(page.getByTestId("explore-need-place")).toContainText("Location is turned off for DashPay.");
    await page.getByTestId("explore-need-place-settings").tap();
    expect(await settingsOpened(page)).toBe(1);
    // Returning from Settings retries locate automatically.
    await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange")));
    await expect.poll(() => calls(page)).toEqual([
      { asked: "permission", kind: "denied" },
      { asked: null, kind: "denied" },
    ]);
  } else {
    await expect(page.getByTestId("explore-need-place")).toContainText("Choose a place to see stores nearby.");
    await expect(page.getByTestId("explore-need-place-settings")).toHaveCount(0);
  }
});

test("Nearby with location off shows why; Android offers Turn on location and retries on return", async ({ page }, info) => {
  const android = osOf(info) === "android";
  await openStores(page, info, android ? "&locate=off&locationSettings=1" : "&locate=off");
  await expect(page.getByTestId("explore-need-place")).toContainText("Location is off on this phone.");
  expect(await calls(page)).toEqual([{ asked: null, kind: "off" }]);
  if (android) {
    await page.getByTestId("explore-need-place-turn-on").tap();
    expect(await switchOpened(page)).toBe(1);
    expect(await settingsOpened(page)).toBe(0);
    await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange")));
    await expect.poll(() => calls(page)).toEqual([
      { asked: null, kind: "off" },
      { asked: null, kind: "off" },
    ]);
  } else {
    await expect(page.getByTestId("explore-need-place-turn-on")).toHaveCount(0);
    await expect(page.getByTestId("explore-need-place-settings")).toHaveCount(0);
  }
});

test("Nearby denied on open offers Settings and retries on return on both platforms", async ({ page }, info) => {
  await openStores(page, info, "&locate=denied");
  await expect(page.getByTestId("explore-need-place")).toContainText("Location is turned off for DashPay.");
  await page.getByTestId("explore-need-place-settings").tap();
  expect(await settingsOpened(page)).toBe(1);
  await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange")));
  await expect.poll(() => calls(page)).toEqual([
    { asked: null, kind: "denied" },
    { asked: null, kind: "denied" },
  ]);
});

test("Nearby unavailable offers Try again", async ({ page }, info) => {
  await openStores(page, info, "&locate=unavailable");
  await expect(page.getByTestId("explore-need-place")).toContainText("Couldn't find your location.");
  await page.getByTestId("explore-need-place-retry").tap();
  await expect.poll(() => calls(page)).toEqual([
    { asked: null, kind: "unavailable" },
    { asked: null, kind: "unavailable" },
  ]);
});

test("opening PlaceSheet while Nearby auto-locate is in flight reuses it without duplicating", async ({ page }, info) => {
  await openStores(page, info, "&locate=precise&locateDelay=2500");
  await expect(page.getByTestId("explore-location")).toContainText("Finding your location…");
  await page.getByTestId("explore-location").tap();
  await page.getByTestId("explore-place-sheet").waitFor();
  await expect(page.getByTestId("explore-locate")).toHaveAttribute("data-mode", "locating");
  await expect(page.getByTestId("explore-place-sheet")).toHaveCount(0, { timeout: 8000 });
  await expect(page.getByTestId("explore-location")).toContainText("Your location");
  expect(await calls(page)).toEqual([{ asked: null, kind: "found" }]);
});

test("Nearby keeps a saved manual city without prompting", async ({ page }, info) => {
  await stubMapTiles(page);
  await page.addInitScript(() => {
    localStorage.setItem("dw-explore-place", JSON.stringify({ at: { lat: 40.7128, lon: -74.006 }, label: "New York, New York" }));
  });
  await openPhone(page, "funded", "light", "&appSettings=1&locate=prompt&locateAnswer=approximate", osOf(info));
  await fromMore(page, "explore-spend");
  await page.getByTestId("page-explore").waitFor();
  await expect(page.getByTestId("explore-location")).toContainText("New York, New York");
  await expect(page.getByTestId("explore-merchant-row").first()).toBeVisible();
  expect(await calls(page)).toEqual([]);
});

test("allowed: every press asks the OS for a new fix", async ({ page }, info) => {
  await openSheet(page, info, "&locate=precise");
  expect(await press(page)).toBe(true);
  await expect(page.getByTestId("explore-atm-row").first()).toBeVisible();
  await reopen(page);
  expect(await press(page)).toBe(true);
  expect(await calls(page)).toEqual([
    { asked: null, kind: "found" },
    { asked: null, kind: "found" },
  ]);
});

test("Precise off: the next press asks for the precise location, and declined it still finds the place", async ({ page }, info) => {
  await openSheet(page, info, "&locate=prompt&locateAnswer=approximate");
  expect(await press(page)).toBe(true);
  await reopen(page);
  expect(await press(page)).toBe(true);
  await reopen(page);
  expect(await press(page)).toBe(true);
  expect(await calls(page)).toEqual([
    { asked: "permission", kind: "found" },
    { asked: "precise", kind: "found" },
    { asked: "precise", kind: "found" },
  ]);
});

test("refused: the button opens Settings once the OS asks no more, then asks again", async ({ page }, info) => {
  await openSheet(page, info, "&locate=prompt&locateAnswer=deny");
  const button = page.getByTestId("explore-locate");
  const first = osOf(info) === "android" ? "dismissed" : "denied";
  expect(await press(page)).toBe(false);
  if (first === "dismissed") {
    // Android asks again after a first "Don't allow": the button stays, with nothing to say.
    await expect(button).toHaveAttribute("data-mode", "locate");
    await expect(page.getByTestId("explore-locate-problem")).toHaveText("");
    expect(await press(page)).toBe(false);
  }
  await expect(button).toHaveAttribute("data-mode", "settings");
  await expect(button).toHaveText("Allow location in Settings");
  await expect(crosshair(page)).toHaveCount(0);
  await expect(page.getByTestId("explore-locate-problem")).toHaveText("");
  await button.tap();
  expect(await settingsOpened(page)).toBe(1);
  await expect(button).toHaveAttribute("data-mode", "locate");
  await expect(button).toHaveText("Use my location");
  await expect(crosshair(page)).toHaveCount(1);
  // Back from Settings, a press asks the OS again.
  expect(await press(page)).toBe(false);
  expect(await calls(page)).toEqual([
    { asked: "permission", kind: first },
    ...(first === "dismissed" ? [{ asked: "permission", kind: "denied" }] : []),
    { asked: null, kind: "denied" },
  ]);
  await expect(button).toHaveAttribute("data-mode", "settings");
});

test("Android: a permission dialog closed without a choice is no refusal: the next press asks again", async ({ page }, info) => {
  test.skip(osOf(info) !== "android", "iOS's location alert cannot be closed without a choice");
  await openSheet(page, info, "&locate=prompt&locateAnswer=close");
  const button = page.getByTestId("explore-locate");
  expect(await press(page)).toBe(false);
  await expect(button).toHaveAttribute("data-mode", "locate");
  await expect(page.getByTestId("explore-locate-problem")).toHaveText("");
  expect(await press(page)).toBe(false);
  expect(await calls(page)).toEqual([
    { asked: "permission", kind: "dismissed" },
    { asked: "permission", kind: "dismissed" },
  ]);
  expect(await settingsOpened(page)).toBe(0);
});

test("a recent place shows at once; a newer fix then replaces it", async ({ page }, info) => {
  await openStores(page, info, "&locate=precise&locateRecent=1&locateDelay=6000");
  await expect(page.getByTestId("explore-location")).toContainText("Your location");
  expect(await held(page)).toBe(1);
  await expect.poll(() => calls(page), { timeout: 10_000 }).toEqual([
    { asked: null, kind: "found", recent: true },
    { asked: null, kind: "found", fresh: true },
  ]);
  await expect.poll(() => held(page), { timeout: 10_000 }).toBe(0);
});

/** Each store row's distance ("0.5 mi"), in list order. */
const rowDistances = async (page: Page) =>
  (await page.getByTestId("explore-merchant-row").allInnerTexts()).map((row) => row.match(/[\d.,]+\s*(?:mi|km)\b/)?.[0] ?? "");

test("the newer fix moves the place: the distances change when it lands", async ({ page }, info) => {
  await openStores(page, info, "&locate=precise&locateRecent=1&locateDelay=6000");
  await expect(page.getByTestId("explore-merchant-row").first()).toBeVisible();
  expect(await held(page)).toBe(1);
  const recent = await rowDistances(page);
  await expect.poll(() => calls(page), { timeout: 10_000 }).toEqual([
    { asked: null, kind: "found", recent: true },
    { asked: null, kind: "found", fresh: true },
  ]);
  await expect.poll(() => rowDistances(page), { timeout: 10_000 }).not.toEqual(recent);
  await expect(page.getByTestId("explore-location")).toContainText("Your location");
});

test("a city chosen while the newer fix is on its way keeps its place", async ({ page }, info) => {
  await openStores(page, info, "&locate=precise&locateRecent=1&locateDelay=8000");
  await expect(page.getByTestId("explore-location")).toContainText("Your location");
  await reopen(page, "explore-location");
  await page.getByTestId("explore-place-input").fill("New");
  await page.getByTestId("explore-place-results").getByRole("button", { name: "New York, New York" }).tap();
  await expect(page.getByTestId("explore-location")).toContainText("New York, New York");
  const settled = page.locator('[data-testid="explore-merchants"][aria-busy="false"]');
  await settled.waitFor();
  const chosen = await rowDistances(page);
  // The city was chosen while the newer fix is still held.
  expect(await held(page)).toBe(1);
  expect(await calls(page)).toEqual([
    { asked: null, kind: "found", recent: true },
    { asked: null, kind: "found", fresh: true },
  ]);
  // The late answer lands: it loses to the place the user chose after the press.
  await expect.poll(() => held(page), { timeout: 12_000 }).toBe(0);
  await page.waitForTimeout(300);
  await settled.waitFor();
  await expect(page.getByTestId("explore-location")).toContainText("New York, New York");
  expect(await rowDistances(page)).toEqual(chosen);
});

test("Precise allowed once is not asked for again", async ({ page }, info) => {
  await openSheet(page, info, "&locate=approximate&locateUpgrade=allow");
  expect(await press(page)).toBe(true);
  await reopen(page);
  expect(await press(page)).toBe(true);
  expect(await calls(page)).toEqual([
    { asked: "precise", kind: "found" },
    { asked: null, kind: "found" },
  ]);
});

const LONG = pseudoCatalog(flatten(en), "long");
const LINES = [
  { state: "off", key: "explore.location.off", line: "Location is off on this phone.", name: "location off for the whole phone: the line says so, and no Settings button" },
  { state: "unavailable", key: "explore.location.unavailable", line: "Couldn't find your location.", name: "no fix: the line says so" },
] as const;
const SIZES = [
  { extra: "", name: "" },
  { extra: "&textScale=1.3", name: " (large text)" },
  { extra: "&lang=en-XA", name: " (long pseudo-locale)" },
];

for (const { state, key, line, name } of LINES)
for (const size of SIZES)
test(`${name}, on one line${size.name}`, async ({ page }, info) => {
  await openSheet(page, info, `&locate=${state}${size.extra}`);
  await settle(page);
  // One line, in the room the sheet keeps for it: nothing moves (the sheet grows from its foot,
  // so a longer line would lift its top and button).
  const boxes = () =>
    Promise.all(["explore-place-sheet", "explore-locate", "explore-place-input"].map(async (id) => (await page.getByTestId(id).boundingBox())!));
  const before = await boxes();
  expect(await press(page)).toBe(false);
  (await boxes()).forEach((box, i) => {
    expect(Math.abs(box.y - before[i].y)).toBeLessThanOrEqual(0.5);
    expect(Math.abs(box.height - before[i].height)).toBeLessThanOrEqual(0.5);
  });
  const problem = page.getByTestId("explore-locate-problem");
  const lineHeight = await problem.evaluate((el) => parseFloat(getComputedStyle(el).lineHeight));
  expect((await problem.boundingBox())!.height).toBeLessThanOrEqual(lineHeight + 0.5);
  const button = page.getByTestId("explore-locate");
  // The app's own Settings page cannot turn the phone's location back on, nor find a fix.
  await expect(button).toHaveAttribute("data-mode", "locate");
  if (size.extra.includes("lang=")) {
    // The whole pseudo-locale string, brackets and all: nothing cut off.
    await expect(problem).toHaveText(LONG.get(key) as string);
  } else {
    await expect(button).toHaveText("Use my location");
    await expect(problem).toHaveText(line);
  }
  expect(await calls(page)).toEqual([{ asked: null, kind: state }]);
  expect(await settingsOpened(page)).toBe(0);
});

for (const size of SIZES)
test(`Android, location off: the button opens the location switch, on one line, and nothing moves${size.name}`, async ({ page }, info) => {
  test.skip(osOf(info) !== "android", "only Android's shell can open its location switch");
  await openSheet(page, info, `&locate=off&locationSettings=1${size.extra}`);
  await settle(page);
  const parts = ["explore-place-sheet", "explore-locate", "explore-locate-problem", "explore-place-input"];
  const boxes = () => Promise.all(parts.map(async (id) => (await page.getByTestId(id).boundingBox())!));
  const before = await boxes();
  expect(await press(page)).toBe(false);
  const button = page.getByTestId("explore-locate");
  await expect(button).toHaveAttribute("data-mode", "turnOn");
  (await boxes()).forEach((box, i) => {
    expect(Math.abs(box.y - before[i].y), parts[i]).toBeLessThanOrEqual(0.5);
    expect(Math.abs(box.height - before[i].height), parts[i]).toBeLessThanOrEqual(0.5);
  });
  const problem = page.getByTestId("explore-locate-problem");
  const lineHeight = await problem.evaluate((el) => parseFloat(getComputedStyle(el).lineHeight));
  expect((await problem.boundingBox())!.height).toBeLessThanOrEqual(lineHeight + 0.5);
  if (size.extra.includes("lang=")) {
    await expect(button).toHaveText(LONG.get("explore.location.turnOn") as string);
    await expect(problem).toHaveText(LONG.get("explore.location.off") as string);
  } else {
    await expect(button).toHaveText("Turn on location");
    await expect(problem).toHaveText("Location is off on this phone.");
  }
  await expect(crosshair(page)).toHaveCount(0);
  await button.tap();
  expect(await switchOpened(page)).toBe(1);
  expect(await settingsOpened(page)).toBe(0);
  await expect(button).toHaveAttribute("data-mode", "locate");
  await expect(problem).toHaveText("");
  // Back from the switch, a press asks the OS again.
  expect(await press(page)).toBe(false);
  expect(await calls(page)).toEqual([
    { asked: null, kind: "off" },
    { asked: null, kind: "off" },
  ]);
});

for (const scale of ["", "&textScale=1.3"])
test(`nothing in the sheet moves between ready, finding and Settings${scale ? " (large text)" : ""}`, async ({ page }, info) => {
  await openSheet(page, info, `&locate=denied&locateDelay=1500${scale}`);
  const parts = ["explore-place-sheet", "explore-locate", "explore-locate-problem", "explore-place-input", "explore-place-results"];
  const boxes = () =>
    page.evaluate(
      (ids) =>
        ids.map((id) => {
          const r = document.querySelector(`[data-testid="${id}"]`)!.getBoundingClientRect();
          return [r.x, r.y, r.width, r.height];
        }),
      parts,
    );
  await settle(page);
  const ready = await boxes();
  await page.getByTestId("explore-locate").tap();
  await expect(page.getByTestId("explore-locate")).toHaveAttribute("data-mode", "locating");
  await expect(page.getByTestId("explore-locate")).toHaveText("Finding your location…");
  const finding = await boxes();
  await expect(page.getByTestId("explore-locate")).toHaveAttribute("data-mode", "settings");
  const settings = await boxes();
  for (const [name, state] of [
    ["finding", finding],
    ["settings", settings],
  ] as const) {
    state.forEach((box, i) => box.forEach((v, j) => expect(Math.abs(v - ready[i][j]), `${parts[i]} ${name}`).toBeLessThanOrEqual(0.5)));
  }
});
