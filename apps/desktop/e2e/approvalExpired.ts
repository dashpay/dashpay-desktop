import type { Page } from "@playwright/test";
import type { CommandName } from "../src/api/generated/commands";
import type { ErrorCode } from "../src/api/generated/types";

export const EXPIRED = "The authorization expired. Try again.";
export const SEND_EXPIRED = "The authorization expired. Send again.";

/** A payment from Shielded to a Dash address has two approvals: the payment's own and the move's. Either may be gone. */
export const APPROVALS = ["send.grant_invalid", "platform.grant_invalid"] as const satisfies ErrorCode[];

/** Payments need no passphrase for five minutes, and those end as the next call of `command` goes out. */
export async function endsAtPress(page: Page, command: CommandName, code: ErrorCode = "platform.grant_invalid") {
  await page.evaluate(({ command, code }) => {
    const f = window.__dwFixture!;
    f.world.paymentAuth = false;
    f.world.signingUntil = Date.now() + 5 * 60_000;
    f.fail(command, { code, message: "grant invalid", data: null });
  }, { command, code });
}

/** The five minutes are over: from now on a call is answered as its approval deserves. */
export async function ended(page: Page, command: CommandName) {
  await page.evaluate((command) => {
    const f = window.__dwFixture!;
    f.world.signingUntil = Date.now() - 1;
    f.fail(command, null);
  }, command);
}

/** The payments that went out, and how often Send reached the wallet. */
export const paid = (page: Page) =>
  page.evaluate(() => {
    const f = window.__dwFixture!;
    return { asked: f.calls.filter((c) => c === "send_route_start").length, payments: Object.values(f.world.sendRoutes ?? {}).flat().length };
  });

/** A coin arrives in the Dash wallet: what it pays into Shielded has a higher fee limit from now on. */
export async function coinArrives(page: Page) {
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    const coin = w.coins[0];
    w.coins = [...w.coins, { ...coin, outpoint: { ...coin.outpoint, txid: "cd".repeat(32) }, amount: 10_000_000 }];
    f.world.pending.shielded!.lockFeeDuffs = 1_148;
    f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: w.summary.walletId, balances: null });
  });
}

/** The payments to a Shielded address that went out from the Dash wallet, and how often Send reached the wallet. */
export const paidShielded = (page: Page) =>
  page.evaluate(() => {
    const f = window.__dwFixture!;
    return { asked: f.calls.filter((c) => c === "shield_payment").length, payments: f.world.pending.shielded!.activity.length };
  });
