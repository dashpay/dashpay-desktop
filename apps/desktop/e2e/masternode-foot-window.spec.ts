import { expect, test, type Page } from "@playwright/test";
import { CLUB, HOME } from "../src/fixture/masternodes";
import { FIXTURE_NOW } from "../src/fixture/wallet";
import { SHIPPED_LOCALES } from "../src/i18n/locales";
import { fixtureUrl } from "./helpers";
import { masternodes, SHEETS, type MasternodeSheet } from "./masternodeSheets";

// The app's smallest window: a masternode sheet that asks the passphrase opens at its top, where its choice
// is made, with the passphrase and the buttons in view. Going to the passphrase shows the end of what is
// above it, so a warning there is read before the sheet is confirmed.

const ALL: MasternodeSheet[] = [
  ...SHEETS,
  {
    name: "all withdrawals",
    scenario: "mn-evonodes-keys",
    pad: "mn-withdraw-all-pin",
    go: async (page) => {
      await masternodes(page);
      await page.getByTestId("mn-summary-withdraw-all").click();
      await page.getByTestId("mn-withdraw-all-total").waitFor();
      await page.getByTestId("mn-withdraw-all").getByRole("button", { name: "Review" }).click();
      return page.getByTestId("mn-withdraw-all-send");
    },
  },
];
const named = (name: string) => ALL.find((s) => s.name === name)!;

// On these one of the parts used to stand below the edge. They are longer than the lowest window zooming leaves (#3409).
const LONG = ["a username vote", "a key change", "Create a proposal", "a rewards withdrawal", "a shared masternode's Dissolve", "a shared masternode's key change", "a shared session's maintenance approval", "all withdrawals"];

async function open(page: Page, sheet: MasternodeSheet, extra = "", height = 600) {
  await page.clock.setFixedTime(FIXTURE_NOW);
  await page.setViewportSize({ width: 920, height });
  await page.goto(fixtureUrl(sheet.scenario, "light", extra));
  await page.getByTestId("toolbar").waitFor();
  const target = await sheet.go(page);
  await expect(target).toBeVisible({ timeout: 20_000 });
  // What took the focus last is brought into view a frame later.
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  const body = page.locator(".sheet").filter({ has: target }).locator(":scope > .sheet-body");
  return { target, body, field: body.locator('input[type="password"]') };
}

/** Where the passphrase and each button of the sheet's end stand, and which are not whole in view or lie under something. */
const foot = (body: ReturnType<Page["locator"]>) =>
  body.evaluate((b) => {
    const view = b.getBoundingClientRect();
    const parts = [...b.querySelectorAll<HTMLElement>('input[type="password"], .mg-sheet-footer .dash-button')];
    const box = (e: HTMLElement) => e.getBoundingClientRect();
    return {
      places: parts.map((e) => Math.round(box(e).top)),
      missed: parts
        .filter((e) => {
          const r = box(e);
          const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
          return r.height === 0 || r.top < view.top - 0.5 || r.bottom > view.bottom + 0.5 || !e.contains(hit);
        })
        .map((e) => e.dataset.testid ?? e.textContent),
      left: Math.round(b.scrollHeight - b.clientHeight - b.scrollTop),
      cut: parts.filter((e) => e.tagName === "BUTTON" && e.scrollWidth > e.clientWidth + 1).map((e) => e.textContent),
    };
  });

for (const { sheet, height } of ALL.flatMap((sheet) => [600, ...(LONG.includes(sheet.name) ? [450] : [])].map((height) => ({ sheet, height }))))
  test(`${sheet.name}, ${height} high: the passphrase and the buttons stand in view from the top, and stay as the passphrase is typed`, async ({ page }) => {
    const { body, field } = await open(page, sheet, "", height);
    await expect(field).toBeVisible();
    await body.evaluate((b) => void (b.scrollTop = 0));
    const top = await foot(body);
    if (height === 450) expect(top.left, "longer than its window").toBeGreaterThan(10);
    expect(top.places.length, "the passphrase and a button").toBeGreaterThan(1);
    expect(top.missed, "at its top").toEqual([]);
    // The registration's wizard keeps its own footer.
    if (sheet.name.startsWith("Register")) return;
    await field.click();
    await field.fill("d");
    await expect.poll(async () => (await foot(body)).left, "what stands above the passphrase is in view").toBeLessThanOrEqual(1);
    const typed = await foot(body);
    expect(typed.missed, "at its end").toEqual([]);
    expect(typed.places, "nothing moved under the pointer").toEqual(top.places);
  });

