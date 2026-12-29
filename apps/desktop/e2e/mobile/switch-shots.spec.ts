import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "./base";
import { fromMore, openPhone, settle } from "./phone";

// The phone's one switch at device scale: Settings ▸ Advanced's gift-card rows set off, on,
// disabled off and disabled on, light and dark, iOS and Android, each checked for the geometry the
// platform draws. DW_SWITCH_SHOTS=<dir> writes <dir>/<os>-<theme>.png at 3×.

const OUT = process.env.DW_SWITCH_SHOTS;

test.use({ deviceScaleFactor: 3 });

for (const os of ["ios", "android"] as const)
  for (const theme of ["light", "dark"] as const)
    test(`the switch, ${os} ${theme}`, async ({ page }, info) => {
      test.skip(info.project.name !== "iphone-chromium" && info.project.name !== "android-chromium", "one engine per platform");
      await openPhone(page, "funded", theme, "", os);
      await fromMore(page, "settings-advanced");
      const card = page.getByTestId("settings-gift-cards");
      await card.waitFor();
      // The card's first three rows plus one more, set to the four states.
      await card.evaluate((el) => {
        const rows = [...el.querySelectorAll<HTMLLabelElement>("label.checkbox-row")];
        rows.slice(3).forEach((row) => row.remove());
        el.append(rows[0].cloneNode(true));
        const all = [...el.querySelectorAll<HTMLLabelElement>("label.checkbox-row")];
        const states = [
          ["Off", false, false],
          ["On", true, false],
          ["Disabled off", false, true],
          ["Disabled on", true, true],
        ] as const;
        all.forEach((row, i) => {
          const [name, on, off] = states[i];
          const box = row.querySelector("input")!;
          box.checked = on;
          box.disabled = off;
          box.removeAttribute("data-testid");
          row.lastChild!.textContent = name;
        });
      });
      await settle(page);
      const boxes = card.locator("input[type=checkbox]");
      const geometry = await boxes.evaluateAll((els) =>
        els.map((el) => {
          const s = getComputedStyle(el);
          const k = getComputedStyle(el, "::before");
          const r = el.getBoundingClientRect();
          return { w: r.width, h: r.height, border: s.borderTopWidth, appearance: s.appearance, knob: k.width, top: k.top };
        }),
      );
      const [w, h, knobOff, knobOn] = os === "ios" ? [51, 31, "27px", "27px"] : [52, 32, "16px", "24px"];
      for (const [i, g] of geometry.entries()) {
        expect(g, `state ${i}`).toMatchObject({ w, h, border: "0px", appearance: "none" });
        expect(g.knob).toBe(i % 2 === 0 ? knobOff : knobOn);
      }
      if (!OUT) return;
      mkdirSync(OUT, { recursive: true });
      await card.screenshot({ path: join(OUT, `${os}-${theme}.png`) });
    });
