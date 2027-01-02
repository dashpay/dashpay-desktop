import { expect, test, type Page } from "@playwright/test";
import { sendTerms } from "../src/fixture/pending";
import { IDENTITY } from "../src/fixture/dashpay";
import { seriousAxeViolations } from "./axe";
import { armed, authorize, createUnsignedFromDetails, fixtureUrl, fontsReady, FUNCTIONAL_THEMES, openPaySection, type Theme } from "./helpers";
import { PAYEE } from "./wallet";

async function open(page: Page, route: "contacts" | "profile" | "pay", theme: Theme) {
  await page.goto(fixtureUrl("dashpay-registered", theme));
  await page.getByTestId("toolbar").waitFor();
  if (route === "pay") {
    await page.getByTestId("sidebar-pay").click();
    const field = page.getByRole("combobox", { name: "Send to" });
    await field.click();
    await field.fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
  } else {
    await page.evaluate(r => window.__dwFixture!.shellCommand({ kind: "navigate", route: r }), route);
    if (route === "contacts") await page.getByTestId("contact-row").filter({ hasText: "Bob Builder" }).click();
  }
  await page.getByTestId(route === "profile" ? "profile-edit" : route === "contacts" ? "contact-pay" : "pay-recipient-note").waitFor();
  await fontsReady(page);
}

const RECEIVES = { core: "at a public Dash address", platform: "at a public Platform address", shielded: "privately in Shielded" } as const;
type Kind = keyof typeof RECEIVES;
const published = (page: Page, who: keyof typeof IDENTITY) => page.evaluate(id => window.__dwFixture!.world.dashpay.tips![id], IDENTITY[who]);

/** Send to the username, paying from `kind`'s own balance: the form never shows the address they publish. */
async function payFrom(page: Page, kind: Kind, who: "bob" | "mallory" = "mallory") {
  await page.getByTestId("pay-from-" + kind).getByRole("radio").check();
  await expect(page.getByTestId("pay-recipient-note")).toHaveText(new RegExp(`^@${who} receives this ${RECEIVES[kind]}`));
  await expect(page.getByTestId("pay-recipient-note").locator(".verbatim")).toHaveText("@" + who);
  await page.getByTestId("pay-amount").fill("0.01");
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
}
/** Neither the address nor its start (a shortened form) is anywhere on the page: text, or a field's value. */
async function addressUnseen(page: Page, address: string) {
  const start = address.slice(0, 10);
  await expect(page.locator("body")).not.toContainText(start);
  expect(await page.evaluate(() => [...document.querySelectorAll("input, textarea")].map(e => (e as HTMLInputElement).value).join("\n"))).not.toContain(start);
}
const reviewButton = (kind: Kind) => (kind === "platform" ? "platform-send-go" : kind === "shielded" ? "shielded-go" : "pay-confirm-send");

async function shot(page: Page, theme: Theme, name: string) {
  if (process.env.DW_ROUTE_SHOTS) await page.screenshot({ path: `${process.env.DW_ROUTE_SHOTS}/${name}-${theme}.png`, animations: "disabled" });
}