test("a choice changed after the passphrase was typed brings its warning into view", async ({ page }) => {
  await page.clock.setFixedTime(FIXTURE_NOW);
  await page.setViewportSize({ width: 920, height: 600 });
  await page.goto(fixtureUrl("mn-list", "light"));
  await page.getByTestId("toolbar").waitFor();
  await masternodes(page);
  await page.getByTestId(`mn-row-${HOME}`).click();
  await page.getByTestId("mn-change-keys").click();
  const body = page.locator('[data-testid="mn-change-keys-sheet"] > .sheet-body');
  await body.locator('input[type="password"]').fill("d");
  await body.hover();
  await page.mouse.wheel(0, -2000);
  await expect.poll(() => body.evaluate((b) => b.scrollTop)).toBe(0);
  await page.getByTestId("mn-change-operator-keychain").click();
  await expect(page.getByTestId("mn-change-pose")).toBeInViewport({ ratio: 1 });
  expect((await foot(body)).missed).toEqual([]);
});

test("a choice made before the passphrase keeps its place as the review grows", async ({ page }) => {
  const { body } = await open(page, named("a key change"));
  await body.evaluate((b) => void (b.scrollTop = 0));
  const choice = page.getByTestId("mn-change-operator");
  const before = await choice.boundingBox();
  await page.getByTestId("mn-change-operator-given").click();
  await expect(page.getByTestId("mn-change-operator-key")).toBeVisible();
  expect((await choice.boundingBox())!.y).toBe(before!.y);
});

/** Changing the operator's key, by hand: the passphrase filled first, then back in the key's field at the top. */
async function correctKey(page: Page) {
  const { target, body, field } = await open(page, named("a key change"));
  const key = page.getByTestId("mn-change-operator-key");
  await page.getByTestId("mn-change-operator-given").click();
  await key.fill("ab".repeat(48));
  await expect(target).toBeEnabled({ timeout: 20_000 });
  await field.fill("d");
  await body.evaluate((b) => void (b.scrollTop = 0));
  await key.click();
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  const sent = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "mn_update_registrar" || c === "authorize").length);
  return { target, body, field, key, sent };
}

test("a key corrected after the passphrase was typed stays in view as its problem comes and goes", async ({ page }) => {
  const { target, body, key } = await correctKey(page);
  await body.evaluate((b) => {
    const w = window as unknown as { __at: number[]; __hidden: number };
    w.__at = [];
    w.__hidden = 0;
    const frame = () => {
      const input = b.querySelector<HTMLElement>('[data-testid="mn-change-operator-key"]')!;
      const r = input.getBoundingClientRect();
      w.__at.push(Math.round(b.scrollTop));
      if (!input.contains(document.elementFromPoint(r.left + r.width / 2, r.bottom - 2))) w.__hidden++;
      setTimeout(frame, 16);
    };
    frame();
  });
  await page.keyboard.press("End");
  await page.keyboard.type("x");
  await expect(page.getByTestId("mn-change-operator-key-error")).toBeVisible();
  await page.waitForTimeout(400);
  await page.keyboard.press("Backspace");
  await expect(page.getByTestId("mn-change-operator-key-error")).toHaveCount(0);
  await expect(target).toBeEnabled({ timeout: 20_000 });
  await page.waitForTimeout(400);
  await expect(key).toBeFocused();
  const seen = await page.evaluate(() => {
    const w = window as unknown as { __at: number[]; __hidden: number };
    return { at: [...new Set(w.__at)], hidden: w.__hidden };
  });
  expect(seen.hidden, "times the field was out of view or under the buttons").toBe(0);
  expect(seen.at, "where the sheet stood").toHaveLength(1);
});

