import { expect, test, type Page } from "./base";
import { fromMore, keyboardHeight, leaveAndReturn, openPhone, raiseKeyboard, settle } from "./phone";

/** Locks, then leaves the app and comes back, so the lock screen asks by itself (after Lock wallet
 * alone it waits for a tap: lock-waits.spec.ts). */
async function lockAndReturn(page: Page) {
  await fromMore(page, "lock");
  await page.getByTestId("lock-screen").waitFor();
  await leaveAndReturn(page);
}

async function boxes(page: Page) {
  await settle(page);
  return page.getByTestId("lock-screen").locator("button, input, [data-testid=lock-brand], [data-testid=lock-pin-dots], [data-testid=lock-quick]")
    .evaluateAll((elements) => elements.map(el => [el.getAttribute("data-testid"), ...Object.values(el.getBoundingClientRect().toJSON())]));
}

async function checkFit(page: Page, top: number, bottom: number) {
  await settle(page);
  const lock = page.getByTestId("lock-screen");
  const faults = await lock.evaluate((root, { top, bottom }) => {
    const out: string[] = [];
    if (root.scrollWidth > root.clientWidth || root.scrollHeight > root.clientHeight + 1) out.push("screen scrolls");
    for (const el of root.querySelectorAll<HTMLElement>("button, input, h1, p, .phone-brand, .pin-dots, .network-capsule")) {
      const r = el.getBoundingClientRect();
      if (!r.width || getComputedStyle(el).visibility === "hidden" || el.closest(".sr-only")) continue;
      const text = document.createRange();
      text.selectNodeContents(el.querySelector(".phone-unlock-label") ?? el);
      const label = text.getBoundingClientRect();
      if (r.x < 0 || r.right > innerWidth || r.y < top || r.bottom > bottom + 1 ||
          (label.width && (label.x < r.x - 1 || label.right > r.right + 1 || label.bottom > r.bottom + 2 || label.top < r.top - 2)))
        out.push(el.dataset.testid ?? el.className);
      if (el.matches("button, input") && Math.min(r.width, r.height) < 44) out.push("small " + el.dataset.testid);
    }
    return out;
  }, { top, bottom });
  expect(faults).toEqual([]);
  for (const control of await lock.locator("button:visible, input:visible").all()) {
    await expect(control).toHaveAccessibleName(/\S/);
  }
}

for (const size of ["native", "SE"] as const) {
  test(`${size} large text keeps controls still through the prompt, wrong PIN and wait`, async ({ page }, info) => {
    const android = info.project.name === "android-chromium";
    const viewport = size === "SE" ? { width: 375, height: 667 } : page.viewportSize()!;
    const top = size === "SE" ? 20 : android ? 28 : 59;
    const inset = size === "SE" ? 0 : android ? 24 : 34;
    await page.setViewportSize(viewport);
    await openPhone(page, "funded", "light", `&safeTop=${top}&safeBottom=${inset}&textScale=1.3&prompt=hold`, android ? "android" : "ios");
    await lockAndReturn(page);
    await page.getByTestId("fixture-system-prompt").waitFor();
    await page.getByTestId("lock-forgot").waitFor();
    const original = await boxes(page);
    await page.evaluate(() => window.__dwFixture!.answerPrompt("cancel"));
    await expect(page.getByTestId("lock-pin-key-1")).toBeEnabled();
    expect(await boxes(page)).toEqual(original);
    const line = page.getByTestId("lock-error");
    for (const message of [/^Wrong PIN$/, /^Wrong PIN$/, /Try again in .* · 7 tries left/]) {
      await page.keyboard.type("000000");
      await expect(line).toHaveText(message);
      expect(await boxes(page)).toEqual(original);
      expect(await line.evaluate(el => el.clientHeight <= Math.ceil(parseFloat(getComputedStyle(el).lineHeight)))).toBe(true);
      await checkFit(page, top, viewport.height - inset);
    }
  });
}

for (const mode of ["device", "pin-nobio", "pin&pinFailed=10", "biometric", "passphrase"]) {
  test(`SE large text and RTL: ${mode} fits and every control is named`, async ({ page }, info) => {
    const os = info.project.name === "android-chromium" ? "android" : "ios";
    const size = { width: 375, height: 667 };
    await page.setViewportSize(size);
    await openPhone(page, "funded", "dark", `&lang=ar&safeTop=20&textScale=1.3&prompt=cancel&unlock=${mode}`, os);
    await lockAndReturn(page);
    await page.getByTestId("lock-forgot").waitFor();
    if (mode === "biometric") await page.getByTestId("lock-field").waitFor();
    await expect(page.locator("html")).toHaveAttribute("dir", "rtl");
    await checkFit(page, 20, size.height);
    if (mode === "passphrase" || mode === "biometric") {
      await page.getByTestId("lock-field").tap();
      const height = keyboardHeight(os, size.height);
      await raiseKeyboard(page, os, height, size);
      await expect(page.getByTestId("lock-submit")).toBeVisible();
      await checkFit(page, 20, size.height - height);
    }
  });
}

