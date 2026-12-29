import { expect, test } from "./base";
import { openPhone, settle } from "./phone";

// Receive ▸ Request an amount on a phone: the amount stays as typed. "1.5" reads 1.5 in every frame from the first key
// to Create (never padded to 1.50 while it is being typed or read), the request is for exactly 1.5 Dash, and its link
// says amount=1.5.

for (const scenario of ["funded", "fiat-testnet"]) {
  test(`${scenario}: 1.5 stays 1.5 in every frame, the request is for exactly 1.5 and its link says amount=1.5`, async ({ page }) => {
    await openPhone(page, scenario, "light");
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-receive").tap();
    await page.getByTestId("request-fold").tap();
    await expect(page.getByTestId("amount-keypad")).toBeVisible();
    await settle(page);
    await page.evaluate(() => {
      const w = window as unknown as { __frames: string[]; __sampling: boolean; __sent: [string, unknown][]; __TAURI_INTERNALS__: { invoke: (c: string, a?: unknown, o?: unknown) => Promise<unknown> } };
      w.__frames = [];
      w.__sampling = true;
      const sample = () => {
        if (!w.__sampling) return;
        const input = document.querySelector<HTMLInputElement>('[data-testid="request-amount"]');
        w.__frames.push(input?.value ?? "<none>");
        requestAnimationFrame(sample);
      };
      requestAnimationFrame(sample);
      w.__sent = [];
      const ipc = w.__TAURI_INTERNALS__;
      const invoke = ipc.invoke.bind(ipc);
      ipc.invoke = (c, a, o) => {
        w.__sent.push([c, JSON.parse(JSON.stringify(a ?? null))]);
        return invoke(c, a, o);
      };
    });
    for (const k of ["1", "point", "5"]) await page.getByTestId(`amount-key-${k}`).tap();
    await expect(page.getByTestId("request-amount")).toHaveValue("1.5");
    await expect(page.getByTestId("request-create")).toBeEnabled();
    await settle(page);
    // Watch it for a while longer, as the amount is read and its other currency drawn.
    await expect
      .poll(() => page.evaluate(() => ((f) => (f.includes("1.5") ? f.length - f.indexOf("1.5") : 0))((window as unknown as { __frames: string[] }).__frames)))
      .toBeGreaterThanOrEqual(30);
    const frames = await page.evaluate(() => {
      const w = window as unknown as { __frames: string[]; __sampling: boolean };
      w.__sampling = false;
      return w.__frames;
    });
    expect([...new Set(frames)], "every value the field held, frame by frame").toEqual(["", "1", "1.", "1.5"]);
    expect(frames.slice(frames.indexOf("1.5")).every((v) => v === "1.5"), "once typed, 1.5 in every frame").toBe(true);

    await page.getByTestId("request-create").tap();
    const sheet = page.getByTestId("request-sheet");
    await expect(sheet).toBeVisible();
    const made = await page.evaluate(() => (window as unknown as { __sent: [string, { amount: number | null }][] }).__sent.filter(([c]) => c === "create_receive_request").map(([, a]) => a.amount));
    expect(made, "the request's amount, in duffs").toEqual([150_000_000]);
    const link = await sheet.getByTestId("request-uri").innerText();
    expect(link.match(/[?&]amount=([^&\s]+)/)?.[1], `the link (${link})`).toBe("1.5");
  });
}