for (const way of ["Enter", "Enter twice", "a held Enter", "a click on Send", "a double click on Send", "a click beside the choices"] as const)
  test(`a key changed after the passphrase was typed is not sent past its warning: ${way} shows it`, async ({ page }) => {
    const { target, body, field, sent } = await correctKey(page);
    const before = await sent();
    await page.keyboard.press("End");
    await page.keyboard.press("Backspace");
    await page.keyboard.type("c");
    await expect(target).toBeEnabled({ timeout: 20_000 });
    await expect(page.getByTestId("mn-change-pose")).not.toBeInViewport({ ratio: 1 });
    if (way.startsWith("Enter")) for (let n = way === "Enter" ? 1 : 2; n > 0; n--) await page.keyboard.press("Enter");
    else if (way === "a held Enter") {
      // Longer than a button takes no press after it was stopped.
      for (let n = 0; n < 12; n++) {
        await page.keyboard.down("Enter");
        await page.waitForTimeout(80);
      }
      await page.keyboard.up("Enter");
    } else if (way === "a click on Send") await target.click();
    else if (way === "a double click on Send") await target.dblclick();
    else {
      await expect(page.locator("#mn-change-operator-title")).toBeInViewport({ ratio: 1 });
      await page.locator("#mn-change-operator-title").click();
    }
    await expect(page.getByTestId("mn-change-pose")).toBeInViewport({ ratio: 1 });
    await expect.poll(async () => (await foot(body)).left).toBeLessThanOrEqual(1);
    await page.waitForTimeout(300);
    expect(await sent(), "nothing was sent yet").toBe(before);
    if (way !== "a click beside the choices") await expect(field).toBeFocused();
    // Seen, it is sent; not by the rest of the press that was stopped.
    await page.waitForTimeout(700);
    await target.click();
    await expect.poll(sent).toBeGreaterThan(before);
  });

test("choices made one after another keep their place, and Send shows the end first", async ({ page }) => {
  const { target, body, field } = await open(page, named("a username vote"));
  await field.fill("d");
  await body.evaluate((b) => void (b.scrollTop = 0));
  // By their words, which take no focus themselves.
  for (const words of ["Nobody gets the name", "Counted, for no one", "Nobody gets the name"]) {
    await body.getByText(words).click();
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
    expect(await body.evaluate((b) => b.scrollTop), words).toBe(0);
  }
  const voted = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "authorize" || c === "authorize_set").length);
  const before = await voted();
  await target.click();
  await expect.poll(async () => (await foot(body)).left, "the end").toBeLessThanOrEqual(1);
  expect(await voted(), "nothing was cast yet").toBe(before);
});

for (const [what, scenario, extra] of [["a fee to accept", "sh-together-actor-fee", ""], ["a send held without a connection", "sh-together-combined", "&offline=1"]] as const)
  test(`a shared session with ${what} leads past it to its passphrase`, async ({ page }) => {
    await page.clock.setFixedTime(FIXTURE_NOW);
    await page.setViewportSize({ width: 920, height: 600 });
    await page.goto(fixtureUrl(scenario, "light", extra));
    await page.getByTestId("toolbar").waitFor();
    await masternodes(page);
    await page.getByTestId("mn-shared").click();
    await page.getByTestId("sh-in-progress").getByRole("button").first().click();
    await expect(page.getByTestId(extra ? "sh-spv-stopped" : "sh-actor-fee-accept")).toBeAttached();
    await expect(page.locator('[data-testid="sh-session"] input[type="password"]')).toBeAttached();
    await expect(page.locator(".pinned-foot")).toHaveCount(0);
  });

const withoutPassphrase = (page: Page) =>
  page.addInitScript(() => {
    let fixture: typeof window.__dwFixture;
    Object.defineProperty(window, "__dwFixture", {
      configurable: true,
      get: () => fixture,
      set: (f: NonNullable<typeof window.__dwFixture>) => {
        f.world.lock = { ...f.world.lock, encrypted: false };
        fixture = f;
      },
    });
  });