test("a cancelled biometric prompt reveals passphrase entry in place", async ({ page }, info) => {
  await page.setViewportSize({ width: 375, height: 667 });
  await openPhone(page, "funded", "light", "&prompt=hold&unlock=biometric&safeTop=20&textScale=1.3", info.project.name === "android-chromium" ? "android" : "ios");
  await lockAndReturn(page);
  await page.getByTestId("fixture-system-prompt").waitFor();
  await page.getByTestId("lock-forgot").waitFor();
  const shared = async () => (await boxes(page)).filter(([id]) => !["lock-use-passphrase", "lock-field", "lock-reveal", "lock-submit"].includes(String(id)));
  const before = await shared();
  await page.evaluate(() => window.__dwFixture!.answerPrompt("cancel"));
  await page.getByTestId("lock-field").waitFor();
  expect(await shared()).toEqual(before);
  await checkFit(page, 20, 667);
});

for (const textScale of ["1", "1.3"])
  test(`a PIN lock's report of three payments and its omitted note stays on screen at 360 × 640, text ${textScale}`, async ({ page }, info) => {
    await page.setViewportSize({ width: 360, height: 640 });
    await openPhone(page, "lock-report-omitted", "light", `&prompt=cancel&textScale=${textScale}`, info.project.name === "android-chromium" ? "android" : "ios");
    await page.evaluate(() => {
      const w = window.__dwFixture!.world;
      w.cut = { flows: w.cut.flows.slice(0, 3), flowsOmitted: 3 };
    });
    await fromMore(page, "lock");
    await expect(page.getByTestId("lock-screen")).toHaveAttribute("data-unlock", "pin");
    const report = page.getByTestId("lock-report");
    await expect(page.getByTestId("lock-report-flow")).toHaveCount(3);
    await settle(page);
    // Everything the report says, and the quick row, can be brought on screen: never clipped.
    await report.scrollIntoViewIfNeeded();
    await expect(report).toBeInViewport({ ratio: 1 });
    await page.getByTestId("lock-screen").evaluate((el) => el.scrollTo(0, el.scrollHeight));
    await expect(page.getByTestId("lock-quick")).toBeInViewport({ ratio: 1 });
    // The report sits above the pad, as before the redesign.
    const pad = await page.getByTestId("lock-pin-keys").boundingBox();
    const box = await report.boundingBox();
    expect(box!.y + box!.height).toBeLessThanOrEqual(pad!.y + 0.5);
  });

for (const textScale of ["1", "1.3"])
  test(`a PIN lock with no report fits a 360 × 640 phone without scrolling, text ${textScale}`, async ({ page }, info) => {
    const android = info.project.name === "android-chromium";
    await page.setViewportSize({ width: 360, height: 640 });
    await openPhone(page, "funded", "light", `&prompt=cancel&safeTop=24&safeBottom=16&textScale=${textScale}`, android ? "android" : "ios");
    await fromMore(page, "lock");
    await expect(page.getByTestId("lock-screen")).toHaveAttribute("data-unlock", "pin");
    await settle(page);
    const screen = page.getByTestId("lock-screen");
    const { scroll, client } = await screen.evaluate((el) => ({ scroll: el.scrollHeight, client: el.clientHeight }));
    expect(scroll, `content ${scroll} in ${client}`).toBeLessThanOrEqual(client);
    const quick = (await page.getByTestId("lock-quick").boundingBox())!;
    expect(quick.y + quick.height, "the quick row ends a step above the home indicator").toBeLessThanOrEqual(640 - 16 - 8);
  });

for (const [name, size] of [["SE", { width: 375, height: 667 }], ["360 × 640", { width: 360, height: 640 }]] as const)
  for (const textScale of ["1", "1.3"])
    test(`a wrong PIN's line keeps a gap under the dots on a ${name} phone, text ${textScale}`, async ({ page }, info) => {
      await page.setViewportSize(size);
      await openPhone(page, "funded", "light", `&prompt=cancel&textScale=${textScale}`, info.project.name === "android-chromium" ? "android" : "ios");
      await fromMore(page, "lock");
      await expect(page.getByTestId("lock-screen")).toHaveAttribute("data-unlock", "pin");
      await page.keyboard.type("000000");
      await expect(page.getByTestId("lock-error")).toHaveText(/^Wrong PIN$/);
      await settle(page);
      // The ink gap: the dot rings' bottom to the top of the line's letters, not its line box.
      const gap = await page.getByTestId("lock-screen").evaluate((root) => {
        const rings = Math.max(...[...root.querySelectorAll(".pin-dot")].map(d => d.getBoundingClientRect().bottom));
        const line = root.querySelector<HTMLElement>("[data-testid=lock-error]")!;
        const pen = document.createElement("canvas").getContext("2d")!;
        pen.font = getComputedStyle(line).font;
        const ascent = pen.measureText(line.textContent!).actualBoundingBoxAscent;
        const baseline = line.appendChild(document.createElement("span"));
        baseline.style.cssText = "display:inline-block;width:0;height:0";
        const top = baseline.getBoundingClientRect().bottom - ascent;
        baseline.remove();
        return top - rings;
      });
      expect(gap, "the line reads apart from the dots, not stuck to them").toBeGreaterThanOrEqual(11);
    });

