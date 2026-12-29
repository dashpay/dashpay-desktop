import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl } from "./helpers";

// Receive in a window, on its first open: from the first frame the card is there until well after the read it
// waits on is in, the card, the request form and every block under or beside them keep one box. The card holds
// the room of what comes with the address, hidden; Create says no reason of its own while the address or the
// username setting is read (the card says it is loading). Each read is held for a second before it is let in.
const STATES = {
  dash: { scenario: "fiat-testnet-dash-only", hold: "current_receive_address", toggle: null, card: "receive-card", loading: '[data-testid="receive-loading"]', done: "receive-qr" },
  username: { scenario: "fiat-testnet-dash-only", hold: "username_in_requests", toggle: null, card: "receive-card", loading: '[data-testid="receive-address"]', done: null },
  platform: { scenario: "funded", hold: "platform_receive_address", toggle: "platform-receive-toggle", card: "platform-receive", loading: '[data-testid="platform-receive-loading"]', done: "platform-receive-qr" },
  shielded: { scenario: "funded", hold: "shielded_receive_address", toggle: "shielded-receive-open", card: "shielded-receive-section", loading: '[data-testid="shielded-receive-section"] [role="status"]', done: "shielded-receive-qr" },
} as const;
type State = (typeof STATES)[keyof typeof STATES];
const LANGS = ["en", "de", "ar", "en-XA"];
const WIDTHS = [700, 920, 980, 1040, 1080, 1100, 1280];
/** A Shielded address as long as the engine's on testnet (83 characters; the fixture's own is 82). */
const LONG_SHIELDED = 83;

type Frame = { held: boolean; card: number; form: number; columns: number; tops: Record<string, number> };

/** Every frame and every 8 ms from when `cardId` is first in the page: its height, the request form's and the
 * columns', and the top of the card's title and code and of every other block in the page. */
async function watch(page: Page, cardId: string) {
  await page.evaluate((cardId) => {
    const w = window as unknown as { __frames: Frame[]; __released?: boolean };
    w.__frames = [];
    const r = (n: number) => Math.round(n * 10) / 10;
    const read = () => {
      const card = document.querySelector(`[data-testid="${cardId}"]`);
      const page = document.querySelector('[data-testid="page-receive"]');
      if (!card || !page) return;
      const tops: Record<string, number> = {};
      const title = card.querySelector(".card-title")!;
      tops["card-title"] = r(title.getBoundingClientRect().top);
      tops["card-code"] = r(title.nextElementSibling!.getBoundingClientRect().top);
      for (const el of page.querySelectorAll("[data-testid]")) if (!card.contains(el)) tops[el.getAttribute("data-testid")!] = r(el.getBoundingClientRect().top);
      const h = (sel: string) => r(document.querySelector(sel)?.getBoundingClientRect().height ?? -1);
      w.__frames.push({ held: !w.__released, card: r(card.getBoundingClientRect().height), form: h('[data-testid="request-form"]'), columns: h(".receive-columns"), tops });
    };
    setInterval(read, 8);
    const loop = () => {
      read();
      requestAnimationFrame(loop);
    };
    requestAnimationFrame(loop);
  }, cardId);
}
const frames = (page: Page) => page.evaluate(() => (window as unknown as { __frames: Frame[] }).__frames);

/** Opens Receive (and the state's kind) in `lang` at `width` with the state's read held, up to the loading frame. */
async function openHeld(page: Page, s: State, width: number, lang: string, shieldedLength = LONG_SHIELDED) {
  await page.setViewportSize({ width, height: 900 });
  await page.goto(fixtureUrl(s.scenario, "light", `&lang=${lang}&hold=${s.hold}`));
  await page.getByTestId("toolbar").waitFor();
  if (s.toggle) {
    await page.getByTestId("sidebar-receive").click();
    await page.getByTestId("receive-qr").waitFor();
    await page.evaluate((length) => {
      const shielded = window.__dwFixture!.world.pending.shielded!;
      shielded.address = shielded.address.slice(0, length).padEnd(length, "q");
    }, shieldedLength);
  }
  await watch(page, s.card);
  await page.getByTestId(s.toggle ?? "sidebar-receive").click();
  await page.locator(s.loading).first().waitFor();
}

async function release(page: Page, s: State) {
  await page.evaluate((hold) => {
    (window as unknown as { __released: boolean }).__released = true;
    window.__dwFixture!.release(hold as never);
  }, s.hold);
  if (s.done) await page.getByTestId(s.done).waitFor();
  else await expect(page.getByTestId("request-create")).toBeEnabled();
}