test("a proposal's buttons keep their line with and without a passphrase to type", async ({ page }) => {
  const line = async () => {
    const { target, body } = await open(page, named("Create a proposal"));
    const [b, t] = [(await body.boundingBox())!, (await target.boundingBox())!];
    return { side: Math.round(b.x + b.width - t.x - t.width), below: Math.round(b.y + b.height - t.y - t.height) };
  };
  const typed = await line();
  await withoutPassphrase(page);
  expect(await line()).toEqual(typed);
  await expect(page.locator(".pinned-foot")).toHaveCount(0);
});

test("a wallet without a passphrase reaches Send past the warning, not beside it", async ({ page }) => {
  await withoutPassphrase(page);
  const { body, target, field } = await open(page, named("a key change"));
  await expect(field).toHaveCount(0);
  await expect(page.locator(".pinned-foot")).toHaveCount(0);
  await body.evaluate((b) => void (b.scrollTop = 0));
  await expect(target).not.toBeInViewport();
  await body.evaluate((b) => void (b.scrollTop = b.scrollHeight));
  await expect(target).toBeInViewport({ ratio: 1 });
  await expect(page.getByTestId("mn-change-pose")).toBeInViewport({ ratio: 1 });
});

for (const [wallet, extra] of [["a passphrase", ""], ["a PIN", "&device=ios&unlock=pin-nobio"]] as const)
  test(`Dissolve asks nothing while its figures can't be read again, with ${wallet}`, async ({ page }) => {
    const { target, field } = await open(page, named("a shared masternode's Dissolve"), extra);
    if (extra === "") await field.fill("d");
    await expect(target).toBeEnabled();
    await page.evaluate(() => {
      const fixture = window.__dwFixture!;
      fixture.fail("mn_shared_preview_dissolve", "rpc");
      fixture.emit({ kind: "masternodes", network: fixture.world.launch.network.dirName });
    });
    await expect(page.getByTestId("sh-dissolve-failed")).toBeVisible();
    await expect(page.getByTestId("sh-dissolve-figures")).toHaveCount(0);
    await expect(field).toHaveCount(0);
    await expect(target).toHaveCount(0);
  });

test("a shared session whose terms changed leads past what changed to its passphrase", async ({ page }) => {
  await page.clock.setFixedTime(FIXTURE_NOW);
  await page.setViewportSize({ width: 920, height: 600 });
  await page.goto(fixtureUrl("sh-participant-approve-diff", "light"));
  await page.getByTestId("toolbar").waitFor();
  await masternodes(page);
  await page.getByTestId("mn-shared").click();
  await page.getByTestId("sh-in-progress").getByRole("button").first().click();
  await expect(page.getByTestId("sh-diff")).toBeAttached();
  await expect(page.locator(".pinned-foot")).toHaveCount(0);
  await expect(page.locator('[data-testid="sh-session"] input[type="password"]')).not.toBeInViewport();
});

test("earlier withdrawals listed under the review leave the passphrase and the buttons in view", async ({ page }) => {
  await page.addInitScript((hash) => {
    let fixture: typeof window.__dwFixture;
    Object.defineProperty(window, "__dwFixture", {
      configurable: true,
      get: () => fixture,
      set: (f: NonNullable<typeof window.__dwFixture>) => {
        f.world.masternodes.withdrawals = [1, 2, 3, 4, 5, 6].map((n) => ({
          id: String(n).padStart(32, "0"), proTxHash: hash, key: "owner", credits: "42000000000", expectedDuffs: 41_999_000, destination: "yPayMn7qR2vWx9KfT4Mn7qR2vWx9KfT4Mn",
          paidTo: "yPayMn7qR2vWx9KfT4Mn7qR2vWx9KfT4Mn", state: "done", stateReason: null, documentStatus: "complete", lateProofLink: null,
        }));
        fixture = f;
      },
    });
  }, CLUB);
  const { body, field } = await open(page, named("a rewards withdrawal"));
  const earlier = body.locator("details");
  const frames = () => page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  await earlier.locator("summary").click();
  await frames();
  // The list stands below the foot, never behind it: its focus moves nothing.
  await field.focus();
  const listed = await body.evaluate((b) => {
    b.scrollTop += b.querySelector("summary")!.getBoundingClientRect().bottom - b.getBoundingClientRect().bottom;
    return b.scrollTop;
  });
  await earlier.locator("summary").focus();
  await frames();
  expect(await body.evaluate((b) => b.scrollTop), "the list took the focus in view").toBe(listed);
  await body.evaluate((b) => void (b.scrollTop = 0));
  const top = await foot(body);
  expect(top.missed, "at its top").toEqual([]);
  await field.click();
  await field.fill("d");
  await frames();
  const typed = await foot(body);
  expect(typed.missed, "with the passphrase typed").toEqual([]);
  expect(typed.places, "nothing moved under the pointer").toEqual(top.places);
  // The review's last line, whole above the foot.
  const [line, at] = await body.evaluate((b) => [b.querySelector(".mg-sheet-body > p.mg-small:not(.mg-flush)")!.getBoundingClientRect().bottom, b.querySelector(".pinned-foot")!.getBoundingClientRect().top]);
  expect(line).toBeLessThanOrEqual(at + 1);
  // The list can still be reached, and closing it changes nothing above.
  await body.hover();
  await page.mouse.wheel(0, 3000);
  await expect(earlier.locator("summary")).toBeInViewport();
});

