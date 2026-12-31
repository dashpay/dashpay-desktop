// The fixture's send engine (send.ts, U-03 D18), through the generated commands as the Pay
// screen calls them: the estimate and its refusals, the payment-authentication rule, the spend
// grant's cap, the broadcast outcomes and handles (E0-13 D8), the transaction actions, Receive.

import { clearMocks } from "@tauri-apps/api/mocks";
import { listen } from "@tauri-apps/api/event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as cmd from "../api/generated/commands";
import type { AppEvent } from "../api/generated/commands";
import type { OutPoint, Recipient } from "../api/generated/types";
import { installFixture, type FixtureHandle } from "./index";
import { FIXTURE_PASSPHRASE, FIXTURE_WALLET_ID as W, SECOND_WALLET_ID } from "./scenarios";
import { registered } from "./dashpay";
import { classifyAddress, paymentUri, parseAmount, qrMatrix, receiveAddress } from "./send";

const PAYEE = "yXdjeVZqmWp4ZcVJ2Hh8hcFhUzFE8wD1Cd";
const PASS = { kind: "passphrase", passphrase: FIXTURE_PASSPHRASE } as const;
const pay = (amount: number, extra: Partial<Recipient> = {}): Recipient => ({ address: PAYEE, amount, subtractFeeFromAmount: false, label: null, message: null, ...extra });

let fixture: FixtureHandle;
beforeEach(() => {
  vi.stubGlobal("window", globalThis);
  fixture = installFixture({ scenario: "funded" });
});
afterEach(() => {
  clearMocks();
  vi.unstubAllGlobals();
});

async function draftFor(r: Recipient) {
  const d = await cmd.newTxDraft(W);
  await cmd.draftSetRecipients(d, [r], null, []);
  return d;
}

async function prepared(r: Recipient) {
  const d = await draftFor(r);
  const est = await cmd.draftEstimate(d);
  const grant = await cmd.authorize({ kind: "payment", maxDuffs: est.totalSent + est.fee, to: { kind: "draft", draft: d, receivedDuffs: est.totalSent } }, W, PASS);
  return { d, est, p: await cmd.draftPrepare(d, grant.id) };
}

it.each(["platform", "shielded"] as const)("keeps a %s request and routes its link back to the selected address", async (pool) => {
  fixture.world.dashpay = registered();
  await cmd.setUsernameInRequests(W, true);
  const shown = pool === "platform" ? await cmd.platformReceiveAddress(W) : await cmd.shieldedReceiveAddress(W);
  const request = await cmd.createReceiveRequest(W, 12345, "A & B", "Dinner", true, pool);
  const { address } = request;
  expect(address === shown.address).toBe(pool === "platform");
  expect(request).toMatchObject({ pool, username: pool === "shielded" ? null : "alice" });
  expect(await cmd.receiveRequests(W)).toEqual([request]);
  expect(await cmd.routeLink("testnet", request.uri)).toMatchObject({
    kind: "pay", uri: { address, amount: 12345, label: "A & B", message: "Dinner" }, username: request.username,
  });
  await cmd.deleteReceiveRequest(W, request.id);
  expect(await cmd.receiveRequests(W)).toEqual([]);
});

it("gives a different Shielded address each time, as long as the wallet's own", async () => {
  const own = (await cmd.shieldedReceiveAddress(W)).address;
  const seen = new Set([own]);
  for (let i = 0; i < 40; i++) seen.add((await cmd.shieldedNewAddress(W)).address);
  seen.add((await cmd.createReceiveRequest(W, null, null, null, null, "shielded")).address);
  expect(seen.size).toBe(42);
  expect([...seen].every((a) => a.length === own.length)).toBe(true);
});

describe("fixture receive username (DP3-03)", () => {
  it("is the main name, and a stored request follows it when read", async () => {
    expect(await cmd.receiveUsername(W)).toBeNull();
    const plain = await cmd.createReceiveRequest(W, null, "Rent", null, null, "dash");
    expect(plain).toMatchObject({ username: null, uri: `dash:${plain.address}?label=Rent` });
    fixture.world.dashpay = registered();
    await cmd.setUsernameInRequests(W, true);
    expect(await cmd.receiveUsername(W)).toBe("alice");
    const [stored] = await cmd.receiveRequests(W);
    expect(stored).toMatchObject({ id: plain.id, username: "alice", uri: `dash:${plain.address}?label=Rent&user=alice` });
    fixture.world.dashpay.identities[0].namesUpdating = true;
    expect(await cmd.receiveUsername(W)).toBeNull();
    await expect(cmd.receiveUsername("ff".repeat(32))).rejects.toMatchObject({ code: "wallet_not_found" });
  });

  it("leaves the username out while the wallet's opt-out is off, and stored requests follow (DP3-03b)", async () => {
    fixture.world.dashpay = registered();
    await cmd.setUsernameInRequests(W, true);
    expect(await cmd.usernameInRequests(W)).toBe(true);
    const stored = await cmd.createReceiveRequest(W, null, "Rent & co", null, null, "dash");
    expect(stored.uri).toBe(`dash:${stored.address}?label=Rent%20%26%20co&user=alice`);
    await cmd.setUsernameInRequests(W, false);
    expect(await cmd.usernameInRequests(W)).toBe(false);
    expect(await cmd.receiveUsername(W)).toBeNull();
    const fresh = await cmd.createReceiveRequest(W, null, null, null, null, "dash");
    expect(fresh).toMatchObject({ username: null, uri: `dash:${fresh.address}` });
    expect((await cmd.receiveRequests(W)).map((r) => [r.username, r.uri])).toEqual([
      [null, `dash:${fresh.address}`],
      [null, `dash:${stored.address}?label=Rent%20%26%20co`],
    ]);
    await cmd.setUsernameInRequests(W, true);
    expect((await cmd.receiveRequests(W))[1]).toEqual(stored);
    await expect(cmd.setUsernameInRequests("ff".repeat(32), false)).rejects.toMatchObject({ code: "wallet_not_found" });
  });

  it("defaults off and persists a per-request opt-in without changing the wallet setting", async () => {
    fixture.world.dashpay = registered();
    expect(await cmd.usernameInRequests(W)).toBe(false);
    const plain = await cmd.createReceiveRequest(W, null, null, null, false, "dash");
    const named = await cmd.createReceiveRequest(W, null, "Rent", null, true, "dash");
    expect(plain.username).toBeNull();
    expect(named.username).toBe("alice");
    expect(await cmd.usernameInRequests(W)).toBe(false);
    expect(await cmd.receiveRequests(W)).toEqual([named, plain]);
    await cmd.setUsernameInRequests(W, true);
    expect((await cmd.receiveRequests(W))[1].username).toBeNull();
  });

  it("stores no request whose amount is out of range", async () => {
    await expect(cmd.createReceiveRequest(W, -1, "Rent", null, null, "dash")).rejects.toMatchObject({ code: "invalid_argument" });
    expect(await cmd.receiveRequests(W)).toEqual([]);
  });
});