for (const theme of FUNCTIONAL_THEMES) {
  test(`publish dedicated payment addresses and remove them · ${theme}`, async ({ page }) => {
    await open(page, "profile", theme);
    await shot(page, theme, "profile");
    await page.getByTestId("profile-tips").click();
    const sheet = page.getByTestId("tip-sheet");
    await expect(sheet).toContainText("Published addresses");
    await expect(sheet).not.toContainText(/move tips|available to move/i);
    await shot(page, theme, "manage");
    for (const kind of ["core", "platform", "shielded"]) {
      const offset = await page.getByTestId("tip-" + kind).locator(".tip-icon").evaluate(circle => {
        const centre = (e: Element) => { const r = e.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; };
        const [x, y] = centre(circle), [iconX, iconY] = centre(circle.firstElementChild!);
        return Math.max(Math.abs(x - iconX), Math.abs(y - iconY));
      });
      expect(offset, `${kind} icon off its circle's centre`).toBeLessThan(0.5);
    }
    expect(await seriousAxeViolations(page)).toEqual([]);
    for (const kind of ["core", "platform", "shielded"]) {
      const row = page.getByTestId("tip-" + kind);
      await row.getByRole("button", { name: "Publish" }).click();
      await expect(page.getByTestId("tip-confirm")).toBeVisible();
      await expect(sheet).not.toContainText(/fees?|authorize up to/i);
      const preview = await sheet.locator(".tip-preview").innerText();
      await shot(page, theme, "publish-" + kind);
      await authorize(page, page.getByTestId("tip-confirm"));
      await expect(row.getByRole("button", { name: "Remove" })).toBeVisible();
      await expect(row).toContainText(preview);
    }
    await shot(page, theme, "published");
    const tips = await page.evaluate(id => window.__dwFixture!.world.dashpay.tips![id], IDENTITY.alice);
    await sheet.locator(".sheet-close").click();
    await page.evaluate(() => window.__dwFixture!.receivePayment(1000000));
    await page.getByTestId("sidebar-receive").click();
    await expect(page.getByTestId("receive-address")).toBeVisible();
    await expect(page.getByTestId("receive-address")).not.toContainText(tips.core!);
    await page.getByTestId("platform-receive-toggle").click();
    await expect(page.getByTestId("platform-receive-address")).toBeVisible();
    await expect(page.getByTestId("platform-receive-address")).not.toContainText(tips.platform!);
    await page.getByTestId("shielded-receive-open").click();
    await expect(page.getByTestId("shielded-receive-address")).toBeVisible();
    await expect(page.getByTestId("shielded-receive-address")).not.toContainText(tips.shielded!);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
    await page.getByTestId("profile-tips").click();
    const shielded = page.getByTestId("tip-shielded");
    await shielded.getByRole("button", { name: "Remove" }).click();
    await shot(page, theme, "remove");
    await authorize(page, page.getByTestId("tip-confirm"));
    await expect(shielded.getByRole("button", { name: "Publish" })).toBeVisible();
    await shot(page, theme, "removed");
  });

  test(`a Platform address under rules this version doesn't know is not published, and the update is named · ${theme}`, async ({ page }) => {
    await open(page, "profile", theme);
    await page.getByTestId("profile-tips").click();
    await page.evaluate(() => (window.__dwFixture!.world.pending.platform!.preCheck = "rulesUnsupported"));
    const row = page.getByTestId("tip-platform");
    await row.getByRole("button", { name: "Publish" }).click();
    await authorize(page, page.getByTestId("tip-confirm"));
    await expect(page.getByTestId("tip-sheet").getByRole("alert")).toHaveText("Dash Platform has newer rules than this version knows. Update DashPay Desktop.");
    await expect(row.getByRole("button", { name: "Publish" })).toBeVisible();
    expect((await published(page, "alice"))?.platform ?? null).toBeNull();
    expect(await seriousAxeViolations(page)).toEqual([]);
  });

  test(`the wallet's own news leaves the published addresses' buttons usable · ${theme}`, async ({ page }) => {
    await open(page, "profile", theme);
    await page.getByTestId("profile-tips").click();
    const sheet = page.getByTestId("tip-sheet");
    const publish = (kind: Kind) => page.getByTestId("tip-" + kind).getByRole("button", { name: "Publish" });
    const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter(c => c === "dashpay_tip_addresses").length);
    const hold = () => page.evaluate(() => { (window as unknown as { answerTips: () => void }).answerTips = window.__dwFixture!.hold("dashpay_tip_addresses", undefined, true); });
    const answer = () => page.evaluate(() => (window as unknown as { answerTips: () => void }).answerTips());
    /** Resolves once the renderer has answered the news: the balance under the sheet is read again. */
    const news = async () => {
      const seen = () => page.evaluate(() => window.__dwFixture!.calls.filter(c => c === "platform_addresses").length);
      const before = await seen();
      await page.evaluate(() => {
        const f = window.__dwFixture!;
        f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "platformAddresses" } });
      });
      await expect.poll(seen).toBeGreaterThan(before);
    };
    for (const kind of ["core", "platform", "shielded"] as const) await expect(publish(kind)).toBeEnabled();
    const opened = await reads();
    await hold();
    await news();
    for (const kind of ["core", "platform", "shielded"] as const) await expect(publish(kind)).toBeEnabled();
    expect(await reads()).toBe(opened);
    await publish("core").click();
    await authorize(page, page.getByTestId("tip-confirm"));
    await expect(sheet.getByRole("status")).toHaveText("Checking published addresses…");
    await expect(publish("platform")).toBeDisabled();
    await shot(page, theme, "checking");
    await news();
    expect(await reads()).toBe(opened + 1);
    await answer();
    await expect(sheet.getByRole("status")).toHaveText("Published addresses updated.");
    await expect(publish("platform")).toBeEnabled();
    await expect(page.getByTestId("tip-core").getByRole("button", { name: "Remove" })).toBeEnabled();
    await shot(page, theme, "updated");
  });

  test(`a published address a lagging node leaves out is read again until it shows · ${theme}`, async ({ page }) => {
    await open(page, "profile", theme);
    await page.getByTestId("profile-tips").click();
    const sheet = page.getByTestId("tip-sheet");
    await page.getByTestId("tip-core").getByRole("button", { name: "Publish" }).click();
    await page.evaluate(id => {
      const f = window.__dwFixture!;
      const tips = f.world.dashpay.tips!;
      const before = tips[id] ?? { revision: "", core: null, platform: null, shielded: null };
      const reads = () => f.calls.filter(c => c === "dashpay_tip_addresses").length;
      let now = before;
      let lagging = 0;
      Object.defineProperty(tips, id, { configurable: true, enumerable: true, get: () => (reads() <= lagging ? before : now), set: v => { now = v; lagging = reads() + 1; } });
    }, IDENTITY.alice);
    await authorize(page, page.getByTestId("tip-confirm"));
    await expect(sheet.getByRole("status")).toHaveText("Published addresses updated.");
    await expect(page.getByTestId("tip-core").getByRole("button", { name: "Remove" })).toBeEnabled();
  });

  for (const kind of ["core", "platform", "shielded"] as const) {
    test(`pay a username from the ${kind} balance · ${theme}`, async ({ page }) => {
      const contact = kind === "core";
      await open(page, contact ? "contacts" : "pay", theme);
      if (contact) {
        await shot(page, theme, "contact");
        await page.getByTestId("send-tip").click();
        await expect(page.getByTestId("tip-sheet")).toHaveCount(0);
      }
      const who = contact ? "bob" : "mallory";
      await expect(page.getByTestId("pay-payee")).toContainText(who);
      if (kind === "shielded") await shot(page, theme, "form");
      await payFrom(page, kind, who);
      const address = (await published(page, who))[kind]!;
      await addressUnseen(page, address);
      await shot(page, theme, "pay-" + kind);
      await page.getByTestId("pay-continue").click();
      await expect(page.getByTestId(reviewButton(kind))).toBeVisible();
      await expect(page.getByRole("dialog")).toContainText("@" + who);
      await addressUnseen(page, address);
      await shot(page, theme, "review-" + kind);
      // The address they publish is read again just before the payment.
      const reviewed = await page.evaluate(() => window.__dwFixture!.calls.length);
      if (contact) {
        await page.getByTestId("pay-confirm-passphrase").fill("demo");
        await page.getByTestId("pay-confirm-send").click();
        await expect(page.getByTestId("pay-result-sent")).toBeVisible();
        // A contact is offered no contact request.
        await page.getByTestId("pay-result-close").click();
        await expect(page.getByTestId("pay-result")).toHaveCount(0);
        await expect(page.getByTestId("pay-contact-offer")).toHaveCount(0);
      } else {
        await authorize(page, page.getByTestId(reviewButton(kind)));
        await expect.poll(() => page.evaluate(k => window.__dwFixture!.calls.includes(k + "_send"), kind)).toBe(true);
      }
      const since = await page.evaluate(n => window.__dwFixture!.calls.slice(n), reviewed);
      const sent = since.indexOf(contact ? "draft_broadcast" : kind + "_send");
      expect(sent).toBeGreaterThan(-1);
      expect(since.slice(0, sent)).toContain("dashpay_tip_addresses");
    });
  }

  test(`a payment to a username offers a contact request once it is sent · ${theme}`, async ({ page }) => {
    await open(page, "pay", theme);
    await payFrom(page, "core");
    await page.getByTestId("pay-continue").click();
    await page.getByTestId("pay-confirm-passphrase").fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await expect(page.getByTestId("pay-result-sent")).toBeVisible();
    await expect(page.getByTestId("pay-contact-offer")).toHaveCount(0);
    await page.getByTestId("pay-result-close").click();
    const offer = page.getByTestId("pay-contact-offer");
    await expect(offer).toContainText("Send a contact request?");
    await expect(page.getByTestId("pay-found-line")).toHaveText("Contacts pay each other privately, at a new address every time.");
    await shot(page, theme, "offer");
    expect(await seriousAxeViolations(page)).toEqual([]);
    await authorize(page, page.getByTestId("pay-found-send"));
    await expect(page.getByTestId("pay-found-line")).toHaveText("Contact request sent. You can pay Mallory once they accept.");
    await shot(page, theme, "offer-sent");
    await offer.getByTestId("pay-found-back").click();
    await expect(offer).toHaveCount(0);
    await expect(page.getByTestId("pay-address")).toHaveValue("");
  });

  test(`a user who publishes no address is asked for a contact request · ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(id => { delete window.__dwFixture!.world.dashpay.tips![id]; }, IDENTITY.mallory);
    await page.getByTestId("sidebar-pay").click();
    await page.getByRole("combobox", { name: "Send to" }).fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
    await expect(page.getByTestId("pay-found-line")).toHaveText("You can pay Mallory once they accept your contact request.");
    await expect(page.getByTestId("pay-found-send")).toBeVisible();
    await expect(page.getByTestId("send-tip")).toHaveCount(0);
    await expect(page.getByTestId("pay-recipient-note")).toHaveCount(0);
    await expect(page.getByTestId("pay-amount")).toHaveCount(0);
    await fontsReady(page);
    await shot(page, theme, "none");
  });
}

for (const theme of FUNCTIONAL_THEMES) {
  test(`a new receiving address requires a new preview · ${theme}`, async ({ page }) => {
    await open(page, "profile", theme);
    await page.getByTestId("profile-tips").click();
    const publish = page.getByTestId("tip-core").getByRole("button", { name: "Publish" });
    await publish.click();
    const before = await page.getByTestId("tip-sheet").locator(".withdraw-to").textContent();
    await armed(page.getByTestId("tip-confirm"));
    await page.getByTestId("tip-confirm").click();
    await page.evaluate(() => { window.__dwFixture!.world.wallets[0].receive.issued++; });
    await authorize(page, "pending");
    await expect(page.getByTestId("tip-sheet").getByRole("alert")).toContainText("Review the new address");
    await shot(page, theme, "new-address");
    await publish.click();
    await expect(page.getByTestId("tip-confirm")).toBeVisible();
    await expect(page.getByTestId("tip-sheet").locator(".withdraw-to")).not.toHaveText(before!);
  });

  test(`a balance that cannot pay the username in one payment names the move that comes first · ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(id => {
      const tips = window.__dwFixture!.world.dashpay.tips!;
      tips[id] = { ...tips[id], platform: null, shielded: null };
    }, IDENTITY.mallory);
    await page.getByTestId("sidebar-pay").click();
    await page.getByRole("combobox", { name: "Send to" }).fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
    await expect(page.getByTestId("pay-recipient-note")).toContainText(RECEIVES.core);
    await expect(page.getByTestId("pay-from-auto").getByRole("radio")).toBeChecked();
    for (const source of ["platform"]) {
      await page.getByTestId("pay-from-" + source).getByRole("radio").check();
      await expect(page.getByTestId("pay-from-" + source + "-reason")).toHaveText("This username is paid from your Dash wallet. Move funds there first.");
      await expect(page.getByTestId("pay-from-" + source + "-next")).toHaveText("Move to Dash wallet");
      await expect(page.getByTestId("pay-recipient-note")).toContainText(RECEIVES.core);
      await expect(page.getByTestId("pay-continue")).toHaveCount(0);
      await fontsReady(page);
      await shot(page, theme, "move-first-" + source);
    }
    // Shielded pays their Dash address: what it takes moves as part of the one payment, checked again before it is signed.
    await page.getByTestId("pay-from-shielded").getByRole("radio").check();
    await page.getByTestId("pay-amount").fill("0.1");
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("pay-confirm-user")).toContainText("@mallory");
    await expect(page.getByTestId("pay-confirm-from-shielded")).toHaveText("Shielded balance");
    await page.getByTestId("pay-confirm-cancel").click();
    expect(await page.evaluate(() => window.__dwFixture!.calls)).not.toContain("send_route_start");
  });

  test(`an unresolved Shielded spend blocks a second payment to a username · ${theme}`, async ({ page }) => {
    await open(page, "pay", theme);
    await payFrom(page, "shielded");
    await page.getByTestId("pay-continue").click();
    await armed(page.getByTestId("shielded-go"));
    await page.getByTestId("shielded-go").click();
    await page.evaluate(() => window.__dwFixture!.world.pending.shielded!.unresolved.push({ activityId: "earlier", transition: "a".repeat(64), attempts: 1 }));
    await authorize(page, "pending");
    await expect(page.getByText(/Wait for it to settle before paying this username again/)).toBeVisible();
    await shot(page, theme, "pending-spend");
  });

  test(`an address removed during confirmation stops the payment · ${theme}`, async ({ page }) => {
    await open(page, "pay", theme);
    await payFrom(page, "core");
    await page.getByTestId("pay-continue").click();
    await page.getByTestId("pay-confirm-passphrase").fill("demo");
    await page.evaluate(id => { window.__dwFixture!.world.dashpay.tips![id].core = null; }, IDENTITY.mallory);
    await page.getByTestId("pay-confirm-send").click();
    await expect(page.getByText(/Could not confirm where this username receives payments/)).toBeVisible();
    await shot(page, theme, "stale-core");
    expect(await page.evaluate(() => window.__dwFixture!.calls.includes("draft_broadcast"))).toBe(false);
  });

  for (const action of ["pay-confirm-send", "pay-confirm-unsigned"] as const) {
    test(`an address withdrawn while the review is open stops ${action} · ${theme}`, async ({ page }) => {
      await page.goto(fixtureUrl("dashpay-registered", theme));
      await page.getByTestId("toolbar").waitFor();
      // They publish a Dash address only: once it is gone there is nothing to pay them at.
      await page.evaluate(id => {
        const tips = window.__dwFixture!.world.dashpay.tips!;
        tips[id] = { ...tips[id], platform: null, shielded: null };
      }, IDENTITY.mallory);
      await page.getByTestId("sidebar-pay").click();
      await page.getByRole("combobox", { name: "Send to" }).fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
      await payFrom(page, "core");
      await page.getByTestId("pay-continue").click();
      await page.getByTestId("pay-confirm-passphrase").fill("demo");
      const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter(c => c === "dashpay_tip_addresses").length);
      const before = await reads();
      // The wallet's own news reads what they publish again, behind the open review.
      await page.evaluate(id => {
        const f = window.__dwFixture!;
        f.world.dashpay.tips![id] = { ...f.world.dashpay.tips![id], core: null };
        f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "contacts", identity: f.world.dashpay.identities[0].identity } });
      }, IDENTITY.mallory);
      await expect.poll(reads).toBeGreaterThan(before);
      await expect(page.getByTestId("pay-found-line")).toBeAttached();
      await expect(page.getByTestId("pay-confirm-user")).toContainText("@mallory");
      await (action === "pay-confirm-unsigned" ? createUnsignedFromDetails(page) : page.getByTestId(action).click());
      await expect(page.getByText(/Could not confirm where this username receives payments/)).toBeVisible();
      const calls = await page.evaluate(() => window.__dwFixture!.calls);
      expect(calls.filter(c => ["draft_broadcast", "draft_create_unsigned", "create_unsigned"].includes(c))).toEqual([]);
    });
  }

  /** mallory publishes a Shielded address only, and this wallet's Shielded balance is empty: the Dash wallet pays it. */
  async function onlyShieldedFromDashWallet(page: Page, earlier: "unresolved" | "unrecorded" | null = null, extra = "") {
    await page.goto(fixtureUrl("dashpay-registered", theme, extra));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(([id, pending]) => {
      const f = window.__dwFixture!;
      const tips = f.world.dashpay.tips!;
      tips[id as string] = { ...tips[id as string], core: null, platform: null };
      const s = f.world.pending.shielded!;
      s.balance = "0";
      if (pending === "unresolved") s.unresolved.push({ activityId: "earlier", transition: "a".repeat(64), attempts: 1 });
      if (pending === "unrecorded") s.unrecorded.push({ activityId: "earlier", since: 1 });
      f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
    }, [IDENTITY.mallory, earlier] as const);
    await page.getByTestId("sidebar-pay").click();
    await page.getByRole("combobox", { name: "Send to" }).fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
    await expect(page.getByTestId("pay-recipient-note")).toContainText(RECEIVES.shielded);
    await expect(page.getByTestId("pay-from-core").getByRole("radio")).toBeChecked();
  }

  test(`the Dash wallet pays a username who publishes only a Shielded address · ${theme}`, async ({ page }) => {
    await onlyShieldedFromDashWallet(page);
    const address = (await published(page, "mallory")).shielded!;
    await expect(page.getByTestId("pay-from-core-reason")).toHaveCount(0);
    await page.getByTestId("pay-amount").fill("0.01");
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await addressUnseen(page, address);
    await fontsReady(page);
    await shot(page, theme, "dash-wallet-to-shielded");
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("pay-route-confirm-to")).toHaveText("@mallory");
    await addressUnseen(page, address);
    await shot(page, theme, "review-dash-wallet-to-shielded");
    const reviewed = await page.evaluate(() => window.__dwFixture!.calls.length);
    await authorize(page, page.getByTestId("pay-route-go"));
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("shield_payment"))).toBe(true);
    const since = await page.evaluate(n => window.__dwFixture!.calls.slice(n), reviewed);
    expect(since.slice(0, since.indexOf("shield_payment"))).toContain("dashpay_tip_addresses");
    await addressUnseen(page, address);
    // Leaving the sent payment offers the contact request, as after any payment to a username.
    await expect(page.getByTestId("pay-route-sheet")).toContainText("Payment sent");
    await page.getByTestId("pay-route-go").click();
    await expect(page.getByTestId("pay-contact-offer")).toContainText("Send a contact request?");
  });

  test(`an address withdrawn before the Dash wallet's payment is authorized stops it · ${theme}`, async ({ page }) => {
    await onlyShieldedFromDashWallet(page);
    await page.getByTestId("pay-amount").fill("0.01");
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("pay-route-confirm-to")).toHaveText("@mallory");
    // Withdrawn, and the wallet's own news reads what they publish again behind the open review.
    const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter(c => c === "dashpay_tip_addresses").length);
    const before = await reads();
    await page.evaluate(id => {
      const f = window.__dwFixture!;
      f.world.dashpay.tips![id] = { ...f.world.dashpay.tips![id], shielded: null };
      f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "contacts", identity: f.world.dashpay.identities[0].identity } });
    }, IDENTITY.mallory);
    await expect.poll(reads).toBeGreaterThan(before);
    await expect(page.getByTestId("pay-found-line")).toBeAttached();
    await expect(page.getByTestId("pay-route-confirm-to")).toHaveText("@mallory");
    await authorize(page, page.getByTestId("pay-route-go"));
    await expect(page.getByText(/Could not confirm where this username receives payments/)).toBeVisible();
    expect(await page.evaluate(() => window.__dwFixture!.calls)).not.toContain("shield_payment");
  });

  test(`Escape on the Dash wallet's sent payment offers the contact request too · ${theme}`, async ({ page }) => {
    await onlyShieldedFromDashWallet(page);
    await page.getByTestId("pay-amount").fill("0.01");
    await page.getByTestId("pay-continue").click();
    await authorize(page, page.getByTestId("pay-route-go"));
    await expect(page.getByTestId("pay-route-sheet")).toContainText("Payment sent");
    await page.getByTestId("pay-route-go").focus();
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("pay-contact-offer")).toContainText("Send a contact request?");
  });

  test(`a Dash wallet payment to a username that is still being checked holds a second one · ${theme}`, async ({ page }) => {
    await onlyShieldedFromDashWallet(page);
    await page.evaluate(() => { window.__dwFixture!.world.pending.shielded!.shield = "checking"; });
    await page.getByTestId("pay-amount").fill("0.01");
    await page.getByTestId("pay-continue").click();
    await authorize(page, page.getByTestId("pay-route-go"));
    await expect(page.getByTestId("pay-route-sheet")).toContainText("Payment pending");
    await page.getByTestId("pay-route-go").click();
    await expect(page.getByTestId("pay-route-sheet")).toHaveCount(0);
    // The same username again: the open payment to their address holds it.
    await page.getByRole("combobox", { name: "Send to" }).fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
    await expect(page.getByTestId("pay-recipient-note")).toContainText(RECEIVES.shielded);
    await page.getByTestId("pay-from-core").getByRole("radio").check();
    await page.getByTestId("pay-amount").fill("0.01");
    await expect(page.getByTestId("earlier-text")).toHaveText(/^Your earlier payment of .* to @mallory may still go through\. Finish it before you pay them again\.$/);
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "shield_payment"))).toHaveLength(1);
  });

  test(`a payment to a username from Shielded is named in Activity, never by its address · ${theme}`, async ({ page }) => {
    await open(page, "pay", theme);
    const address = (await published(page, "mallory")).shielded!;
    await payFrom(page, "shielded");
    await page.getByTestId("pay-continue").click();
    await armed(page.getByTestId("shielded-go"));
    await page.getByTestId("shielded-go").click();
    await authorize(page, "pending");
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("shielded_send"))).toBe(true);
    await page.getByTestId("shielded-done").click();
    await page.getByTestId("pay-contact-offer").getByRole("button", { name: "Not now" }).click();
    await page.getByTestId("sidebar-activity").click();
    const row = page.locator('button[data-txid^="shielded:sent:"]').first();
    await expect(row).toContainText("@mallory");
    await fontsReady(page);
    await shot(page, theme, "activity-from-shielded");
    await row.click();
    await expect(page.getByTestId("source-detail-counterparty")).toContainText("@mallory");
    await addressUnseen(page, address);
    await shot(page, theme, "activity-from-shielded-details");
  });

  test(`an open Dash wallet payment to a username holds a Shielded payment to them too · ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate((id) => {
      const f = window.__dwFixture!;
      f.world.dashpay.tips![id] = { ...f.world.dashpay.tips![id], core: null, platform: null };
      f.world.pending.shielded!.shield = "checking";
    }, IDENTITY.mallory);
    const pick = async () => {
      await page.getByTestId("sidebar-pay").click();
      await page.getByRole("combobox", { name: "Send to" }).fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
      await expect(page.getByTestId("pay-recipient-note")).toContainText(RECEIVES.shielded);
    };
    await pick();
    await page.getByTestId("pay-from-core").getByRole("radio").check();
    await page.getByTestId("pay-amount").fill("0.01");
    await page.getByTestId("pay-continue").click();
    await authorize(page, page.getByTestId("pay-route-go"));
    await expect(page.getByTestId("pay-route-sheet")).toContainText("Payment pending");
    await page.getByTestId("pay-route-go").click();
    await expect(page.getByTestId("pay-route-sheet")).toHaveCount(0);
    // The same username from the Shielded balance, which holds funds: the open payment holds it.
    await pick();
    await page.getByTestId("pay-from-shielded").getByRole("radio").check();
    await page.getByTestId("pay-amount").fill("0.01");
    await expect(page.getByTestId("earlier-text")).toHaveText(/^Your earlier payment of .* to @mallory may still go through\. Finish it before you pay them again\.$/);
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    const calls = await page.evaluate(() => window.__dwFixture!.calls);
    expect(calls.filter((c) => c === "shield_payment")).toHaveLength(1);
    expect(calls).not.toContain("shielded_send");
  });

  test(`an unconfirmed payment to a username is asked about at whichever address of theirs is paid · ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate((identity) => {
      const f = window.__dwFixture!;
      const recipient = f.world.dashpay.tips![identity].shielded!;
      f.world.pending.shielded!.pendingShields = [{ txid: "c0ffee05".repeat(8), duffs: 50_000_000, proved: true, consumptionUnknown: true, used: true, recipient, recipientUser: { identity, username: "mallory", displayName: null, avatarUrl: null } }];
      f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
    }, IDENTITY.mallory);
    await page.getByTestId("sidebar-pay").click();
    await page.getByRole("combobox", { name: "Send to" }).fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
    await page.getByTestId("pay-from-shielded").getByRole("radio").check();
    await page.getByTestId("pay-amount").fill("0.01");
    await expect(page.getByTestId("earlier-text")).toHaveText(/^Did @mallory get your earlier payment of/);
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    // From the Dash wallet it goes to their Dash address: the same person, and the same question.
    await page.getByTestId("pay-from-core").getByRole("radio").check();
    await expect(page.getByTestId("pay-recipient-note")).toContainText("at a public Dash address");
    await expect(page.getByTestId("earlier-text")).toHaveText(/^Did @mallory get your earlier payment of/);
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    await page.getByTestId("earlier-not-arrived").click();
    await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
    await expect(page.getByTestId(reviewButton("core"))).toBeVisible();
    await expect(page.getByRole("dialog")).toContainText("@mallory");
  });

  test(`an unconfirmed payment the user answered for does not keep its address from being paid · ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", theme));
    await page.getByTestId("toolbar").waitFor();
    const recipient = (await published(page, "mallory")).shielded!;
    await page.evaluate((recipient) => {
      const f = window.__dwFixture!;
      f.world.pending.shielded!.pendingShields = [{ txid: "c0ffee05".repeat(8), duffs: 50_000_000, proved: true, consumptionUnknown: true, used: true, recipient, said: { arrived: false, at: 1 } }];
      f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
    }, recipient);
    await page.getByTestId("breakdown-shielded").click();
    await expect(page.getByTestId("pending-row")).toContainText("You said it didn't arrive.");
    await page.keyboard.press("Escape");
    for (const [balance, review, call] of [["shielded", "shielded-go", "shielded_send"], ["core", "pay-route-go", "shield_payment"]]) {
      await page.getByTestId("sidebar-home").click();
      await page.getByTestId("sidebar-pay").click();
      await page.getByRole("combobox", { name: "Send to" }).fill(recipient);
      await expect(page.getByTestId("pay-address-form")).toContainText("This is a Shielded address.");
      await page.getByTestId("pay-amount").fill("0.01");
      await page.getByTestId(`pay-from-${balance}`).getByRole("radio").check();
      await expect(page.getByTestId("pay-problem")).toHaveCount(0);
      await page.getByTestId("pay-continue").click();
      await authorize(page, page.getByTestId(review));
      await expect.poll(() => page.evaluate((c) => window.__dwFixture!.calls.includes(c), call)).toBe(true);
      await page.getByTestId(balance === "shielded" ? "shielded-done" : "pay-route-go").click();
    }
  });

  test(`an open Dash wallet payment that turns up behind the Shielded review stops that payment · ${theme}`, async ({ page }) => {
    await open(page, "pay", theme);
    const address = (await published(page, "mallory")).shielded!;
    await payFrom(page, "shielded");
    await page.getByTestId("pay-continue").click();
    await armed(page.getByTestId("shielded-go"));
    // No event tells the form: only the engine's own check, once the payment is authorized, finds it.
    await page.evaluate((recipient) => { window.__dwFixture!.world.pending.shielded!.pendingShields.push({ txid: "f".repeat(64), duffs: 1_000_000, recipient, proved: false, consumptionUnknown: true }); }, address);
    await page.getByTestId("shielded-go").click();
    await authorize(page, "pending");
    await expect(page.getByTestId("shielded-refusal")).toHaveText(/Review this payment again before sending/);
    expect(await page.evaluate(() => window.__dwFixture!.world.pending.shielded!.activity.some((r) => r.counterparty === window.__dwFixture!.world.pending.shielded!.pendingShields[0].recipient))).toBe(false);
  });

  test(`an earlier payment that turns up behind the open review stops the Dash wallet's payment · ${theme}`, async ({ page }) => {
    await onlyShieldedFromDashWallet(page);
    await page.getByTestId("pay-amount").fill("0.01");
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("pay-route-confirm-to")).toHaveText("@mallory");
    // No event tells the form: only the engine's own check, once the payment is authorized, finds it.
    await page.evaluate(() => { window.__dwFixture!.world.pending.shielded!.unresolved.push({ activityId: "earlier", transition: "a".repeat(64), attempts: 1 }); });
    const pending = await page.evaluate(() => window.__dwFixture!.world.pending.shielded!.pendingShields.length);
    await authorize(page, page.getByTestId("pay-route-go"));
    await expect(page.getByTestId("pay-route-refused")).toHaveText(/An earlier payment may still go through. Review this payment again before sending/);
    expect(await page.evaluate(() => window.__dwFixture!.world.pending.shielded!.pendingShields.length)).toBe(pending);
  });

  test(`a Dash wallet payment whose result is unknown offers no contact request · ${theme}`, async ({ page }) => {
    await onlyShieldedFromDashWallet(page, null, "&fail=shield_payment:none");
    await page.getByTestId("pay-amount").fill("0.01");
    await page.getByTestId("pay-continue").click();
    await authorize(page, page.getByTestId("pay-route-go"));
    await expect(page.getByTestId("pay-route-sheet")).toContainText("Payment status unknown");
    await page.getByTestId("pay-route-go").click();
    await expect(page.getByTestId("pay-route-sheet")).toHaveCount(0);
    await expect(page.getByRole("combobox", { name: "Send to" })).toBeVisible();
    await expect(page.getByTestId("pay-contact-offer")).toHaveCount(0);
  });

  for (const earlier of ["unresolved", "unrecorded"] as const) test(`an ${earlier} Shielded payment holds a Dash wallet payment to a username · ${theme}`, async ({ page }) => {
    await onlyShieldedFromDashWallet(page, earlier);
    await page.getByTestId("pay-amount").fill("0.01");
    await expect(page.getByTestId("pay-problem")).toHaveText(/An earlier Shielded payment may still go through/);
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    await fontsReady(page);
    if (earlier === "unresolved") await shot(page, theme, "dash-wallet-held");
    const calls = await page.evaluate(() => window.__dwFixture!.calls);
    expect(calls.filter(c => ["shield_payment_quote", "shield_payment", "send_route_start"].includes(c))).toEqual([]);
  });

  for (const kind of ["platform", "shielded"] as const) {
    test(`a changed name at authorization stops the ${kind} payment · ${theme}`, async ({ page }) => {
      await open(page, "pay", theme);
      await payFrom(page, kind);
      await page.getByTestId("pay-continue").click();
      await armed(page.getByTestId(reviewButton(kind)));
      await page.getByTestId(reviewButton(kind)).click();
      await page.evaluate(id => {
        window.__dwFixture!.world.dashpay.directory.find(u => u.username === "mallory")!.identity = id;
      }, IDENTITY.bob);
      await authorize(page, "pending");
      await expect(page.getByText(/Could not confirm where this username receives payments/)).toBeVisible();
      await shot(page, theme, "stale-" + kind);
      const calls = await page.evaluate(() => window.__dwFixture!.calls);
      expect(calls).toContain("revoke_grant");
      expect(calls.filter(c => ["platform_send", "shielded_send", "shield_payment", "send_route_start"].includes(c))).toEqual([]);
    });
  }

  test(`a conflicting profile edit refreshes the addresses · ${theme}`, async ({ page }) => {
    await open(page, "profile", theme);
    await page.getByTestId("profile-tips").click();
    await page.getByTestId("tip-core").getByRole("button", { name: "Publish" }).click();
    await armed(page.getByTestId("tip-confirm"));
    await page.getByTestId("tip-confirm").click();
    await page.evaluate(ids => {
      const tips = window.__dwFixture!.world.dashpay.tips!;
      tips[ids.alice] = { ...tips[ids.bob], revision: "2", core: null, shielded: null };
    }, IDENTITY);
    await authorize(page, "pending");
    await expect(page.getByText(/Your profile changed/)).toBeVisible();
    await expect(page.getByTestId("tip-platform").getByRole("button", { name: "Remove" })).toBeVisible();
    await shot(page, theme, "conflict");
  });

  test(`a profile that cannot be read says so and reads again · ${theme}`, async ({ page }) => {
    await open(page, "contacts", theme);
    await page.evaluate(() => { window.__dwFixture!.world.dashpay.searchOffline = true; });
    await page.getByTestId("send-tip").click();
    await expect(page.getByTestId("pay-found-line")).toHaveText("Could not verify this profile. Check your connection and try again.");
    await expect(page.getByTestId("pay-recipient-note")).toHaveCount(0);
    await expect(page.getByTestId("pay-amount")).toHaveCount(0);
    await fontsReady(page);
    await shot(page, theme, "offline");
    await page.evaluate(() => { window.__dwFixture!.world.dashpay.searchOffline = false; });
    await page.getByTestId("pay-found-reread").click();
    await expect(page.getByTestId("pay-recipient-note")).toContainText("@bob receives this");
  });

  test(`a Shielded balance still being scanned holds the form back until the Dash wallet is picked · ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      f.world.pending.shielded!.ready = false;
      f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
    });
    await page.getByTestId("sidebar-pay").click();
    await page.getByRole("combobox", { name: "Send to" }).fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
    await page.getByTestId("pay-amount").fill("0.01");
    await expect(page.getByTestId("pay-footer")).toContainText("To pay without it, choose Dash wallet under From.");
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    await expect(page.getByTestId("pay-recipient-note")).toHaveCount(0);
    // They publish a Dash address too, which the Dash wallet pays now.
    await page.getByTestId("pay-from-core").getByRole("radio").check();
    await expect(page.getByTestId("pay-recipient-note")).toContainText(RECEIVES.core);
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
  });

  test(`a Shielded balance still being scanned does not hold back the form to a username without a Shielded address · ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate((id) => {
      const f = window.__dwFixture!;
      const tips = f.world.dashpay.tips!;
      tips[id] = { ...tips[id], shielded: null };
      f.world.pending.shielded!.ready = false;
      f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
    }, IDENTITY.mallory);
    await page.getByTestId("sidebar-pay").click();
    await page.getByRole("combobox", { name: "Send to" }).fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
    await expect(page.getByTestId("pay-recipient-note")).toContainText(RECEIVES.core);
    await expect(page.getByTestId("pay-from-core").getByRole("radio")).toBeChecked();
    await page.getByTestId("pay-amount").fill("0.01");
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
  });

  test(`funds in the Platform balance alone start the payment on their Platform address · ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(`(() => {
      const f = window.__dwFixture; const w = f.world; const wallet = w.wallets[0];
      wallet.coins = [];
      for (const k of Object.keys(wallet.summary.balances)) if (typeof wallet.summary.balances[k] === "number") wallet.summary.balances[k] = 0;
      w.pending.shielded.balance = "0";
      f.emit({ kind: "balances", network: w.launch.network.dirName, walletId: wallet.summary.walletId, balances: null });
      f.emit({ kind: "platform", network: w.launch.network.dirName, walletId: wallet.summary.walletId, change: { domain: "shielded" } });
    })()`);
    await page.getByTestId("sidebar-pay").click();
    await page.getByRole("combobox", { name: "Send to" }).fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
    await expect(page.getByTestId("pay-recipient-note")).toContainText(RECEIVES.platform);
    await expect(page.getByTestId("pay-from-platform").getByRole("radio")).toBeChecked();
    await page.getByTestId("pay-amount").fill("0.01");
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
  });

  test(`your own username, and someone whose request waits, keep their card · ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", theme));
    await page.getByTestId("toolbar").waitFor();
    // Both publish every kind of address: neither is paid at one from here.
    await page.evaluate(ids => {
      const dp = window.__dwFixture!.world.dashpay;
      const all = dp.tips![ids.mallory];
      dp.tips![ids.alice] = { ...all };
      dp.tips![ids.grace] = { ...all };
      dp.directory.push({ identity: ids.alice, username: "alice", displayName: null, avatarUrl: null, relation: "isSelf", unverified: false });
    }, IDENTITY);
    await page.getByTestId("sidebar-pay").click();
    const field = page.getByRole("combobox", { name: "Send to" });
    await field.fill(`dashpay://user?id=${IDENTITY.alice}&username=alice`);
    await expect(page.getByTestId("pay-found-line")).toHaveText("This is you.");
    await expect(page.getByTestId("pay-recipient-note")).toHaveCount(0);
    await page.getByTestId("pay-found-back").click();
    await field.fill(`dashpay://user?id=${IDENTITY.grace}&username=grace`);
    await expect(page.getByTestId("pay-found-pay")).toHaveText("Accept and pay");
    await expect(page.getByTestId("pay-recipient-note")).toHaveCount(0);
    expect(await page.evaluate(() => window.__dwFixture!.calls)).not.toContain("dashpay_tip_addresses");
  });

  test(`shielded publishing waits for a usable account · ${theme}`, async ({ page }) => {
    await open(page, "profile", theme);
    await page.evaluate(() => { window.__dwFixture!.world.pending.shielded!.spendsAvailable = false; });
    await page.getByTestId("profile-tips").click();
    await expect(page.getByTestId("tip-shielded").getByRole("button", { name: "Publish" })).toBeDisabled();
    await expect(page.getByTestId("tip-shielded")).toContainText("finish syncing");
    await expect(page.getByTestId("tip-platform").getByRole("button", { name: "Publish" })).toBeEnabled();
    await shot(page, theme, "unavailable");
  });
}