/** The first open, held for a second, let in and watched for a second more. */
async function firstOpen(page: Page, s: State, width: number, lang: string, shieldedLength = LONG_SHIELDED) {
  await openHeld(page, s, width, lang, shieldedLength);
  await page.waitForTimeout(1000);
  await release(page, s);
  await page.waitForTimeout(1000);
  return frames(page);
}

function expectStill(all: Frame[], label: string) {
  expect(all.filter((f) => f.held).length, `${label}: frames while held`).toBeGreaterThan(10);
  expect(all.filter((f) => !f.held).length, `${label}: frames once in`).toBeGreaterThan(10);
  for (const key of ["card", "form", "columns"] as const) expect([...new Set(all.map((f) => f[key]))], `${label}: ${key} height`).toHaveLength(1);
  const keys = new Set(all.flatMap((f) => Object.keys(f.tops)));
  for (const key of keys) expect([...new Set(all.filter((f) => key in f.tops).map((f) => f.tops[key]))], `${label}: ${key} top`).toHaveLength(1);
}

/** The last window width (one px steps down from 1000) where Receive's columns stack into one. */
async function lastOneColumnWidth(page: Page) {
  await page.setViewportSize({ width: 1000, height: 900 });
  await page.goto(fixtureUrl("fiat-testnet-dash-only", "light"));
  await page.getByTestId("sidebar-receive").click();
  await page.getByTestId("receive-qr").waitFor();
  for (let w = 1000; w >= 900; w--) {
    await page.setViewportSize({ width: w, height: 900 });
    const cols = await page.locator(".receive-columns").evaluate((g) => getComputedStyle(g).gridTemplateColumns.split(" ").length);
    if (cols === 1) return w;
  }
  throw new Error("no one-column width above 900");
}

/** The lines the Shielded address (`length` characters) takes at each window width from `from` to `to`, loaded. */
async function shieldedLines(page: Page, length: number, from: number, to: number) {
  await page.setViewportSize({ width: from, height: 900 });
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("sidebar-receive").click();
  await page.getByTestId("receive-qr").waitFor();
  await page.evaluate((length) => {
    const shielded = window.__dwFixture!.world.pending.shielded!;
    shielded.address = shielded.address.slice(0, length).padEnd(length, "q");
  }, length);
  await page.getByTestId("shielded-receive-open").click();
  await page.getByTestId("shielded-receive-qr").waitFor();
  const lines = new Map<number, number>();
  for (let w = from; w <= to; w++) {
    await page.setViewportSize({ width: w, height: 900 });
    const text = page.getByTestId("shielded-receive-address");
    lines.set(w, await text.evaluate((el) => Math.round(el.getBoundingClientRect().height / parseFloat(getComputedStyle(el).lineHeight))));
  }
  return lines;
}

for (const [name, s] of Object.entries(STATES))
  for (const lang of LANGS)
    test(`${name} (${lang}): from the first frame to well after the read is in, nothing in or around the card moves`, async ({ page }) => {
      test.setTimeout(8 * 60_000);
      const edge = await lastOneColumnWidth(page);
      const widths = [...new Set([...WIDTHS, edge, edge + 1])];
      if (name === "shielded") {
        // Where the address takes one line and two, and the last width (one px) where it takes two before one.
        const lines = await shieldedLines(page, LONG_SHIELDED, 800, 900);
        const boundary = [...lines].findLast(([, n]) => n === 2)![0];
        expect(lines.get(boundary + 1), "one line one px wider").toBe(1);
        widths.push(boundary, boundary + 1);
      }
      for (const width of widths) expectStill(await firstOpen(page, s, width, lang), `${name} ${lang} ${width}`);
    });

