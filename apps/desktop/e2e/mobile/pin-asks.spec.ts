import { expect, test, type Page } from "./base";
import { fromMore, openPhone, settle } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS } from "./pin";

// A PIN typed in several steps (the current one, a new one, the new one again) looks the same at each: the heading says
// which is asked for, on the shortest phone too, and a screen reader is told as it changes.

const NEW = "246810";
const WAYS: Record<string, { scenario?: string; extra?: string; pad: string; open: (p: Page) => Promise<void>; asks: (readonly [heading: string, pin: string])[] }> = {
  "the first start": {
    scenario: "no-wallet",
    pad: "onboarding-pin",
    open: (p) => p.getByTestId("onboarding-create").tap(),
    asks: [["Set a PIN", NEW], ["Confirm PIN", ""]],
  },
  "a new PIN once the phone lost the key": {
    extra: "&unlock=pin-nobio&keyGone=1",
    pad: "lost-pin-new",
    open: (p) => p.getByTestId("lost-pin").waitFor(),
    asks: [["New PIN", NEW], ["Confirm PIN", ""]],
  },
  "Change PIN": {
    extra: "&unlock=pin-nobio",
    pad: "settings-pin",
    open: async (p) => (await fromMore(p, "settings-security"), await p.getByTestId("settings-change-pin").tap()),
    asks: [["Current PIN", FIXTURE_PIN_DIGITS], ["New PIN", NEW], ["Confirm PIN", ""]],
  },
  "a PIN instead of a passphrase": {
    extra: "&unlock=passphrase",
    pad: "settings-pin",
    open: async (p) => {
      await fromMore(p, "settings-security");
      await p.getByTestId("settings-protection-advanced").tap();
      await p.getByTestId("settings-use-pin").tap();
      await p.getByTestId("settings-pin-keeps").waitFor();
      await p.locator(".sheet input[type=password]").fill("demo");
      await p.keyboard.press("Enter");
    },
    asks: [["Set a PIN", NEW], ["Confirm PIN", ""]],
  },
  "Start over": {
    extra: "&unlock=pin-nobio",
    pad: "start-over-pin",
    open: async (p) => {
      await p.evaluate(() => {
        const { world, shellCommand } = window.__dwFixture!;
        world.phone!.pinInvalidated = true;
        world.phraseBackups = Object.fromEntries(world.lock.walletsWithSecrets.map((id) => [id, "pending"] as const));
        shellCommand({ kind: "lock" });
      });
      await p.getByTestId("lock-start-over").tap();
      await p.getByTestId("start-over-continue").tap();
    },
    asks: [["New PIN", NEW], ["Confirm PIN", ""]],
  },
};

for (const [width, height, scale] of [[360, 640, "1"], [320, 568, "1.3"]] as const)
  for (const [name, { scenario = "funded", extra = "", pad, open, asks }] of Object.entries(WAYS))
    test(`${name} says which PIN it asks for at ${width} × ${height}, text size ${scale}`, async ({ page }, info) => {
      await page.setViewportSize({ width, height });
      await openPhone(page, scenario, "light", `${extra}&textScale=${scale}`, info.project.name.startsWith("android") ? "android" : "ios");
      await open(page);
      await page.getByTestId(`${pad}-keys`).waitFor();
      await settle(page);
      for (const [step, [heading, pin]] of asks.entries()) {
        await expect(page.getByRole("heading", { name: heading, exact: true })).toBeInViewport({ ratio: 1 });
        // The first is read with its sheet; what comes after it is said.
        await expect(page.getByTestId("pin-asked")).toHaveText(step === 0 ? "" : heading);
        for (const key of await page.getByTestId(`${pad}-keys`).getByRole("button").all()) await expect(key).toBeInViewport({ ratio: 1 });
        for (const lang of ["de", "fr", "ru"]) {
          await page.evaluate((l) => window.__dwFixture!.setLanguage(l), lang);
          await settle(page);
          await expect(page.locator(".pin-title, .pin-step-head h1, .sheet-title").last()).toBeInViewport({ ratio: 1 });
          await expect(page.getByTestId(`${pad}-key-0`)).toBeInViewport({ ratio: 1 });
        }
        await page.evaluate(() => window.__dwFixture!.setLanguage("en"));
        await enterPin(page, pad, pin);
      }
    });