test("clearing the recipient ends the payment to the username", async ({ page }) => {
  await open(page, "pay", "light");
  await payFrom(page, "core");
  await page.getByTestId("pay-recipient-clear").click();
  await expect(page.getByTestId("pay-recipient-note")).toHaveCount(0);
  await expect(page.getByTestId("pay-address")).toHaveValue("");
  await page.getByTestId("pay-address").fill("y" + "c".repeat(33));
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await expect(page.getByTestId("pay-payee")).toHaveCount(0);
});

test("a held Platform payment keeps its own recipient when retried while paying a username", async ({ page }) => {
  await open(page, "pay", "light");
  const payee = "tdash1sq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h";
  await page.evaluate(terms => {
    const f = window.__dwFixture!;
    const p = f.world.pending.platform!;
    p.terms["ps-held"] = terms;
    p.activity.unshift({ id: "ps-held", kind: "send", state: "failed", credits: "1000000000", address: null, to: terms.to, expectedDuffs: null, feeCredits: null, at: 1700000000, mayLand: true, estimated: false });
    p.nextSend = "failed";
    p.thenSend = "done";
    f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "platformAddresses" } });
  }, sendTerms(payee, 1_000_000_000n));
  await page.getByTestId("pay-from-platform").getByRole("radio").check();
  await expect(page.getByTestId("pay-recipient-note")).toContainText("@mallory");
  await page.getByTestId("platform-send-retry-held").click();
  for (const result of ["Did not go through", "Sent"]) {
    await expect(page.getByTestId("platform-send-confirm-to")).toHaveText(payee);
    await authorize(page, page.getByTestId("platform-send-go"));
    await expect(page.getByTestId("platform-send-outcome-title")).toHaveText(result);
    if (result !== "Sent") await page.getByTestId("platform-send-retry").click();
  }
});

