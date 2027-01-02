// dw-fixture-module: never in a production build (vite.config.ts, noFixtureModules).
// Transfer's states (POLISH 25) that need a world the reference wallet does not have: a main balance
// in more coins than one lock takes, no route at all, a lock blocking the next add, and the next call
// of a route ending refused or not applied. Every other state is the reference wallet's, driven from
// the sheet (e2e/transfer.spec.ts).

import type { ThemeName, Utxo } from "../api/generated/types";
import type { FixtureMaxHeldReason, World } from "./scenarios";

type Base = (theme: ThemeName | null) => World;

/** The Core side of a transfer on its way: its lock, unconfirmed, at the top of history. */
function lockRow(w: World, txid: string, duffs: number): World {
  const main = w.wallets[0];
  const status = { kind: "unconfirmed" as const, confirmations: 0, instantLocked: false, chainLocked: false, maturesIn: null };
  const timestamp = Math.max(0, ...main.rows.map((r) => r.timestamp ?? 0)) + 60;
  main.rows = [{ txid, recordIndex: 0, txType: "assetLock", category: "sent", status, timestamp, blockHeight: null, amount: -(duffs + 226), fee: 226, address: null, label: null, countsTowardBalance: true, involvesWatchOnly: false }, ...main.rows];
  return w;
}

/** Coins of 0.1 DASH each for the main balance, `n` of them. */
function smallCoins(w: World, n: number): World {
  const main = w.wallets[0];
  const coins = Array.from({ length: n }, (_, i): Utxo => ({ ...main.coins[0], outpoint: { txid: (0xa0 + (i % 0x40)).toString(16).repeat(32), vout: i }, amount: 10_000_000, label: null, isChange: false }));
  main.coins = coins;
  const sum = coins.reduce((s, u) => s + u.amount, 0);
  const b = main.summary.balances!;
  main.summary = { ...main.summary, balances: { ...b, confirmed: sum, unconfirmed: 0, total: sum + b.immature + b.locked } };
  return w;
}

/** The main balance as these coins only (`amount`, then anything else that differs from a confirmed
 * coin of account 0). */
function maxCoins(w: World, coins: Array<Partial<Utxo> & { amount: number }>): World {
  const main = w.wallets[0];
  main.coins = coins.map((extra, vout): Utxo => ({ ...main.coins[0], outpoint: { txid: "d5".repeat(32), vout }, label: null, isChange: false, reserved: false, userLocked: false, ...extra }));
  const sum = (f: (u: Utxo) => boolean) => main.coins.filter(f).reduce((s, u) => s + u.amount, 0);
  const confirmed = sum((u) => u.confirmations > 0);
  const unconfirmed = sum((u) => u.confirmations === 0);
  const b = main.summary.balances!;
  main.summary = { ...main.summary, balances: { ...b, confirmed, unconfirmed, total: confirmed + unconfirmed + b.immature + b.locked, coinjoin: sum((u) => u.coinjoinDenominated) } };
  return w;
}

function heldReason(w: World, reason: FixtureMaxHeldReason): World {
  if (reason === "denomination") w.maxHeldReason = reason;
  const held = reason === "userLocked" ? { userLocked: true } : reason === "dust" ? { userLocked: true, dustLocked: true } : reason === "masternode" ? { userLocked: true, masternodeHeld: true } : reason === "reserved" ? { reserved: true } : reason === "denomination" ? { coinjoinDenominated: true } : reason === "unavailable" ? { assetLockSpendable: false } : {};
  return maxCoins(w, [{ amount: 200_000 }, { amount: 10_000_100, ...held }]);
}

/** A main balance of one coin of 0.00026852 DASH, too little for either route's smallest amount once the
 * fee comes out; with `mixed`, a mixed coin of 0.1 DASH as well, which Max leaves in the wallet. */
const dustCoins = (w: World, mixed: boolean) =>
  maxCoins(w, [{ amount: 26_852 }, ...(mixed ? [{ amount: 10_000_100, coinjoinDenominated: true, coinjoinRounds: w.coinjoin.settings.rounds }] : [])]);

/** A coin of the wallet's own change, not confirmed or InstantSend-locked yet. */
const ARRIVING: Partial<Utxo> = { confirmations: 0, blockHeight: null, instantLocked: false, chainLocked: false, isChange: true };