for (const os of ["ios", "android"] as const)
  test(`a tablet (${os}) keeps its sheets as they were: nothing pinned, and the PIN step's words uncovered`, async ({ page }) => {
    await page.clock.setFixedTime(FIXTURE_NOW);
    await page.setViewportSize({ width: 1024, height: 768 });
    await page.goto(fixtureUrl("reg", "light", `&device=${os}&unlock=pin-nobio`));
    await page.locator('[data-testid="toolbar"], [data-testid="compact-topbar"]').first().waitFor();
    const register = await named("Register").go(page);
    await expect(register).toBeEnabled({ timeout: 20_000 });
    await expect(register).not.toHaveAttribute("data-arming");
    await register.click();
    const says = page.getByTestId("reg-pin-summary");
    await expect(says).toBeVisible();
    await page.evaluate(() => Promise.all(document.getAnimations().filter((a) => a.effect?.getTiming().iterations !== Infinity).map((a) => a.finished.catch(() => undefined))));
    await expect(page.locator(".sheet-foot")).toHaveCount(0);
    const covered = await says.evaluate((e) => {
      const r = e.getBoundingClientRect();
      return [r.top + 1, r.top + 5, r.bottom - 1].filter((y) => !e.contains(document.elementFromPoint(r.left + r.width / 2, y)));
    });
    expect(covered, "lines of what the PIN approves under something").toEqual([]);
  });

test("the registration's footer reaches the sheet's edge: nothing shows below it", async ({ page }) => {
  const { body } = await open(page, named("Register"));
  const box = (await body.boundingBox())!;
  const strip = { x: box.x + 24, y: box.y + box.height - 22, width: box.width - 60, height: 20 };
  await body.evaluate((b) => void (b.scrollTop = b.scrollHeight));
  const end = await page.screenshot({ clip: strip });
  for (const up of [40, 120, 250]) {
    await body.evaluate((b, up) => void (b.scrollTop = b.scrollHeight - b.clientHeight - up), up);
    expect((await page.screenshot({ clip: strip })).equals(end), `${up} px up`).toBe(true);
  }
});

// The languages with the longest words, and the one written from the right.
for (const { tag } of SHIPPED_LOCALES.filter((l) => ["de", "ru", "pl", "ar"].includes(l.tag)))
  for (const name of ["a key change", "a username vote", "Create a proposal"])
    test(`${name} in ${tag}: the passphrase and the buttons stand in view, with room for the rest`, async ({ page }) => {
      const { body } = await open(page, named(name), `&lang=${tag}`);
      await body.evaluate((b) => void (b.scrollTop = 0));
      const at = await foot(body);
      expect(at.missed).toEqual([]);
      expect(at.cut, "words past their button").toEqual([]);
      const room = await body.evaluate((b) => b.querySelector(".pinned-foot")!.getBoundingClientRect().top - b.getBoundingClientRect().top);
      expect(room, "px above the passphrase").toBeGreaterThan(200);
    });