test("retrying a Platform payment to a username still verifies the address they publish", async ({ page }) => {
  await open(page, "pay", "light");
  await page.evaluate(() => {
    const p = window.__dwFixture!.world.pending.platform!;
    p.nextSend = "failed";
    p.thenSend = "done";
  });
  await payFrom(page, "platform");
  await page.getByTestId("pay-continue").click();
  await authorize(page, page.getByTestId("platform-send-go"));
  await page.getByTestId("platform-send-retry").click();
  await armed(page.getByTestId("platform-send-go"));
  await page.getByTestId("platform-send-go").click();
  await page.evaluate(id => { window.__dwFixture!.world.dashpay.tips![id].platform = null; }, IDENTITY.mallory);
  await authorize(page, "pending");
  await expect(page.getByText(/Could not confirm where this username receives payments/)).toBeVisible();
  expect(await page.evaluate(() => window.__dwFixture!.calls.filter(c => c === "platform_send"))).toHaveLength(1);
});

for (const theme of FUNCTIONAL_THEMES) {
  test(`retrying a stored payment to a username checks its original owner even when the current profile has the same address · ${theme}`, async ({ page }) => {
    await open(page, "pay", theme);
    const address = await page.evaluate(id => window.__dwFixture!.world.dashpay.tips![id].platform!, IDENTITY.mallory);
    const terms = { ...sendTerms(address, 1_000_000_000n), tip: { identity: IDENTITY.bob, username: "bob" } };
    await page.evaluate(held => {
      const f = window.__dwFixture!;
      const p = f.world.pending.platform!;
      p.terms["ps-held"] = held;
      p.activity.unshift({ id: "ps-held", kind: "send", state: "failed", credits: "1000000000", address: null, to: held.to, expectedDuffs: null, feeCredits: null, at: 1700000000, mayLand: true, estimated: false });
      f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "platformAddresses" } });
    }, terms);
    await page.getByTestId("pay-from-platform").getByRole("radio").check();
    await expect(page.getByTestId("pay-recipient-note")).toContainText("@mallory");
    await page.getByTestId("platform-send-retry-held").click();
    await armed(page.getByTestId("platform-send-go"));
    await page.getByTestId("platform-send-go").click();
    await page.evaluate(id => { window.__dwFixture!.world.dashpay.tips![id].platform = null; }, IDENTITY.bob);
    await authorize(page, "pending");
    await expect(page.getByText(/Could not confirm where this username receives payments/)).toBeVisible();
    expect(await page.evaluate(() => window.__dwFixture!.world.pending.platform!.activity.filter(a => a.kind === "send").map(a => a.id))).toEqual(["ps-held"]);
    await shot(page, theme, "stale-held");
  });
}