export function transferScenarios(base: Base) {
  return {
    /** A main balance of 60 coins of 0.1 DASH: Max needs more coins than one lock takes. */
    "transfer-many-coins": (t: ThemeName | null) => smallCoins(base(t), 60),
    /** Max from the Dash wallet moves less than the smallest amount, and nothing is left out. */
    "transfer-max-dust": (t: ThemeName | null) => dustCoins(base(t), false),
    /** As "transfer-max-dust", with a mixed coin Max leaves in the Dash wallet. */
    "transfer-max-dust-left": (t: ThemeName | null) => dustCoins(base(t), true),
    /** Max from the Dash wallet has nothing final to move: its one coin, 0.002 DASH of its own change, is still arriving. */
    "transfer-max-arriving": (t: ThemeName | null) => maxCoins(base(t), [{ ...ARRIVING, amount: 200_000 }]),
    /** As "transfer-max-arriving", the coin being 0.0002 DASH: too little for either route's smallest amount even
     * once it has confirmed. */
    "transfer-max-arriving-small": (t: ThemeName | null) => maxCoins(base(t), [{ ...ARRIVING, amount: 20_000 }]),
    "transfer-max-arriving-locked": (t: ThemeName | null) =>
      maxCoins(base(t), [{ ...ARRIVING, amount: 200_000, userLocked: true, spendable: false }]),
    "transfer-max-arriving-locked-with-mixed": (t: ThemeName | null) => {
      const w = base(t);
      return maxCoins(w, [
        { ...ARRIVING, amount: 200_000, userLocked: true, spendable: false },
        { amount: 10_000_100, coinjoinDenominated: true, coinjoinRounds: w.coinjoin.settings.rounds },
      ]);
    },
    "transfer-max-arriving-cap": (t: ThemeName | null) =>
      maxCoins(base(t), Array.from({ length: 51 }, () => ({ ...ARRIVING, amount: 200_000 }))),
    /** The Dash wallet's only coin, 0.002 DASH from a contact, is still arriving: Max moves it once it has confirmed. */
    "transfer-max-arriving-contact": (t: ThemeName | null) => maxCoins(base(t), [{ ...ARRIVING, amount: 200_000, isChange: false, spendable: false }]),
    /** The Dash wallet's only coin is an incoming payment of 0.002 DASH not confirmed yet, which a payment can't
     * spend: Max is still offered, and says the coins are arriving. */
    "transfer-max-incoming": (t: ThemeName | null) => maxCoins(base(t), [{ ...ARRIVING, amount: 200_000, isChange: false, spendable: false }]),
    "transfer-max-incoming-small": (t: ThemeName | null) => maxCoins(base(t), [{ ...ARRIVING, amount: 20_000, isChange: false, spendable: false }]),
    /** The Dash wallet holds only a mixed coin of 0.1 DASH in the CoinJoin account, which neither a payment nor
     * Max takes: Max is still offered, and says it has nothing to move. */
    "transfer-max-mixed-only": (t: ThemeName | null) => {
      const w = base(t);
      return maxCoins(w, [{ amount: 10_000_100, coinjoinDenominated: true, coinjoinRounds: w.coinjoin.settings.rounds }]);
    },
    /** The Dash wallet's one coin, 0.002 DASH, came from a contact: Max moves all of it. */
    "transfer-max-contact": (t: ThemeName | null) => maxCoins(base(t), [{ amount: 200_000, isChange: false }]),
    /** Max from the Dash wallet moves nothing, its one coin of 500 duffs being less than the fee, and
     * nothing is arriving or left out. */
    "transfer-max-tiny": (t: ThemeName | null) => maxCoins(base(t), [{ amount: 500 }]),
    /** The Dash wallet's only coin, 0.002 DASH, is one the user locked: Max is not offered, as with no coin. */
    "transfer-max-locked-only": (t: ThemeName | null) => maxCoins(base(t), [{ amount: 200_000, userLocked: true }]),
    /** As "transfer-max-locked-only", the coin being a masternode's, or held by an unfinished payment, or one the
     * person locked beside one a payment holds. */
    "transfer-max-masternode-only": (t: ThemeName | null) => maxCoins(base(t), [{ amount: 200_000, userLocked: true, masternodeHeld: true }]),
    "transfer-max-reserved-only": (t: ThemeName | null) => maxCoins(base(t), [{ amount: 200_000, reserved: true }]),
    "transfer-max-locked-and-reserved-only": (t: ThemeName | null) => maxCoins(base(t), [{ amount: 200_000, userLocked: true }, { amount: 300_000, reserved: true }]),
    /** A free coin beside a locked or held one, which Max leaves; a mixed or an unavailable one refuses it. */
    "transfer-max-held-user": (t: ThemeName | null) => heldReason(base(t), "userLocked"),
    "transfer-max-held-dust": (t: ThemeName | null) => heldReason(base(t), "dust"),
    "transfer-max-held-masternode": (t: ThemeName | null) => heldReason(base(t), "masternode"),
    "transfer-max-held-reserved": (t: ThemeName | null) => heldReason(base(t), "reserved"),
    "transfer-max-held-denomination": (t: ThemeName | null) => heldReason(base(t), "denomination"),
    "transfer-max-held-unavailable": (t: ThemeName | null) => heldReason(base(t), "unavailable"),
    /** No coin in the Dash wallet: Max is not offered. */
    "transfer-max-none": (t: ThemeName | null) => maxCoins(base(t), []),
    /** Shielded not active and no Platform addresses: Transfer has nowhere to go and says why. */
    "transfer-none": (t: ThemeName | null) => {
      const w = base(t);
      w.pending.shielded!.active = false;
      w.pending.platform = null;
      return w;
    },
    /** An add to Shielded whose lock waits for its proof: the next add (and its Max) is refused until it is finished. */
    "transfer-shield-pending": (t: ThemeName | null) => {
      const w = base(t);
      w.pending.shielded!.pendingShields = [{ txid: "c0ffee02".repeat(8), duffs: 50_000_000, proved: false, consumptionUnknown: false }];
      return w;
    },
    /** The next add to Shielded locks, and its proof is still missing. */
    "transfer-shield-waiting": (t: ThemeName | null) => {
      const w = base(t);
      w.pending.shielded!.shield = "proofWaiting";
      return w;
    },
    /** The next add to Shielded locks without its proof, which lands 2 s later; payments need no
     * passphrase while the signing window is open, so the wallet finishes it by itself. */
    "transfer-shield-auto": (t: ThemeName | null) => {
      const w = { ...base(t), paymentAuth: false };
      w.pending.shielded!.shield = "proofWaiting";
      w.pending.shielded!.proofAfterMs = 2_000;
      return w;
    },
    /** As `transfer-shield-auto`, with every payment asking for the passphrase: the pending line's Finish asks. */
    "transfer-shield-ask": (t: ThemeName | null) => {
      const w = base(t);
      w.pending.shielded!.shield = "proofWaiting";
      w.pending.shielded!.proofAfterMs = 2_000;
      return w;
    },
    /** An add to Shielded on its way, its proof not in yet: pending on the Shielded row. */
    "home-pending-shield": (t: ThemeName | null) => {
      const w = base(t);
      w.pending.shielded!.pendingShields = [{ txid: "c0ffee03".repeat(8), duffs: 100_000_000, proved: false, consumptionUnknown: false }];
      return lockRow(w, "c0ffee03".repeat(8), 100_000_000);
    },
    /** As `home-pending-shield`, its proof landing 2 s after the start, with no passphrase asked while
     * the signing window is open: the wallet finishes it by itself. */
    "home-pending-shield-auto": (t: ThemeName | null) => {
      const w = { ...base(t), paymentAuth: false };
      const txid = "c0ffee05".repeat(8);
      w.pending.shielded!.pendingShields = [{ txid, duffs: 100_000_000, proved: false, consumptionUnknown: false }];
      w.pending.shielded!.proofDue = { [txid]: Date.now() + 2_000 };
      return lockRow(w, txid, 100_000_000);
    },
    /** As `home-pending-shield-auto` with every payment asking for the passphrase: the Shielded sheet's Finish asks. */
    "home-pending-shield-ask": (t: ThemeName | null) => {
      const w = base(t);
      const txid = "c0ffee06".repeat(8);
      w.pending.shielded!.pendingShields = [{ txid, duffs: 100_000_000, proved: true, consumptionUnknown: false }];
      return lockRow(w, txid, 100_000_000);
    },
    /** An add to Platform on its way, its proof not in yet: pending on the Platform row. */
    "home-pending-fund": (t: ThemeName | null) => {
      const w = base(t);
      w.pending.platform!.funds = [{ txid: "f0c0ffee".repeat(8), duffs: 50_000_000, proved: false, consumptionUnknown: false, state: "confirming" }];
      return lockRow(w, "f0c0ffee".repeat(8), 50_000_000);
    },
    /** An add to Platform ready to finish, with every payment asking for the passphrase: the Platform sheet's Finish asks. */
    "home-pending-fund-ask": (t: ThemeName | null) => {
      const w = base(t);
      w.pending.platform!.funds = [{ txid: "f1c0ffee".repeat(8), duffs: 50_000_000, proved: true, consumptionUnknown: false, state: "ready" }];
      return lockRow(w, "f1c0ffee".repeat(8), 50_000_000);
    },
    /** An add to Shielded whose finish Platform refuses: the wallet's own try fails, and Home asks. */
    "home-pending-failed": (t: ThemeName | null) => {
      const w = { ...base(t), paymentAuth: false };
      w.pending.shielded!.pendingShields = [{ txid: "c0ffee04".repeat(8), duffs: 100_000_000, proved: true, consumptionUnknown: false }];
      w.pending.shielded!.resumeNotApplied = true;
      return lockRow(w, "c0ffee04".repeat(8), 100_000_000);
    },
    /** The reference wallet on mainnet. */
    "transfer-mainnet": (t: ThemeName | null) => {
      const w = base(t);
      w.launch = { ...w.launch, network: { kind: "mainnet", dirName: "mainnet", unitName: "DASH" } };
      if (w.pending.networkChoice) w.pending.networkChoice = { ...w.pending.networkChoice, chosen: "mainnet", saved: true };
      return w;
    },
    /** The next Shielded call (an add, a move to the Dash wallet) is refused by Platform. */
    "transfer-shielded-refused": (t: ThemeName | null) => {
      const w = base(t);
      w.pending.shielded!.next = "refused";
      return w;
    },
    /** Add to Shielded is refused while an unresumed/restored lock row (txid artifact) is still being sent. */
    "transfer-shielded-will-be-sent": (t: ThemeName | null) => {
      const w = base(t);
      w.pending.shielded!.shieldWillBeSent = "row";
      return w;
    },
    /** Add to Shielded is refused while this install's recorded funding step (`shield/1/funding`) is still being sent. */
    "transfer-shielded-will-be-sent-step": (t: ThemeName | null) => {
      const w = base(t);
      w.pending.shielded!.shieldWillBeSent = "step";
      return w;
    },
    /** The next add to Platform locks, and Platform does not apply it. */
    "transfer-fund-not-applied": (t: ThemeName | null) => {
      const w = base(t);
      w.pending.platform!.nextFund = "notApplied";
      return w;
    },
    /** The next add to Platform locks, and its proof is still missing. */
    "transfer-fund-waiting": (t: ThemeName | null) => {
      const w = base(t);
      w.pending.platform!.nextFund = "proofWaiting";
      return w;
    },
    /** The next add to Platform locks without its proof, which lands 2 s later: the wallet finishes it by itself. */
    "transfer-fund-auto": (t: ThemeName | null) => {
      const w = { ...base(t), paymentAuth: false };
      w.pending.platform!.nextFund = "proofWaiting";
      w.pending.platform!.fundProofAfterMs = 2_000;
      return w;
    },
    /** The next move from Platform is refused by Platform. */
    "transfer-move-refused": (t: ThemeName | null) => {
      const w = base(t);
      w.pending.platform!.nextMove = "refused";
      return w;
    },
    /** The next move from Platform gets no answer: it stays pending. */
    "transfer-move-pending": (t: ThemeName | null) => {
      const w = base(t);
      w.pending.platform!.nextMove = "pending";
      return w;
    },
  };
}