describe("fixture spend of unconfirmed funds (QT-065, owner ruling 2026-12-12)", () => {
  /** The funded wallet with only its unconfirmed coin left (someone else's payment, or the wallet's
   * own change with `own`), or with one confirmed coin beside it. */
  const onlyPending = (keepConfirmed = 0, own = true) => {
    const w = fixture.world.wallets[0];
    const pending = w.coins.find((u) => u.confirmations === 0 && !u.instantLocked)!;
    const confirmed = w.coins.find((u) => u.confirmations > 0)!;
    pending.isChange = own;
    w.coins = [pending, ...(keepConfirmed > 0 ? [{ ...confirmed, amount: keepConfirmed }] : [])];
    return { pending, confirmed };
  };
  const max = () => cmd.maxSpendable(W, { kind: "any" }, { kind: "perKb", duffsPerKb: 1000 });
  /** The coins a prepared payment of `amount` spends; their reservation is dropped again. */
  const inputs = async (amount: number) => {
    const txids = (await prepared(pay(amount))).p.summary.inputs.map((i) => i.outpoint.txid);
    for (const u of fixture.world.wallets[0].coins) if (u.reserved) Object.assign(u, { reserved: false, spendable: u.confirmations > 0 || u.instantLocked });
    return txids;
  };
  /** A payment of `amount` from the coin `coin` by coin control. */
  const picked = async (amount: number, coin: OutPoint) => {
    const d = await draftFor(pay(amount));
    await cmd.draftSetSource(d, { kind: "outpoints", outpoints: [coin] });
    return d;
  };

  it("spends a wallet whose only coin is its own unconfirmed change, and Max counts it", async () => {
    const { pending } = onlyPending();
    expect(await max()).toBe(pending.amount);
    expect(await inputs(2_000_000)).toEqual([pending.outpoint.txid]);
  });

  it("takes confirmed coins first and adds its own unconfirmed one when they fall short", async () => {
    const { pending, confirmed } = onlyPending(5_000_000);
    expect(await max()).toBe(pending.amount + 5_000_000);
    expect(await inputs(2_000_000)).toEqual([confirmed.outpoint.txid]);
    expect((await inputs(22_000_000)).toSorted()).toEqual([confirmed.outpoint.txid, pending.outpoint.txid].toSorted());
    // Once it is added the largest coin goes first, as dw-engine selects: alone where it pays alone.
    expect(await inputs(10_000_000)).toEqual([pending.outpoint.txid]);
  });

  it("gives small change to the fee on a draft that says so, and leaves a small coin beside a larger one", async () => {
    const { confirmed } = onlyPending(1_774);
    const amount = 20_000_000 - 200_000;
    const d = await draftFor(pay(amount));
    expect(await cmd.draftEstimate(d)).toMatchObject({ fee: 22_600, change: 177_400, inputCount: 1 });
    fixture.world.send.drafts[d].smallChangeToFee = true;
    expect(await cmd.draftEstimate(d)).toMatchObject({ fee: 200_000, change: null, inputCount: 1, leftOver: 200_000 - 19_200 });
    expect(await inputs(amount)).not.toContain(confirmed.outpoint.txid);
  });

  it("never spends someone else's unconfirmed payment automatically; coin control does, and says it waits", async () => {
    const { pending } = onlyPending(5_000_000, false);
    expect(await max()).toBe(5_000_000);
    const refusal = await cmd.draftEstimate(await draftFor(pay(10_000_000))).catch((e: cmd.AppError) => e);
    expect(refusal).toMatchObject({ code: "send.amount_exceeds_balance", data: { kind: "duffs", available: 5_000_000 } });
    const listed = (await cmd.utxos(W, { includeLocked: true, fullyMixedOnly: false, minConfirmations: null })).find((u) => u.outpoint.txid === pending.outpoint.txid);
    expect(listed).toMatchObject({ dustLocked: false, receivedUnconfirmed: true, spendable: true });
    const d = await picked(2_000_000, pending.outpoint);
    const est = await cmd.draftEstimate(d);
    expect(est.waitsForIncoming).toBe(true);
    const grant = await cmd.authorize({ kind: "payment", maxDuffs: est.totalSent + est.fee, to: { kind: "draft", draft: d, receivedDuffs: est.totalSent } }, W, PASS);
    expect((await cmd.draftPrepare(d, grant.id)).summary).toMatchObject({ waitsForIncoming: true });
  });

  it("refuses a swap deposit or a payment request from someone else's unconfirmed payment", async () => {
    const { pending } = onlyPending(0, false);
    const d = await picked(2_000_000, pending.outpoint);
    fixture.world.send.drafts[d].swapMemo = "=:ETH.ETH:0x0";
    expect(await cmd.draftEstimate(d).catch((e: cmd.AppError) => e)).toMatchObject({ code: "invalid_argument" });
    const request = await picked(2_000_000, pending.outpoint);
    fixture.world.send.drafts[request].instantSend = true;
    expect(await cmd.draftEstimate(request).catch((e: cmd.AppError) => e)).toMatchObject({ code: "invalid_argument" });
  });

  it("an estimate from the wallet's own coins does not wait", async () => {
    const { pending } = onlyPending(0, true);
    expect((await cmd.draftEstimate(await picked(2_000_000, pending.outpoint))).waitsForIncoming).toBe(false);
  });

  it("with the setting off spends confirmed coins only and coin control still picks the unconfirmed one", async () => {
    const { pending } = onlyPending(5_000_000);
    await cmd.setSpendUnconfirmedChange(false);
    expect(await max()).toBe(5_000_000);
    const refusal = await cmd.draftEstimate(await draftFor(pay(10_000_000))).catch((e: cmd.AppError) => e);
    expect(refusal).toMatchObject({ code: "send.amount_exceeds_balance", data: { kind: "duffs", available: 5_000_000 } });
    expect(await cmd.maxSpendable(W, { kind: "outpoints", outpoints: [pending.outpoint] }, { kind: "perKb", duffsPerKb: 1000 })).toBe(pending.amount);
  });

  it("never spends a locked, reserved or excluded unconfirmed coin", async () => {
    const { pending } = onlyPending();
    for (const hold of [{ userLocked: true }, { reserved: true }, { excluded: "pendingUnproven" as const }, { pendingUnproven: true }]) {
      const saved = { ...pending };
      Object.assign(pending, hold);
      expect(await max()).toBe(0);
      Object.assign(pending, saved);
    }
    expect(await max()).toBe(pending.amount);
  });
});