// Coins chosen before a username is entered decide what pays it. Whatever they hold, the form opens on an address
// they can pay, with the coins at hand and Review or its reason: never on one that leaves neither.
test.describe("a username paid from chosen coins", () => {
  type Publishes = readonly Kind[];
  /** mallory publishes `publishes`; the Shielded balance is as `shielded` says, the Platform balance holds some, once it is read. */
  async function start(page: Page, publishes: Publishes, shielded: "funded" | "empty" = "empty", platform: "read" | "loading" | "failed" = "read") {
    await page.goto(fixtureUrl("dashpay-registered", "light", { read: "", loading: "&hold=platform_addresses", failed: "&fail=platform_addresses:feature" }[platform]));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(
      ({ id, publishes, shielded }) => {
        const f = window.__dwFixture!;
        const w = f.world;
        const all = w.dashpay.tips![id];
        const kept = (kind: Kind) => (publishes.includes(kind) ? all[kind] : null);
        w.dashpay.tips![id] = { ...all, core: kept("core"), shielded: kept("shielded"), platform: kept("platform") };
        if (shielded === "empty") w.pending.shielded!.balance = "0";
        // The page may have read it already.
        f.emit({ kind: "platform", network: "testnet", walletId: w.wallets[0].summary.walletId, change: { domain: "shielded" } });
      },
      { id: IDENTITY.mallory, publishes, shielded },
    );
    await page.getByTestId("sidebar-pay").click();
    await page.getByRole("combobox", { name: "Send to" }).fill(PAYEE);
    await openPaySection(page, "pay-more-options");
  }
  const tick = async (page: Page, count: number) => {
    if (!(await page.getByTestId("coins-sheet").isVisible())) await page.getByTestId("coin-choose").click();
    const boxes = page.getByTestId("coin-table").locator("tbody input:enabled");
    for (let i = 0; i < count; i++) await boxes.nth(i).check();
    await page.getByTestId("coins-done").click();
  };
  const toMallory = async (page: Page) => {
    await page.getByTestId("pay-recipient-clear").click();
    await page.getByRole("combobox", { name: "Send to" }).fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
  };
  /** Every coin of the wallet locked, or free again; or spent. */
  const coins = (page: Page, state: "held" | "free" | "spent") =>
    page.evaluate((state) => {
      const f = window.__dwFixture!;
      const wallet = f.world.wallets[0];
      if (state === "spent") wallet.coins = [];
      for (const coin of wallet.coins) Object.assign(coin, { userLocked: state === "held", spendable: state === "free" });
      f.emit({ kind: "balances", walletId: wallet.summary.walletId, network: f.world.launch.network.dirName, balances: wallet.summary.balances! });
    }, state);
  const startsOn = async (page: Page, kind: Kind) => {
    await expect(page.getByTestId("pay-recipient-note")).toHaveText(new RegExp(`^@mallory receives this ${RECEIVES[kind]}`));
    await expect(page.getByTestId("pay-from-core").getByRole("radio")).toBeChecked();
    await expect(page.getByTestId("pay-amount")).toBeVisible();
    await expect(page.getByTestId("pay-continue")).toBeVisible();
    await expect(page.getByTestId("coin-choose")).toBeVisible();
  };

  for (const publishes of [["core"], ["core", "platform"], ["core", "shielded"], ["core", "shielded", "platform"]] as Publishes[])
    for (const state of ["no coin chosen", "free", "held", "spent", "unread"] as const)
      test(`they publish ${publishes.join(", ")}; ${state}`, async ({ page }) => {
        await start(page, publishes);
        await page.getByTestId("coin-choice-selected").check();
        if (state === "unread") await page.evaluate(() => ["max_spendable", "coin_selection_summary"].forEach((c) => window.__dwFixture!.fail(c as "max_spendable", "feature")));
        await tick(page, state === "no coin chosen" ? 0 : 2);
        if (state === "held" || state === "spent") await coins(page, state);
        await toMallory(page);
        await startsOn(page, "core");
        await expect(page.getByTestId("pay-available")).toHaveCount(state === "free" ? 1 : 0);
        await page.getByTestId("pay-amount").fill("0.01");
        // Only the figures failed: the payment's own estimate answers.
        if (state === "free" || state === "unread") return expect(page.getByTestId("pay-continue")).toBeEnabled();
        await expect(page.getByTestId("pay-problem")).toHaveText(state === "no coin chosen" ? "Choose the coins to send with." : "A selected coin is no longer available. Choose the coins again.");
        await expect(page.getByTestId("pay-continue")).toBeDisabled();
        if (state === "spent") return;
        // Chosen now, or free again, and it goes on from there.
        if (state === "held") await coins(page, "free");
        else await tick(page, 1);
        await expect(page.getByTestId("pay-continue")).toBeEnabled();
      });

  test("the form doesn't wait for what the coins hold", async ({ page }) => {
    await start(page, ["core", "platform"]);
    await page.getByTestId("coin-choice-selected").check();
    await tick(page, 0);
    const release = [];
    for (const command of ["max_spendable", "coin_selection_summary"] as const) release.push(await page.evaluateHandle((c) => window.__dwFixture!.hold(c, undefined, true), command));
    await tick(page, 1);
    await toMallory(page);
    await startsOn(page, "core");
    await expect(page.getByTestId("pay-available")).toHaveCount(0);
    for (const r of release) await r.evaluate((r) => r());
    await expect(page.getByTestId("pay-available")).toBeVisible();
  });

  test("without a Dash address the coins pay the Shielded one, not a Platform one they can't", async ({ page }) => {
    await start(page, ["shielded", "platform"]);
    await page.getByTestId("coin-choice-selected").check();
    await tick(page, 1);
    await toMallory(page);
    await startsOn(page, "shielded");
    await page.getByTestId("pay-amount").fill("0.01");
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
  });

  for (const read of ["loading", "failed"] as const)
    test(`without a Dash address the coins start on the Shielded one ${read === "loading" ? "while the Platform balance is read" : "when the Platform balance can't be read"}`, async ({ page }) => {
      await start(page, ["shielded", "platform"], "empty", read);
      await page.getByTestId("coin-choice-selected").check();
      await tick(page, 1);
      await toMallory(page);
      await startsOn(page, "shielded");
      await page.getByTestId("pay-amount").fill("0.01");
      await expect(page.getByTestId("pay-continue")).toBeEnabled();
    });

  // The Dash wallet pays a Shielded address too: a funded Shielded balance still decides that it is that one.
  test("held coins start on the Shielded address while the Shielded balance holds funds, with the coins and the reason", async ({ page }) => {
    await start(page, ["core", "shielded"], "funded");
    await page.getByTestId("coin-choice-selected").check();
    await tick(page, 1);
    await coins(page, "held");
    await toMallory(page);
    await startsOn(page, "shielded");
    await page.getByTestId("pay-amount").fill("0.01");
    await expect(page.getByTestId("pay-problem")).toHaveText("A selected coin can't pay a Shielded address. Choose confirmed coins that aren't locked, mixed or in use.");
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    await coins(page, "free");
    await expect(page.getByTestId("pay-problem")).toHaveCount(0);
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    // Their Dash address instead: another balance, then the Dash wallet again. The coins stay chosen.
    await page.getByTestId("pay-from-shielded").getByRole("radio").check();
    await page.getByTestId("pay-from-core").getByRole("radio").check();
    await startsOn(page, "core");
    await expect(page.getByTestId("coin-choice-selected")).toBeChecked();
    await expect(page.getByTestId("coin-chosen")).toHaveText(/^1 coin · /);
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
  });

  // Only chosen coins say which address: Mixed can be the form's own pick, and a payment never moves to a
  // public address by itself.
  test("with Mixed chosen no other balance pays them, until the user goes back to any balance: then Shielded does", async ({ page }) => {
    await start(page, ["core", "shielded"], "funded");
    await page.getByTestId("coin-choice-mixed").check();
    await toMallory(page);
    await page.getByTestId("pay-amount").fill("0.01");
    await expect(page.getByTestId("pay-from-mixed").getByRole("radio")).toBeChecked();
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    await page.getByTestId("pay-from-use-any").click();
    await expect(page.getByTestId("pay-from-auto").getByRole("radio")).toBeChecked();
    await expect(page.getByTestId("pay-from-auto-detail")).toHaveText("Comes from your Shielded balance.");
    await expect(page.getByTestId("pay-recipient-note")).toHaveText(new RegExp(`^@mallory receives this ${RECEIVES.shielded}`));
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
  });

  test("with only mixed coins in the Dash wallet, they are paid from Shielded, not at a public address", async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", "light"));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate((id) => {
      const f = window.__dwFixture!;
      const w = f.world;
      w.dashpay.tips![id] = { ...w.dashpay.tips![id], platform: null };
      const wallet = w.wallets[0];
      const amount = 100_001_000;
      wallet.coins = [{ ...wallet.coins[0], amount, confirmations: 10, spendable: true, coinjoinDenominated: true, coinjoinRounds: 16 }];
      const b = wallet.summary.balances!;
      wallet.summary = { ...wallet.summary, balances: { ...b, confirmed: amount, total: b.total - b.confirmed + amount } };
      w.coinjoin.settings.targetAmountDash = 0.01;
      w.coinjoin.settings.enabled = true;
      w.coinjoin.mixers[wallet.summary.walletId] = {
        state: "mixing",
        stopReason: null,
        status: { kind: "mixingInProgress" },
        progress: { overallPercent: 100, denominatedPercent: 100, partiallyMixedPercent: 100, mixedPercent: 100, averageRounds: 16 },
        sessions: [],
        queueSize: 0,
      };
      const [network, walletId] = [w.launch.network.dirName, wallet.summary.walletId];
      f.emit({ kind: "balances", walletId, network, balances: wallet.summary.balances! });
      f.emit({ kind: "coinJoin", network, walletId });
    }, IDENTITY.mallory);
    await page.getByTestId("sidebar-pay").click();
    await expect(page.getByTestId("pay-from-auto").getByRole("radio")).toBeChecked();
    await page.getByRole("combobox", { name: "Send to" }).fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
    await expect(page.getByTestId("pay-recipient-note")).toHaveText(new RegExp(`^@mallory receives this ${RECEIVES.shielded}`));
    await expect(page.getByTestId("pay-from-auto").getByRole("radio")).toBeChecked();
    await page.getByTestId("pay-amount").fill("0.01");
    await expect(page.getByTestId("pay-from-auto-detail")).toHaveText("Comes from your Shielded balance.");
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
  });
});