for (const lang of ["en", "ar"])
  for (const [sizeName, size, textScale] of [["360 × 640", { width: 360, height: 640 }, "1.3"], ["390 × 844", { width: 390, height: 844 }, "1"]] as const)
    for (const pick of [[0], [0, 1, -1]])
      test(`the lock report's list in ${lang} at ${sizeName}, text ${textScale}, ${pick.length} item(s): centred as a block, each bullet beside its line`, async ({ page }, info) => {
        await page.setViewportSize(size);
        await openPhone(page, "lock-report-omitted", "light", `&prompt=cancel&textScale=${textScale}&lang=${lang}`, info.project.name === "android-chromium" ? "android" : "ios");
        await page.evaluate((idx) => {
          const w = window.__dwFixture!.world;
          w.cut = { flows: idx.map((i) => w.cut.flows.at(i)!), flowsOmitted: 0 };
        }, pick);
        await fromMore(page, "lock");
        await expect(page.getByTestId("lock-report-flow")).toHaveCount(pick.length);
        await settle(page);
        const faults = await page.getByTestId("lock-screen").evaluate((root) => {
          const out: string[] = [];
          const list = root.querySelector<HTMLElement>(".lock-report-flows")!;
          const column = (list.closest(".phone-column") ?? root) as HTMLElement;
          const cs = getComputedStyle(column);
          const c = column.getBoundingClientRect();
          const inner = { left: c.left + parseFloat(cs.paddingLeft), right: c.right - parseFloat(cs.paddingRight) };
          const l = list.getBoundingClientRect();
          if (Math.abs((l.left + l.right) / 2 - (inner.left + inner.right) / 2) > 1) out.push(`list off centre by ${((l.left + l.right) / 2 - (inner.left + inner.right) / 2).toFixed(1)}`);
          const rtl = getComputedStyle(list).direction === "rtl";
          for (const li of list.querySelectorAll<HTMLElement>("li")) {
            const em = parseFloat(getComputedStyle(li).fontSize);
            const box = li.getBoundingClientRect();
            const text = document.createRange();
            text.selectNodeContents(li);
            // One line can hold several rects (an English name isolated in Arabic): group them by line,
            // and take each line's start-most edge.
            const byLine = new Map<number, DOMRect[]>();
            for (const r of text.getClientRects()) if (r.width > 0) byLine.set(Math.round(r.top), [...(byLine.get(Math.round(r.top)) ?? []), r]);
            const starts = [...byLine.entries()].sort(([a], [b]) => a - b).map(([, rs]) => (rtl ? Math.max(...rs.map((r) => r.right)) : Math.min(...rs.map((r) => r.left))));
            // The marker sits just outside the item's start edge: the text must start there too.
            const fromStart = rtl ? box.right - starts[0] : starts[0] - box.left;
            if (fromStart > em) out.push(`"${li.textContent}" starts ${fromStart.toFixed(1)} px from its bullet`);
            if (Math.max(...starts) - Math.min(...starts) > 1) out.push(`"${li.textContent}" wraps to a different start`);
          }
          const report = root.querySelector("[data-testid=lock-report]")!.getBoundingClientRect();
          for (const sel of ["h1:not(.sr-only)", "[data-testid=lock-pin-dots]", "[data-testid=lock-forgot]"]) {
            const el = root.querySelector(sel);
            if (!el) continue;
            const r = el.getBoundingClientRect();
            if (Math.min(r.bottom, report.bottom) - Math.max(r.top, report.top) > 0.5 && Math.min(r.right, report.right) - Math.max(r.left, report.left) > 0.5) out.push(`report over ${sel}`);
          }
          return out;
        });
        expect(faults).toEqual([]);
        const report = page.getByTestId("lock-report");
        await page.getByTestId("lock-screen").evaluate((el) => el.scrollTo(0, el.scrollHeight));
        await report.scrollIntoViewIfNeeded();
        await expect(report).toBeInViewport({ ratio: 1 });
      });