describe("fixture send engine", () => {
  it("estimates with the largest coin first and a 100 000 duffs/kB fee", async () => {
    const est = await cmd.draftEstimate(await draftFor(pay(50_000_000)));
    // One input, the payment and change: 10 + 148 + 2 × 34 = 226 bytes.
    expect(est).toEqual({ fee: 22_600, sizeBytes: 226, inputCount: 1, change: 2_000_000_000 - 50_000_000 - 22_600, totalSent: 50_000_000, leftOver: 0, earlier: [], waitsForIncoming: false, spendsFullyMixed: false });
    const sub = await cmd.draftEstimate(await draftFor(pay(50_000_000, { subtractFeeFromAmount: true })));
    expect(sub.totalSent).toBe(50_000_000 - 22_600);
  });

  it("refuses as dw-engine does", async () => {
    const refusal = async (r: Recipient) => (await cmd.draftEstimate(await draftFor(r)).catch((e: cmd.AppError) => e)) as cmd.AppError;
    expect((await refusal(pay(100))).code).toBe("send.dust_amount");
    expect((await refusal({ ...pay(1000), address: "Xnot-base58" })).code).toBe("send.invalid_address");
    expect((await refusal({ ...pay(1000), address: "tdash1kqqqqqqqqqqqq" })).code).toBe("send.platform_address");
    // The confirmed coins: the payment still confirming was someone else's, which only coin control spends.
    expect(await refusal(pay(5_000_000_000))).toMatchObject({ code: "send.amount_exceeds_balance", data: { kind: "duffs", available: 3_019_698_287 } });
    expect(await refusal(pay(3_019_698_287))).toMatchObject({ code: "send.amount_with_fee_exceeds_balance", data: { kind: "fee" } });
    const mixed = await draftFor(pay(1000));
    await cmd.draftSetSource(mixed, { kind: "fullyMixedOnly" });
    expect(await cmd.draftEstimate(mixed).catch((e) => e)).toMatchObject({ code: "send.insufficient_mixed_funds", data: { kind: "duffs", available: 0 } });
    expect(await cmd.draftEstimate(99).catch((e) => e)).toMatchObject({ code: "app.unknown_handle" });
  });

  it("pays a fully mixed spend's rest as fee, and a dust rest pays a subtracted fee first (MX-FEE)", async () => {
    const main = fixture.world.wallets[0];
    const coin = main.coins[0];
    main.coins.push(...[1, 2].map((vout) => ({ ...coin, outpoint: { ...coin.outpoint, vout: 90 + vout }, amount: 10_000_100, coinjoinRounds: 4 })));
    const mixed = async (r: Recipient) => {
      const d = await draftFor(r);
      await cmd.draftSetSource(d, { kind: "fullyMixedOnly" });
      return cmd.draftEstimate(d).catch((e: cmd.AppError) => e);
    };
    expect(await mixed(pay(10_000_000))).toMatchObject({ code: "send.absurd_fee", data: { kind: "fee", fee: 10_000_200 } });
    expect(await mixed(pay(10_000_000, { subtractFeeFromAmount: true }))).toEqual({ fee: 19_200, sizeBytes: 192, inputCount: 1, change: null, totalSent: 9_980_900, leftOver: 0, earlier: [], waitsForIncoming: false, spendsFullyMixed: true });
    // A rest that covers the fee pays it: the payee is charged nothing and no change is priced (#464).
    expect(await mixed(pay(9_000_000, { subtractFeeFromAmount: true }))).toEqual({ fee: 1_000_100, sizeBytes: 192, inputCount: 1, change: null, totalSent: 9_000_000, leftOver: 980_900, earlier: [], waitsForIncoming: false, spendsFullyMixed: true });
  });

  it("names a fully mixed spend's left-over, which its fee already holds (U-06b)", async () => {
    const main = fixture.world.wallets[0];
    const coin = main.coins[0];
    main.coins.push(...[1, 2, 3].map((vout) => ({ ...coin, outpoint: { ...coin.outpoint, vout: 90 + vout }, amount: 10_000_100, coinjoinRounds: 4 })));
    const d = await draftFor(pay(25_000_000));
    await cmd.draftSetSource(d, { kind: "fullyMixedOnly" });
    const est = await cmd.draftEstimate(d);
    // Three inputs and one output: 488 bytes at 100 duffs a byte; the rest is fee.
    expect(est).toMatchObject({ inputCount: 3, change: null, sizeBytes: 488, leftOver: 30_000_300 - 25_000_000 - 48_800 });
    expect(est.fee).toBe(48_800 + est.leftOver);
  });

  it("lists only a send account's coins for Selected coins, as the engine does (coins.rs:626-630, send/mod.rs:875-881)", async () => {
    const main = fixture.world.wallets[0];
    const coin = main.coins[0];
    const mixed = { ...coin, outpoint: { ...coin.outpoint, vout: 95 }, amount: 10_000_100, coinjoinDenominated: true, coinjoinRounds: 4 };
    main.coins.push(mixed);
    const fee = { kind: "recommended", targetBlocks: 6 } as const;
    expect(await cmd.maxSpendable(W, { kind: "outpoints", outpoints: [coin.outpoint] }, fee)).toBe(coin.amount);
    expect(await cmd.maxSpendable(W, { kind: "outpoints", outpoints: [mixed.outpoint] }, fee).catch((e) => e)).toMatchObject({
      code: "send.outpoint_unavailable",
      data: { kind: "outpoint", txid: mixed.outpoint.txid, vout: 95 },
    });
  });

  it("says of chosen coins what the payment then does with them: short, without change, with change", async () => {
    const coin = fixture.world.wallets[0].coins.find((u) => u.amount === 19_698_287)!;
    const script = "8f4crgYfsFrfFZzRsDBwfrfavQKu58svt9";
    const said = async (left: number, subtractFee = false, address = pay(1).address, change: string | null = null) => {
      const amount = coin.amount - left;
      const to = { ...pay(amount), address, subtractFeeFromAmount: subtractFee };
      const s = await cmd.coinSelectionSummary(W, [coin.outpoint], true, [{ address, amount, subtractFee }], change, { kind: "recommended", targetBlocks: 6 }, false);
      const d = await draftFor(to);
      await cmd.draftSetSource(d, { kind: "outpoints", outpoints: [coin.outpoint] });
      if (change) await cmd.draftSetChange(d, { kind: "address", address: change });
      const paid = await cmd.draftEstimate(d).then((e) => ({ fee: e.fee, change: e.change ?? 0 }), () => null);
      return { short: s.insufficientFunds, refusal: s.refusal, said: { fee: s.fee, change: s.change }, paid };
    };
    const before = await cmd.coinSelectionSummary(W, [coin.outpoint], true, [], null, { kind: "recommended", targetBlocks: 6 }, false);
    expect(before).toMatchObject({ bytes: 226, fee: 22_600, afterFee: coin.amount - 22_600, change: 0, changeToFee: false, insufficientFunds: false });
    expect(await said(19_199)).toEqual({ short: true, refusal: null, said: { fee: 19_200, change: 0 }, paid: null });
    for (const left of [19_200, 20_000, 22_600, 23_146, 1_000_000]) {
      const { short, said: s, paid } = await said(left);
      expect(short, `${left} left`).toBe(false);
      expect(s, `${left} left`).toEqual(paid);
    }
    for (const left of [0, 546, 547, 19_199, 19_200, 1_000_000]) {
      const { short, said: s, paid } = await said(left, true);
      expect(short, `${left} left, the recipient pays the fee`).toBe(false);
      expect(s, `${left} left, the recipient pays the fee`).toEqual(paid);
    }
    // A script address makes an output two bytes smaller, as recipient and for the change.
    expect(await said(0, true, script)).toMatchObject({ said: { fee: 19_000, change: 0 }, paid: { fee: 19_000, change: 0 } });
    expect(await said(1_000_000, false, script, script)).toMatchObject({ said: { fee: 22_200, change: 977_800 }, paid: { fee: 22_200, change: 977_800 } });
    // Refused for another reason than too little Dash.
    expect(await said(coin.amount - 23_145, true)).toEqual({ short: false, refusal: "tooSmallAfterFee", said: { fee: 19_200, change: 0 }, paid: null });
    expect((await said(coin.amount - 23_146, true)).refusal).toBeNull();
    // The least a script address can get is 540 duffs, not 546: as recipient and for the change.
    expect(await said(coin.amount - 22_939, true, script)).toMatchObject({ refusal: "tooSmallAfterFee", paid: null });
    expect(await said(coin.amount - 22_940, true, script)).toMatchObject({ refusal: null, said: { fee: 22_400 }, paid: { fee: 22_400 } });
    expect(await said(22_940, false, undefined, script)).toMatchObject({ said: { fee: 22_940, change: 0 }, paid: { fee: 22_940, change: 0 } });
    expect(await said(22_941, false, undefined, script)).toMatchObject({ said: { fee: 22_400, change: 541 }, paid: { fee: 22_400, change: 541 } });
    expect(await said(23_146)).toMatchObject({ said: { fee: 23_146, change: 0 }, paid: { fee: 23_146, change: 0 } });
    expect(await said(23_147)).toMatchObject({ said: { fee: 22_600, change: 547 }, paid: { fee: 22_600, change: 547 } });
  });

  it("refuses more than 500 chosen coins, in the coin list and for the payment", async () => {
    const main = fixture.world.wallets[0];
    const { outpoint } = main.coins[0];
    main.coins = Array.from({ length: 501 }, (_, vout) => ({ ...main.coins[0], outpoint: { ...outpoint, vout }, amount: 1_000_000 }));
    const fee = { kind: "recommended", targetBlocks: 6 } as const;
    const of = async (count: number, amount: number) => {
      const outpoints = main.coins.slice(0, count).map((c) => c.outpoint);
      const s = await cmd.coinSelectionSummary(W, outpoints, true, [{ address: pay(1).address, amount, subtractFee: false }], null, fee, false);
      const d = await draftFor(pay(amount));
      await cmd.draftSetSource(d, { kind: "outpoints", outpoints });
      return [s.refusal, s.insufficientFunds, await cmd.draftEstimate(d).then((e) => e.inputCount, (e) => e.code)];
    };
    expect(await of(500, 100_000_000)).toEqual([null, false, 500]);
    expect(await of(501, 100_000_000)).toEqual(["txTooLarge", false, "send.tx_too_large"]);
    expect(await of(501, 600_000_000)).toEqual([null, true, "send.amount_exceeds_balance"]);
  });

  it("leaves a coin locked after it was chosen out of a payment's summary, its amount entered or not, and counts it in Tools", async () => {
    const main = fixture.world.wallets[0];
    const [a, b] = main.coins.filter((u) => u.spendable && !u.coinjoinDenominated);
    const outpoints = [a.outpoint, b.outpoint];
    const fee = { kind: "recommended", targetBlocks: 6 } as const;
    const of = (recipients: Parameters<typeof cmd.coinSelectionSummary>[3], payment = true, coins = outpoints) => cmd.coinSelectionSummary(W, coins, payment, recipients, null, fee, false);
    const to = [{ address: pay(1).address, amount: 100_000, subtractFee: false }];
    expect(await of(to)).toMatchObject({ quantity: 2, unavailable: [] });
    await cmd.lockOutpoints(W, [b.outpoint]);
    expect(await of(to)).toMatchObject({ quantity: 1, amount: a.amount, unavailable: [b.outpoint] });
    expect(await of([])).toMatchObject({ quantity: 1, amount: a.amount, unavailable: [b.outpoint] });
    expect(await of([], false)).toMatchObject({ quantity: 2, unavailable: [] });
    // Without a coin to pay with there is no transaction, so no size and no fee.
    const nothing = { quantity: 0, amount: 0, bytes: 0, fee: 0, afterFee: 0, change: 0, changeToFee: false, refusal: null, feeTolerancePerInput: 0, unavailable: [b.outpoint] };
    expect(await of([], true, [b.outpoint])).toEqual({ ...nothing, insufficientFunds: false });
    expect(await of(to, true, [b.outpoint])).toEqual({ ...nothing, insufficientFunds: true });
    await cmd.unlockOutpoints(W, [b.outpoint]);
    expect(await of(to)).toMatchObject({ quantity: 2, unavailable: [] });
    await cmd.lockOutpoints(W, [b.outpoint]);
    const d = await draftFor(pay(100_000));
    await cmd.draftSetSource(d, { kind: "outpoints", outpoints });
    await expect(cmd.draftEstimate(d)).rejects.toMatchObject({ code: "send.outpoint_unavailable" });
  });

  it("takes a coin another wallet of the install sent when it is chosen", async () => {
    const main = fixture.world.wallets[0];
    const other = { ...structuredClone(main), summary: { ...main.summary, walletId: "ab".repeat(32) }, coins: [] as typeof main.coins };
    fixture.world.wallets.push(other);
    const address = receiveAddress(other, other.receive.firstUnused, null).address;
    const { d, p } = await prepared({ ...pay(100_000), address });
    await cmd.draftBroadcast(d, p.handle);
    const [coin] = other.coins;
    const s = await cmd.coinSelectionSummary(other.summary.walletId, [coin.outpoint], true, [], null, { kind: "recommended", targetBlocks: 6 }, false);
    expect(s).toMatchObject({ quantity: 1, amount: 100_000, unavailable: [] });
  });

  it("requires a passphrase for a spend grant while every payment needs authentication", async () => {
    await expect(cmd.authorize({ kind: "spend", maxDuffs: 1 }, W, { kind: "unencrypted" })).rejects.toMatchObject({ code: "vault.credential_required" });
    await expect(cmd.authorize({ kind: "platformOp", maxDuffs: 1, maxCredits: "1" }, W, { kind: "unencrypted" })).rejects.toMatchObject({
      code: "vault.credential_required",
    });
    fixture.world.paymentAuth = false;
    await expect(cmd.authorize({ kind: "spend", maxDuffs: 1 }, W, { kind: "unencrypted" })).resolves.toMatchObject({ walletId: W });
    await expect(cmd.authorize({ kind: "spend", maxDuffs: 50_000_001 }, W, { kind: "unencrypted" })).rejects.toMatchObject({
      code: "vault.credential_required",
    });
    await expect(cmd.authorize({ kind: "revealSecret" }, W, { kind: "unencrypted" })).rejects.toMatchObject({ code: "vault.credential_required" });
    fixture.world.signingUntil = null;
    await expect(cmd.authorize({ kind: "spend", maxDuffs: 1 }, W, { kind: "unencrypted" })).rejects.toMatchObject({ code: "vault.credential_required" });
    fixture.world.signingUntil = Date.now() + 60_000;
    fixture.world.paymentAuth = true;
    // A locked vault answers that it is locked (`check_payment_auth` skips it).
    fixture.world.paymentAuth = true;
    fixture.world.lock = { ...fixture.world.lock, state: "locked" };
    await expect(cmd.authorize({ kind: "spend", maxDuffs: 1 }, W, { kind: "unencrypted" })).rejects.toMatchObject({ code: "vault.locked" });
  });

  it("keeps votes and masternode operations out of the signing window, and a 0 limit admits nothing", async () => {
    fixture.world.paymentAuth = false;
    for (const purpose of [{ kind: "governance" }, { kind: "masternodeOp", maxDuffs: 1_000 }] as const) {
      await expect(cmd.authorize(purpose, W, { kind: "unencrypted" })).rejects.toMatchObject({ code: "vault.credential_required" });
      await expect(cmd.authorize(purpose, W, PASS)).resolves.toMatchObject({ walletId: W });
    }
    await expect(cmd.authorize({ kind: "spend", maxDuffs: 0 }, W, { kind: "unencrypted" })).resolves.toMatchObject({ walletId: W });
    fixture.world.spendLimitDuffs = 0;
    for (const purpose of [
      { kind: "spend", maxDuffs: 0 },
      { kind: "platformOp", maxDuffs: 0, maxCredits: "0" },
    ] as const)
      await expect(cmd.authorize(purpose, W, { kind: "unencrypted" })).rejects.toMatchObject({ code: "vault.credential_required" });
  });

  it("signs only within the spend grant, once", async () => {
    const d = await draftFor(pay(50_000_000));
    const small = await cmd.authorize({ kind: "payment", maxDuffs: 50_000_000, to: { kind: "draft", draft: d, receivedDuffs: 50_000_000 } }, W, PASS);
    expect(await cmd.draftPrepare(d, small.id).catch((e) => e)).toMatchObject({
      code: "send.grant_exceeded",
      data: { kind: "spendCap", maxDuffs: 50_000_000, outflow: 50_022_600 },
    });
    // The grant was spent by the refused call.
    expect(await cmd.draftPrepare(d, small.id).catch((e) => e)).toMatchObject({ code: "send.grant_invalid" });
  });

  it("the change of a mixed coin on an ordinary account is an ordinary coin, and pays again", async () => {
    const w = fixture.world.wallets[0];
    const coin = w.coins.find((u) => u.confirmations > 0 && u.spendable && u.amount > 100_000_000)!;
    Object.assign(coin, { coinjoinDenominated: true, coinjoinRounds: 4 });
    fixture.world.coinjoin.restoredOutpoints = [`${coin.outpoint.txid}:${coin.outpoint.vout}`];
    const send = async (from: OutPoint, amount: number) => {
      const d = await draftFor(pay(amount));
      await cmd.draftSetSource(d, { kind: "outpoints", outpoints: [from] });
      const est = await cmd.draftEstimate(d);
      const grant = await cmd.authorize({ kind: "payment", maxDuffs: est.totalSent + est.fee, to: { kind: "draft", draft: d, receivedDuffs: est.totalSent } }, W, PASS);
      return (await cmd.draftBroadcast(d, (await cmd.draftPrepare(d, grant.id)).handle)).txid;
    };
    const txid = await send(coin.outpoint, 50_000_000);
    const listed = await cmd.utxos(W, { includeLocked: true, fullyMixedOnly: false, minConfirmations: null });
    const change = listed.find((u) => u.outpoint.txid === txid)!;
    expect(change).toMatchObject({ isChange: true, coinjoinDenominated: false, coinjoinRounds: null });
    await expect(send(change.outpoint, 1_000_000)).resolves.toBeTruthy();
  });

  it("reserves the inputs, broadcasts, adds the row and moves the balance", async () => {
    const seen: AppEvent[] = [];
    await listen<AppEvent>(cmd.ENGINE_EVENT, (e) => seen.push(e.payload));
    const { d, p } = await prepared(pay(50_000_000, { label: "Alice" }));
    expect(p.summary).toMatchObject({ totalSent: 50_000_000, totalDebit: 50_022_600, fee: 22_600 });
    expect(p.summary.outputs.map((o) => o.isChange)).toEqual([false, true]);
    expect((await cmd.utxos(W, { includeLocked: true, fullyMixedOnly: false, minConfirmations: null })).filter((u) => u.reserved)).toHaveLength(1);
    const { txid } = await cmd.draftBroadcast(d, p.handle);
    expect(txid).toBe(p.summary.txid);
    const page = await cmd.historyPage(W, { categories: [], text: null, sort: "newestFirst", cursor: null, limit: 1 });
    expect(page.rows[0]).toMatchObject({ txid, amount: -50_022_600, fee: 22_600, label: "Alice", category: "sent" });
    expect((await cmd.balance(W))?.confirmed).toBe(3_019_698_287 - 50_022_600);
    expect(seen.map((e) => e.kind)).toEqual(["balances", "historyChanged"]);
    // The handle is dropped once the network accepted it.
    expect(await cmd.draftBroadcast(d, p.handle).catch((e) => e)).toMatchObject({ code: "app.unknown_handle" });
  });

  it("drops the handle and frees the inputs after a first rejection", async () => {
    fixture.world.send.broadcast = "rejected";
    const { d, p } = await prepared(pay(1_000_000));
    await expect(cmd.draftBroadcast(d, p.handle)).rejects.toMatchObject({ code: "send.broadcast_rejected", data: { kind: "reason" } });
    await expect(cmd.draftBroadcast(d, p.handle)).rejects.toMatchObject({ code: "app.unknown_handle" });
    expect((await cmd.utxos(W, { includeLocked: true, fullyMixedOnly: false, minConfirmations: null })).some((u) => u.reserved)).toBe(false);
  });

  it("never releases a transaction once its outcome was unknown", async () => {
    const reserved = async () => (await cmd.utxos(W, { includeLocked: true, fullyMixedOnly: false, minConfirmations: null })).filter((u) => u.reserved);
    fixture.world.send.broadcast = "unknown";
    const { d, p } = await prepared(pay(1_000_000));
    await expect(cmd.draftBroadcast(d, p.handle)).rejects.toMatchObject({ code: "send.broadcast_unknown" });
    // The wallet recorded it, as the engine does for a transaction it handed over.
    const [row] = (await cmd.historyPage(W, { categories: [], text: null, sort: "newestFirst", cursor: null, limit: 1 })).rows;
    expect(row).toMatchObject({ txid: p.summary.txid, amount: -p.summary.totalDebit });
    // A retry that fails stays unknown; the handle stays, abandon is refused.
    fixture.world.send.broadcast = "noPeers";
    await expect(cmd.draftBroadcast(d, p.handle)).rejects.toMatchObject({ code: "send.broadcast_unknown" });
    await expect(cmd.draftAbandon(d, p.handle)).rejects.toMatchObject({ code: "send.prepared_tx_spent" });
    // A retry that lands is sent once: no second row, no second debit.
    fixture.world.send.broadcast = "ok";
    await expect(cmd.draftBroadcast(d, p.handle)).resolves.toEqual({ txid: p.summary.txid });
    expect((await cmd.balance(W))?.confirmed).toBe(3_019_698_287 - p.summary.totalDebit);
    expect((await cmd.historyPage(W, { categories: [], text: null, sort: "newestFirst", cursor: null, limit: 2 })).rows[1].txid).not.toBe(p.summary.txid);
    expect(await reserved()).toEqual([]);
  });

  it("keeps an unknown transaction's coins when its draft closes", async () => {
    fixture.world.send.broadcast = "unknown";
    const { d, p } = await prepared(pay(1_000_000));
    await expect(cmd.draftBroadcast(d, p.handle)).rejects.toMatchObject({ code: "send.broadcast_unknown" });
    const before = (await cmd.balance(W))?.confirmed;
    await cmd.closeDraft(d);
    await expect(cmd.draftBroadcast(d, p.handle)).rejects.toMatchObject({ code: "app.unknown_handle" });
    // Spent by the recorded transaction, not given back.
    expect((await cmd.balance(W))?.confirmed).toBe(before);
    const coins = await cmd.utxos(W, { includeLocked: true, fullyMixedOnly: false, minConfirmations: null });
    expect(coins.some((u) => p.summary.inputs.some((i) => i.outpoint.txid === u.outpoint.txid && i.outpoint.vout === u.outpoint.vout))).toBe(false);
  });

  it("signs only the payment its grant names, and none for a grant that names none", async () => {
    const d = await draftFor(pay(50_000_000));
    const approve = async () => (await cmd.authorize({ kind: "payment", maxDuffs: 60_000_000, to: { kind: "draft", draft: d, receivedDuffs: 50_000_000 } }, W, PASS)).id;
    const spend = (await cmd.authorize({ kind: "spend", maxDuffs: 60_000_000 }, W, PASS)).id;
    expect(await cmd.draftPrepare(d, spend).catch((e) => e)).toMatchObject({ code: "send.grant_invalid" });
    const grant = await approve();
    for (const change of [() => cmd.draftSetRecipients(d, [pay(50_000_001)], null, []), () => cmd.draftSetChange(d, { kind: "address", address: "yMpwVCKWHgSfCBbpB5fmhn7m2AFS2sMgtp" })]) {
      await change();
      expect(await cmd.draftPrepare(d, grant).catch((e) => e)).toMatchObject({ code: "send.grant_invalid" });
      await cmd.draftSetRecipients(d, [pay(50_000_000)], null, []);
      await cmd.draftSetChange(d, { kind: "auto" });
    }
    await cmd.draftSetFee(d, { kind: "perKb", duffsPerKb: 2000 });
    expect((await cmd.draftPrepare(d, grant)).summary.totalSent).toBe(50_000_000);
  });

  it("#2870 signs a payment less its fee only for what its review said the payee gets", async () => {
    const d = await draftFor(pay(50_000_000, { subtractFeeFromAmount: true }));
    const { totalSent, fee } = await cmd.draftEstimate(d);
    const ask = (receivedDuffs: number) => cmd.authorize({ kind: "payment", maxDuffs: totalSent + fee, to: { kind: "draft", draft: d, receivedDuffs } }, W, PASS);
    const grant = await ask(totalSent);
    await cmd.draftSetFee(d, { kind: "perKb", duffsPerKb: 2000 });
    expect(await cmd.draftPrepare(d, grant.id).catch((e) => e)).toMatchObject({ code: "send.grant_invalid" });
    expect(await ask(totalSent).catch((e) => e)).toMatchObject({ code: "send.grant_invalid" });
    await cmd.draftSetFee(d, { kind: "recommended", targetBlocks: 6 });
    expect((await cmd.draftPrepare(d, grant.id)).summary.totalSent).toBe(totalSent);
  });

  it("counts change to a foreign address against the grant (U-03 D21)", async () => {
    const d = await draftFor(pay(50_000_000));
    await cmd.draftSetChange(d, { kind: "address", address: "yMpwVCKWHgSfCBbpB5fmhn7m2AFS2sMgtp" });
    const est = await cmd.draftEstimate(d);
    const short = await cmd.authorize({ kind: "payment", maxDuffs: est.totalSent + est.fee, to: { kind: "draft", draft: d, receivedDuffs: est.totalSent } }, W, PASS);
    expect(await cmd.draftPrepare(d, short.id).catch((e) => e)).toMatchObject({ code: "send.grant_exceeded" });
    const full = await cmd.authorize({ kind: "payment", maxDuffs: est.totalSent + est.fee + (est.change ?? 0), to: { kind: "draft", draft: d, receivedDuffs: est.totalSent } }, W, PASS);
    const p = await cmd.draftPrepare(d, full.id);
    expect(p.summary).toMatchObject({ totalDebit: est.totalSent + est.fee + (est.change ?? 0), externalSent: est.totalSent + (est.change ?? 0) });
    expect(p.summary.outputs[1]).toMatchObject({ isChange: true, isMine: false });
  });

  it("abandons its own unconfirmed send and gives the coins back", async () => {
    const { d, p } = await prepared(pay(1_000_000));
    const { txid } = await cmd.draftBroadcast(d, p.handle);
    expect(await cmd.txDetailExtras(W, txid)).toMatchObject({ canAbandon: true, canResend: true, abandoned: false });
    await cmd.resendTransaction(W, txid);
    expect((await cmd.txDetailExtras(W, txid)).lastAnnouncedAt).not.toBeNull();
    await cmd.abandonTransaction(W, txid);
    expect(await cmd.txDetailExtras(W, txid)).toMatchObject({ canAbandon: false, abandoned: true });
    expect((await cmd.balance(W))?.confirmed).toBe(3_019_698_287);
    await expect(cmd.abandonTransaction(W, txid)).rejects.toMatchObject({ code: "tx_action_refused", data: { kind: "txAction", refusal: "alreadyAbandoned" } });
  });

  it("refuses Abandon on an asset unlock a block may still mine, and offers it past its window, as the engine does", async () => {
    const txid = "a5".repeat(32);
    const w = fixture.world.wallets[0];
    w.rows.unshift({ ...w.rows.find((r) => r.status.kind === "unconfirmed")!, txid, txType: "platformTransfer", category: "platform", amount: 349_999_810, label: "Unshield" });
    expect(await cmd.txDetailExtras(W, txid)).toMatchObject({ canAbandon: false, canResend: false });
    await expect(cmd.abandonTransaction(W, txid)).rejects.toMatchObject({ data: { kind: "txAction", refusal: "inMempool" } });
    fixture.world.send.unlocksExpired = [txid];
    expect(await cmd.txDetailExtras(W, txid)).toMatchObject({ canAbandon: true });
    await cmd.abandonTransaction(W, txid);
    expect(await cmd.txDetailExtras(W, txid)).toMatchObject({ abandoned: true });
  });

  it("reports an unknown debit for a payment seen only by its change, a known nothing for an incoming one", async () => {
    clearMocks();
    const scenario = installFixture({ scenario: "abandon-debit-unknown" });
    const incoming = scenario.world.wallets[0].rows.find((r) => r.category === "received" && r.status.kind === "unconfirmed" && r.txid !== "d0".repeat(32))!;
    expect((await cmd.txDetailExtras(W, "d0".repeat(32))).totalDebit).toBeNull();
    expect((await cmd.txDetailExtras(W, incoming.txid)).totalDebit).toBe(0);
  });

  it("refuses with the engine's message, and offers Abandon a restart and a rescan clear", async () => {
    const gone = fixture.world.wallets[0].rows.find((r) => r.status.kind === "abandoned")!;
    await expect(cmd.abandonTransaction(W, gone.txid)).rejects.toMatchObject({
      message: "transaction action refused: AlreadyAbandoned",
      data: { kind: "txAction", refusal: "alreadyAbandoned" },
    });
    clearMocks();
    installFixture({ scenario: "abandon-rescan-first" });
    const txid = "5e".repeat(32);
    expect(await cmd.txDetailExtras(W, txid)).toMatchObject({ canAbandon: true, canResend: false, abandoned: false });
    await expect(cmd.abandonTransaction(W, txid)).rejects.toMatchObject({
      code: "tx_action_refused",
      message: "[fixture engine] Restart DashPay Desktop, run Rescan from the wallet's birth, then try Abandon again.",
      data: { kind: "txAction", refusal: "rescanFirst" },
    });
    clearMocks();
    installFixture({ scenario: "abandon-catching-up" });
    const catching = "5b".repeat(32);
    expect(await cmd.txDetailExtras(W, catching)).toMatchObject({ canAbandon: true, abandoned: false });
    await expect(cmd.abandonTransaction(W, catching)).rejects.toMatchObject({ code: "rescan_in_progress" });
    await expect(cmd.dropUnconfirmed(null)).rejects.toMatchObject({ code: "rescan_in_progress" });
    clearMocks();
    installFixture({ scenario: "abandon-settled-child-hidden" });
    expect(await cmd.txDetailExtras(W, "5d".repeat(32))).toMatchObject({ canAbandon: false, abandoned: false });
    clearMocks();
    installFixture({ scenario: "abandon-settled-child" });
    const held = "5c".repeat(32);
    expect(await cmd.txDetailExtras(W, held)).toMatchObject({ canAbandon: true, abandoned: false });
    await expect(cmd.abandonTransaction(W, held)).rejects.toMatchObject({
      code: "tx_action_refused",
      message: "transaction action refused: SettledDescendant",
      data: { kind: "txAction", refusal: "settledDescendant" },
    });
    clearMocks();
    installFixture({ scenario: "abandon-platform-funding-hidden" });
    const funding = "57".repeat(32);
    expect(await cmd.txDetailExtras(W, funding)).toMatchObject({ canAbandon: false, canResend: true, abandoned: false });
    await expect(cmd.abandonTransaction(W, funding)).rejects.toMatchObject({ data: { kind: "txAction", refusal: "platformFunding" } });
    clearMocks();
    installFixture({ scenario: "abandon-platform-funding" });
    const stale = "58".repeat(32);
    expect(await cmd.txDetailExtras(W, stale)).toMatchObject({ canAbandon: true, abandoned: false });
    await expect(cmd.abandonTransaction(W, stale)).rejects.toMatchObject({
      code: "tx_action_refused",
      data: { kind: "txAction", refusal: "platformFunding" },
    });
    clearMocks();
    installFixture({ scenario: "abandon-record-unreadable-two-wallets" });
    const unread = "5f".repeat(32);
    expect(await cmd.txDetailExtras(W, unread)).toMatchObject({ canAbandon: true, abandoned: false });
    await expect(cmd.abandonTransaction(W, unread)).rejects.toMatchObject({
      code: "tx_action_refused",
      data: { kind: "txAction", refusal: "recordUnreadable" },
    });
    await expect(cmd.dropUnconfirmed(null)).rejects.toMatchObject({ data: { kind: "txAction", refusal: "recordUnreadable" } });
  });

  it("abandons an unconfirmed incoming payment but never resends it", async () => {
    const [row] = (await cmd.historyPage(W, { categories: [], text: null, sort: "newestFirst", cursor: null, limit: 1 })).rows;
    expect(row).toMatchObject({ category: "received", status: { kind: "unconfirmed", instantLocked: false } });
    expect(await cmd.txDetailExtras(W, row.txid)).toMatchObject({ canAbandon: true, canResend: false, totalDebit: 0 });
    await expect(cmd.resendTransaction(W, row.txid)).rejects.toMatchObject({ code: "tx_action_refused", data: { kind: "txAction", refusal: "notSentByWallet" } });
    const before = (await cmd.balance(W))!;
    const coinsOf = async () => (await cmd.utxos(W, { includeLocked: true, fullyMixedOnly: false, minConfirmations: null })).filter((u) => u.outpoint.txid === row.txid);
    expect(await coinsOf()).toHaveLength(1);
    await cmd.abandonTransaction(W, row.txid);
    expect(await cmd.txDetailExtras(W, row.txid)).toMatchObject({ canAbandon: false, canResend: false, abandoned: true });
    expect(await cmd.balance(W)).toMatchObject({ confirmed: before.confirmed, unconfirmed: before.unconfirmed - row.amount, total: before.total - row.amount });
    expect(await coinsOf()).toEqual([]);
  });

  it("labels a transaction", async () => {
    const [row] = (await cmd.historyPage(W, { categories: [], text: null, sort: "newestFirst", cursor: null, limit: 1 })).rows;
    await cmd.setTxLabel(W, row.txid, "  Lunch ");
    expect((await cmd.txDetail(W, row.txid)).label).toBe("Lunch");
  });

  it("issues receive addresses and keeps requests", async () => {
    const current = await cmd.currentReceiveAddress(W);
    expect(await cmd.currentReceiveAddress(W)).toEqual(current);
    const next = await cmd.nextReceiveAddress(W, null);
    expect(next.address).not.toBe(current.address);
    const r = await cmd.createReceiveRequest(W, 25_000_000, "Rent", null, null, "dash");
    expect(r.uri).toBe(`dash:${r.address}?amount=0.25&label=Rent`);
    expect(await cmd.receiveRequests(W)).toEqual([r]);
    await cmd.deleteReceiveRequest(W, r.id);
    expect(await cmd.receiveRequests(W)).toEqual([]);
    await expect(cmd.deleteReceiveRequest(W, r.id)).rejects.toMatchObject({ code: "request_not_found" });
  });
});

