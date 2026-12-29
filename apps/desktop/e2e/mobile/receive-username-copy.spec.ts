import { expect, test, type Page } from "./base";
import { fromMore, openPhone, settle } from "./phone";

// Receive's @username copies on a tap, as the address does: the username, confirmed in place (the check and a line
// for a screen reader, no toast), its tap as tall as a tap target. At every length the name stays within the card,
// centred under the code, and its copy icon inside the card; a name too long for one line wraps, and the address row
// follows it by exactly the lines it took.

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

async function receiveWithUsername(page: Page, project: string, theme: "light" | "dark" = "light") {
  await page.addInitScript(() => {
    const w = window as unknown as { __clip: string[] };
    w.__clip = [];
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { readText: async () => w.__clip.at(-1) ?? "", writeText: async (t: string) => void w.__clip.push(t) } });
  });
  await openPhone(page, "dashpay-registered", theme, "", os(project));
  await fromMore(page, "settings-advanced");
  await page.getByTestId("settings-username-in-requests").check();
  await page.getByTestId("compact-back").tap();
  await page.getByTestId("tab-home").tap();
  await page.getByTestId("shortcut-receive").tap();
  await expect(page.getByTestId("receive-username")).toHaveText(/^@\S+$/);
  await settle(page);
}

test("a tap copies the username, said in place with no toast", async ({ page }, info) => {
  await receiveWithUsername(page, info.project.name);
  const line = page.getByTestId("receive-username");
  const username = (await line.innerText()).trim().replace(/^@/, "");
  await line.tap();
  await expect.poll(() => page.evaluate(() => (window as unknown as { __clip: string[] }).__clip)).toEqual([username]);
  await expect(line).toHaveAttribute("data-copied");
  await expect(line.getByTestId("copied")).toBeVisible();
  await expect(page.getByTestId("receive-username-status")).toHaveText("Copied");
  await expect(page.locator(".toast, [data-testid^='toast']")).toHaveCount(0);
});

test("the line keeps its box, centred under the code, and its tap is a full target", async ({ page }, info) => {
  await receiveWithUsername(page, info.project.name);
  const m = await page.evaluate(() => {
    const line = document.querySelector<HTMLElement>('[data-testid="receive-username"]')!;
    const text = line.querySelector(".receive-username-text")!.getBoundingClientRect();
    const qr = document.querySelector('[data-testid="receive-qr"]')!.getBoundingClientRect();
    const box = line.getBoundingClientRect();
    const hits = [-20, 20].map((dy) => line.contains(document.elementFromPoint(text.left + text.width / 2, box.top + box.height / 2 + dy)));
    return { height: box.height, lineHeight: parseFloat(getComputedStyle(line).lineHeight), textCentre: text.left + text.width / 2, qrCentre: qr.left + qr.width / 2, hits };
  });
  expect(m.height, "the line's height").toBeCloseTo(m.lineHeight, 0);
  expect(Math.abs(m.textCentre - m.qrCentre), "the username centred under the code").toBeLessThanOrEqual(1);
  expect(m.hits, "a tap 20 px above and below its centre lands on it").toEqual([true, true]);
});

/** A DPNS-shaped name of `n` characters, with a hyphen every 7 or none. */
const nameOf = (n: number, hyphens: boolean) => {
  const letters = "abcdefghjkmnpqrstuvwxyz";
  let out = "";
  for (let i = 0; out.length < n; i++) out += hyphens && i > 0 && i % 7 === 0 ? "-" : letters[i % letters.length];
  return out.slice(0, n).replace(/-$/, "x");
};

for (const scale of ["1", "1.3"])
  for (const lang of ["en", "ar"])
    test(`at 360 × 640, text ${scale}${lang === "ar" ? ", right to left" : ""}: every length keeps the name and its icon inside the card, the address row following its lines`, async ({ page }, info) => {
      test.slow();
      await page.setViewportSize({ width: 360, height: 640 });
      const found: string[] = [];
      let gap: number | null = null;
      for (const n of [16, 22, 26, 30, 63])
        for (const hyphens of [false, true]) {
          await openPhone(page, "dashpay-registered", "light", `${scale === "1" ? "" : `&textScale=${scale}`}${lang === "en" ? "" : `&lang=${lang}`}`, os(info.project.name));
          const username = nameOf(n, hyphens);
          await page.evaluate((u) => {
            const f = window.__dwFixture!;
            f.world.dashpay.identities.find((i) => i.isMain)!.mainName = u;
            f.world.wallets[0].receive.usernameInRequests = true;
          }, username);
          await page.getByTestId("shortcut-receive").tap();
          await expect(page.getByTestId("receive-username")).toHaveText(`@${username}`);
          await settle(page);
          const m = await page.evaluate(() => {
            const line = document.querySelector<HTMLElement>('[data-testid="receive-username"]')!;
            const text = document.createRange();
            text.selectNodeContents(line.querySelector(".receive-username-text")!);
            const bottoms = new Set([...text.getClientRects()].filter((b) => b.width > 0).map((b) => Math.round(b.bottom)));
            const t = text.getBoundingClientRect();
            const box = line.getBoundingClientRect();
            const card = line.closest(".receive-card")!.getBoundingClientRect();
            const glyph = line.querySelector(".receive-copy-glyph")!.getBoundingClientRect();
            const address = document.querySelector('[data-testid="receive-copy-address"]')!.getBoundingClientRect();
            return { lines: bottoms.size, lineHeight: parseFloat(getComputedStyle(line).lineHeight), text: [t.left, t.right], box: [box.top, box.bottom], card: [card.left, card.right], glyph: [glyph.left, glyph.right], address: [address.top, address.bottom], width: innerWidth, height: innerHeight };
          });
          const at = `${n} characters${hyphens ? " with hyphens" : ""}`;
          if (m.glyph[0] < m.card[0] - 0.5 || m.glyph[1] > m.card[1] + 0.5) found.push(`${at}: the icon ${m.glyph} outside the card ${m.card}`);
          if (m.text[0] < m.card[0] - 0.5 || m.text[1] > m.card[1] + 0.5) found.push(`${at}: the name ${m.text} past the card ${m.card}`);
          if (lang === "en" ? m.text[1] > m.glyph[0] + 0.5 : m.text[0] < m.glyph[1] - 0.5) found.push(`${at}: the name ${m.text} runs under the icon ${m.glyph}`);
          if (Math.abs(m.box[1] - m.box[0] - m.lines * m.lineHeight) > 1) found.push(`${at}: the line is ${m.box[1] - m.box[0]} px for ${m.lines} lines of ${m.lineHeight}`);
          gap ??= m.address[0] - m.box[1];
          if (Math.abs(m.address[0] - m.box[1] - gap) > 0.5) found.push(`${at}: the address row ${m.address[0] - m.box[1]} px under the name, ${gap} for a short one`);
          if (m.address[1] > m.height) found.push(`${at}: the address row ends at ${m.address[1]}, past the screen`);
        }
      expect(found).toEqual([]);
    });
