import { expect, test, type Page } from "./base";
import { FIXTURE_NOW } from "../../src/fixture/wallet";
import { fromMore, openPhone, settle } from "./phone";
import { expectTappable } from "./reach";

// The vote sheet of a PIN wallet asks its choice first; Vote opens the PIN step, which takes the
// sheet's place (masternodes/credential.tsx `PinStep`). Where the PIN is entered, every key is whole
// at rest, with the phones' safe areas: a key is whole where its centre and its four inner points (a
// quarter in from each corner) are on screen inside the safe area and hit the key. Before the step,
// Cancel and Vote are whole and under nothing, and a name the title cuts is written in full.

const SIZES = [
  { name: "iPhone 390×844", project: "iphone-webkit", w: 390, h: 844, safe: "&safeTop=47&safeBottom=34", os: "ios" as const },
  { name: "Android 360×740", project: "android-chromium", w: 360, h: 740, safe: "&safeTop=24&safeBottom=16", os: "android" as const },
];

const LONG = "community-wallet-translation-round-alpha";

/** Each key: "whole", "cut" or "hidden" (the sheet as it is drawn now). */
const keys = (page: Page) =>
  page.getByTestId("vote-sheet").evaluate((s) => {
    const inset = (side: string) => {
      const d = document.createElement("div");
      d.style.cssText = `position:fixed;visibility:hidden;width:0;height:var(${side})`;
      document.body.append(d);
      const px = d.getBoundingClientRect().height;
      d.remove();
      return px;
    };
    const top = inset("--safe-top");
    const bottom = innerHeight - inset("--safe-bottom-device");
    const all = [...s.querySelectorAll<HTMLElement>('[data-testid$="-pin-key-1"], [data-testid*="-pin-key-"], [data-testid$="-pin-delete"]')];
    return [...new Set(all)].map((k) => {
      const r = k.getBoundingClientRect();
      const points = [
        [r.left + r.width / 2, r.top + r.height / 2],
        [r.left + r.width / 4, r.top + r.height / 4],
        [r.right - r.width / 4, r.top + r.height / 4],
        [r.left + r.width / 4, r.bottom - r.height / 4],
        [r.right - r.width / 4, r.bottom - r.height / 4],
      ];
      const hit = points.filter(([x, y]) => y > top && y < bottom && ((h) => !!h && (h === k || k.contains(h)))(document.elementFromPoint(x, y))).length;
      return { key: k.dataset.testid!.replace(/^.*-pin-/, ""), row: Math.round(r.top), state: hit === 5 ? "whole" : hit === 0 ? "hidden" : "cut" };
    });
  });

const wholeRows = (drawn: { row: number; state: string }[]) => {
  const rows = new Map<number, string[]>();
  for (const k of drawn) rows.set(k.row, [...(rows.get(k.row) ?? []), k.state]);
  return [...rows.values()].filter((states) => states.every((s) => s === "whole")).length;
};

for (const name of ["short", "long"] as const)
for (const size of SIZES)
  for (const scale of [1, 1.3])
    test(`the vote sheet at rest, a ${name} name: its whole rows of keys, ${size.name}, text ×${scale}`, async ({ page }, info) => {
      test.skip(info.project.name !== size.project, `${size.project} only`);
      await page.setViewportSize({ width: size.w, height: size.h });
      await page.clock.setFixedTime(FIXTURE_NOW);
      await openPhone(page, "governance", "light", `&unlock=pin-nobio${size.safe}${scale === 1 ? "" : `&textScale=${scale}`}`, size.os);
      if (name === "long")
        await page.evaluate((long) => {
          window.__dwFixture!.world.governance.proposals.find((p) => p.row.name === "dash-incubator-nov")!.row.name = long;
        }, LONG);
      await fromMore(page, "masternodes");
      await page.getByTestId("masternodes-tabs-governance").tap();
      await page.getByTestId(`proposal-row-${name === "long" ? LONG : "dash-incubator-nov"}`).tap();
      await page.getByTestId("proposal-vote").tap();
      await page.getByTestId("vote-outcome-yes").tap();
      await settle(page);
      // The choice, before the step: the whole name where the title cuts it, Cancel and Vote whole.
      await expect(page.getByTestId("vote-name")).toHaveCount(name === "long" ? 1 : 0);
      await expectTappable(page.getByTestId("vote-cancel"));
      await expectTappable(page.getByTestId("vote-send"));
      await page.getByTestId("vote-send").tap();
      await page.getByTestId("vote-pin-step").waitFor();
      await expect(page.getByTestId("vote-pin-key-1")).toBeEnabled();
      await settle(page);
      // At rest in the step: every key whole, four whole rows, and Back whole under them.
      const rest = await keys(page);
      const rows = wholeRows(rest);
      info.annotations.push({ type: "whole rows at rest", description: `${rows}: ${rest.map((k) => `${k.key}:${k.state}`).join(" ")}` });
      console.log(`VOTE-KEYS ${name} ${size.name} ×${scale} rows=${rows} ${rest.map((k) => `${k.key}:${k.state}`).join(" ")}`);
      expect(rest.length, "the pad's keys").toBe(11);
      expect(rest.filter((k) => k.state !== "whole").map((k) => `${k.key}:${k.state}`), "keys not whole at rest").toEqual([]);
      expect(rows, "whole rows of keys at rest").toBe(4);
      await expectTappable(page.getByTestId("vote-pin-back"));
    });