describe("fixture text helpers", () => {
  it("classifies the fixture's address shapes", () => {
    expect(classifyAddress("testnet", PAYEE)).toEqual({ kind: "core", scriptHash: false });
    // Bech32m at the network's HRP: shielded (type byte 0x10, `z`) apart from Platform (`k`, `s`).
    expect(classifyAddress("testnet", "tdash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h")).toEqual({ kind: "platform" });
    expect(classifyAddress("testnet", "tdash1sq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h")).toEqual({ kind: "platform" });
    expect(classifyAddress("testnet", "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2")).toEqual({ kind: "shielded" });
    expect(classifyAddress("mainnet", "dash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h")).toEqual({ kind: "platform" });
    expect(classifyAddress("mainnet", "tdash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h")).toMatchObject({ kind: "invalid" });
    expect(classifyAddress("mainnet", PAYEE)).toMatchObject({ kind: "invalid", problem: { kind: "invalidBase58Prefix" } });
    expect(classifyAddress("testnet", "y123")).toMatchObject({ kind: "invalid", problem: { kind: "invalidBase58Length" } });
    expect(classifyAddress("testnet", "hello world")).toMatchObject({ kind: "invalid", problem: { kind: "notBech32mOrBase58" } });
  });

  it("parses amounts as BitcoinUnits::parse", () => {
    expect(parseAmount("0.25", "dash")).toBe(25_000_000);
    expect(parseAmount("1 000.5", "dash")).toBe(100_050_000_000);
    expect(parseAmount(".5", "dash")).toBe(50_000_000);
    expect(parseAmount("0.123456789", "dash")).toBeNull();
    expect(parseAmount("-1", "dash")).toBe(-100_000_000);
    expect(parseAmount("+1", "dash")).toBe(100_000_000);
    expect(parseAmount("-", "dash")).toBe(0);
    expect(parseAmount("1.2.3", "dash")).toBeNull();
    expect(parseAmount("", "dash")).toBeNull();
  });

  it("writes dash: URIs and refuses a QR code over 255 characters", () => {
    expect(paymentUri(PAYEE, null, "A B", "x&y")).toBe(`dash:${PAYEE}?label=A%20B&message=x%26y`);
    // dw-uri's format_request_uri: `user=` last, percent-encoded as QUrl does (DP3-03).
    expect(paymentUri(PAYEE, null, "A B", null, "alice")).toBe(`dash:${PAYEE}?label=A%20B&user=alice`);
    expect(paymentUri(PAYEE, null, null, null, "a(b)!")).toBe(`dash:${PAYEE}?user=a%28b%29%21`);
    expect(paymentUri(PAYEE, null, null, null, "")).toBe(`dash:${PAYEE}`);
    // As the engine (qurl::to_percent_encoding): only alphanumerics and `-._~` stay.
    expect(paymentUri(PAYEE, null, "Rent (May)!", null)).toBe(`dash:${PAYEE}?label=Rent%20%28May%29%21`);
    const qr = qrMatrix(paymentUri(PAYEE, 100_000_000, null, null));
    expect(qr.modules).toHaveLength(qr.size * qr.size);
    expect(() => qrMatrix("x".repeat(256))).toThrow();
  });
});