test("while a read is held, the held room is hidden: no test id or id twice, not focusable, not in the accessibility tree", async ({ page }) => {
  test.setTimeout(3 * 60_000);
  for (const [name, s] of Object.entries(STATES))
    for (const width of [920, 1100]) {
      await openHeld(page, s, width, "en");
      await page.waitForTimeout(300);
      const twice = await page.evaluate(() => {
        const seen = new Map<string, number>();
        for (const el of document.querySelectorAll("[data-testid], [id]"))
          for (const key of [el.getAttribute("data-testid") && `testid:${el.getAttribute("data-testid")}`, el.id && `id:${el.id}`]) if (key) seen.set(key, (seen.get(key) ?? 0) + 1);
        return [...seen].filter(([, n]) => n > 1).map(([k]) => k);
      });
      expect(twice, `${name} ${width}`).toEqual([]);
      const room = page.getByTestId(s.card).getByTestId("receive-room");
      if (name !== "username") {
        await expect(room, `${name} ${width}`).toHaveCount(1);
        await expect(room).toHaveAttribute("aria-hidden", "true");
        expect(await room.evaluate((el) => [getComputedStyle(el).visibility, (el as HTMLElement).inert]), `${name} ${width}`).toEqual(["hidden", true]);
        expect(await room.getByRole("button", { includeHidden: false }).count()).toBe(0);
        const snapshot = await page.getByTestId(s.card).ariaSnapshot();
        for (const word of ["Copy address", "Copy link", "New address", "Most Dash wallets"]) expect(snapshot, `${name} ${width}`).not.toContain(word);
      } else await expect(room).toHaveCount(0);
      await page.getByTestId("sidebar-receive").focus();
      for (let i = 0; i < 40; i++) {
        await page.keyboard.press("Tab");
        expect(await page.evaluate(() => !!document.activeElement?.closest(".receive-room")), `${name} ${width} tab ${i}`).toBe(false);
      }
    }
});

test("while the address or the username setting is read, Create waits with its reason as tooltip and description, and nothing paints under it", async ({ page }) => {
  const reasons = { username: "Loading…", platform: "A receiving address is not available yet.", shielded: "A receiving address is not available yet." } as const;
  for (const [name, why] of Object.entries(reasons)) {
    await openHeld(page, STATES[name as keyof typeof reasons], 1100, "en");
    const create = page.getByTestId("request-create");
    await expect(create).toBeDisabled();
    await expect(create).toHaveAttribute("title", why);
    await expect(create).toHaveAccessibleDescription(why);
    const line = page.getByTestId("request-form").locator(".dash-button-why");
    expect(await line.evaluate((el) => el.getBoundingClientRect().height), name).toBeLessThanOrEqual(1);
  }
});

test("a reason Create keeps at rest still shows its line: Platform off on this network, Shielded binding its key, an amount that is not one", async ({ page }) => {
  const line = () => page.getByTestId("request-form").locator(".dash-button-why");
  await page.setViewportSize({ width: 1100, height: 900 });
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet&addressSendsOff=yes"));
  await page.getByTestId("sidebar-receive").click();
  await page.getByTestId("receive-qr").waitFor();
  await page.getByTestId("platform-receive-toggle").click();
  await page.getByTestId("platform-receive-mainnet-off").waitFor();
  await expect(line()).toHaveText("A receiving address is not available yet.");
  expect(await line().evaluate((el) => el.getBoundingClientRect().height)).toBeGreaterThan(10);

  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("sidebar-receive").click();
  await page.getByTestId("receive-qr").waitFor();
  await page.evaluate(() => void (window.__dwFixture!.world.pending.shielded!.account = "binding"));
  await page.getByTestId("shielded-receive-open").click();
  await expect(page.getByTestId("shielded-receive-section").getByRole("status")).toBeVisible();
  await expect(page.getByTestId("shielded-receive-loading")).toHaveCount(0);
  await expect(line()).toHaveText("A receiving address is not available yet.");
  expect(await line().evaluate((el) => el.getBoundingClientRect().height)).toBeGreaterThan(10);

  await page.getByTestId("receive-select-dash").click();
  await page.getByTestId("request-amount").fill("0");
  await expect(line()).toHaveText("Enter an amount first.");
  expect(await line().evaluate((el) => el.getBoundingClientRect().height)).toBeGreaterThan(10);
});

test("the Shielded address copies whole, and its code and line are as before", async ({ page }) => {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "clipboard", { value: { writeText: async (t: string) => void ((window as unknown as { __copied: string }).__copied = t) } });
  });
  await page.setViewportSize({ width: 1100, height: 900 });
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("sidebar-receive").click();
  await page.getByTestId("receive-qr").waitFor();
  const address = await page.evaluate(() => window.__dwFixture!.world.pending.shielded!.address);
  await page.getByTestId("shielded-receive-open").click();
  await page.getByTestId("shielded-receive-qr").waitFor();
  await expect(page.getByTestId("shielded-receive-address")).toHaveText(address);
  await expect(page.getByTestId("shielded-receive-qr")).toHaveAccessibleName(new RegExp(address));
  await page.getByTestId("shielded-receive-copy").click();
  expect(await page.evaluate(() => (window as unknown as { __copied: string }).__copied)).toBe(address);
});