describe("bip70_open link reading", () => {
  it("opens no request for another req- key or a link the readings could split", async () => {
    const r = "https://shop.example/pr";
    for (const uri of [
      `dash:${PAYEE}?amount=0.5&req-foo=1&r=${r}`,
      `dash:${PAYEE}&?req-foo=1&amount=0.5&r=${r}`,
      `dash:${PAYEE}&x=1?req-foo=1&amount=0.5&r=${r}`,
      `dash:${PAYEE}?amount=0.5&%72eq-foo%FF=1&r=${r}`,
      `dash:${PAYEE}?amount=0.5&r=${r}#&req-foo=1`,
    ]) {
      expect(await cmd.bip70Open(uri), uri).toEqual({ kind: "failed", reason: { kind: "invalidLink" }, fallback: null });
    }
    const known = await cmd.bip70Open(`pay:${PAYEE}?req-amount=0.15&req-label=Shop&r=${r}`);
    expect(known.kind).toBe("ready");
  });
});

describe("cross-wallet fixture broadcast", () => {
  it("credits another open wallet and rotates its current receive address", async () => {
    clearMocks();
    fixture = installFixture({ scenario: "two-wallets" });
    const before = await cmd.currentReceiveAddress(SECOND_WALLET_ID);
    const d = await cmd.newTxDraft(W);
    await cmd.draftSetRecipients(d, [pay(25_000_000, { address: before.address })], null, []);
    const est = await cmd.draftEstimate(d);
    const grant = await cmd.authorize({ kind: "payment", maxDuffs: est.totalSent + est.fee, to: { kind: "draft", draft: d, receivedDuffs: est.totalSent } }, W, PASS);
    const { handle } = await cmd.draftPrepare(d, grant.id);
    const { txid } = await cmd.draftBroadcast(d, handle);

    const after = await cmd.currentReceiveAddress(SECOND_WALLET_ID);
    expect(after.address).not.toBe(before.address);
    const bal = await cmd.balance(SECOND_WALLET_ID);
    expect(bal?.total).toBe(25_000_000);
    const hist = await cmd.historyPage(SECOND_WALLET_ID, { categories: [], text: null, sort: "newestFirst", cursor: null, limit: 10 });
    expect(hist.rows[0]).toMatchObject({ txid, category: "received", amount: 25_000_000, address: before.address });
  });
});
