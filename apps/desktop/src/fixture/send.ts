// dw-fixture-module: never in a production build (vite.config.ts, noFixtureModules).
// The fixture's send and receive engine (U-03 D18): coins, drafts, the estimate, prepare and
// broadcast, the transaction actions, receive addresses and requests, and the text helpers
// (classify_address, parse_amount, build_payment_uri, qr_matrix). It is not dw-engine's coin
// selection: inputs are taken largest first and the fee is the P2PKH size at a flat rate
// (`size = 10 + 148 × inputs + 34 × outputs` bytes). The real rules are dw-engine's, dw-units'
// and dw-uri's, tested in Rust; this models their answers and refusals for the screens.
// `World.send.broadcast` picks what the next broadcast does.

import type { KnownPayee, AddressClass, AddressInfo, AppError, CoinSource, ChangePolicy, ContactRecipient, DisplayUnit, FeeMode, FeePolicy, OutPoint, PreparedTxSummary, QrMatrix, ReceiveRequest, Recipient, TxActionRefusalName, TxDetailExtrasInfo, TxEstimate, TxRow, Utxo, LockResolutionName, PaymentLockInfo, TxCounterparty, TxNote, TxNoteImportOutcome, HomePools, PaymentTarget } from "../api/generated/types";
import { refuseUnsynced, type Ctx, type Handlers } from "./handlers";
import type { FixtureGrant, FixtureWallet, World } from "./scenarios";
import { mainUsername } from "./dashpay";
import { EXP, experimentalOverride } from "../settings/experimental";
import { abandonFee } from "./shared";
import { abandonedOf, admitPayee, newShieldedAddress } from "./shielded";
import { BASE58, FIXTURE_NOW, LOCK_INPUT_FEE, makeIds, prng, secs, TIP, txDetails, type HistoryVariant } from "./wallet";

/** Where the fixture keeps a wallet's Home figures (the app's database stands in): per network and wallet. */
export const fixtureHomePoolsKey = (world: World, walletId: string) => `dw-fixture.home-pools:${world.launch.network.dirName}:${walletId}`;

const fail = (code: AppError["code"], message: string, data: AppError["data"] = null): AppError => ({ code, message, data });

// dw-engine send/mod.rs and fees.rs.
const MIN_FEE_PER_KB = 1_000;
export const RECOMMENDED_FEE_PER_KB = 100_000;
const MAX_FEE_PER_KB = 10_000_000;
const MAX_TX_FEE = 10_000_000;
const MAX_BROADCAST_RATE_PER_KB = 10_000_000;
const FEE_TARGETS = [2, 4, 6, 12, 24, 48, 144, 504, 1008];
/** dw-engine `send::WAITS_FOR_INCOMING`. */
const WAITS_FOR_INCOMING = "This payment has to arrive within minutes. Choose coins that are not waiting for an incoming payment to confirm.";
/** dw-engine `send::SMALL_CHANGE`: the most change a `smallChangeToFee` draft gives to the fee. */
export const SMALL_CHANGE = 200_000;
/** The P2PKH dust threshold (Recipient.amount). */
const DUST = 546;
const MAX_MONEY = 21_000_000 * 100_000_000;
const GAP_LIMIT = 20;
/** dw-uri's QR limit (QT-084). */
const QR_MAX_CHARS = 255;

/** What a payment pays, as its approval names it (dw-engine `PaymentTerms`): payees, amounts, whose
 * the fee is and what that leaves each payee, the change address and a swap's memo; never the coins,
 * the fee rate or a label. A draft whose payees no longer get what its review said has none. */
export function paymentTerms(w: World, walletId: string, to: PaymentTarget): string {
  if (to.kind === "psbt") return `psbt ${to.psbt}`;
  if (to.kind === "address") return termsOf({ recipients: [{ address: to.address, amount: to.amountDuffs, subtractFeeFromAmount: to.receivedDuffs !== null, label: null, message: null }], contact: null, change: { kind: "auto" } }, [to.receivedDuffs ?? to.amountDuffs]);
  const d = w.send.drafts[to.draft];
  if (!d) throw fail("app.unknown_handle", `no handle ${to.draft}`);
  if (d.walletId !== walletId) throw fail("invalid_argument", "one payment of this wallet at a time");
  const from = w.wallets.find((x) => x.summary.walletId === walletId);
  const received = from && d.recipients.some((r) => r.subtractFeeFromAmount) ? build(w, from, d).amounts : d.recipients.map((r) => r.amount);
  if (received.reduce((n, a) => n + a, 0) !== to.receivedDuffs) throw fail("send.grant_invalid", "grant invalid");
  return termsOf(d, received);
}

const termsOf = (d: Pick<Draft, "recipients" | "contact" | "change" | "swapMemo">, received: readonly number[]): string =>
  JSON.stringify([d.recipients.map((r, i) => [d.contact ? [d.contact.identity, d.contact.contact] : r.address, r.amount, r.subtractFeeFromAmount, received[i]]), d.change, d.swapMemo ?? null]);

/** What the next `draft_broadcast` does. */
export type BroadcastMode = "ok" | "unknown" | "rejected" | "noPeers";

interface Draft {
  walletId: string;
  recipients: Recipient[];
  /** Set by `draft_set_contact_recipient` (DP3-01): `recipients` then holds its placeholder. */
  contact: ContactRecipient | null;
  /** Whom the first recipient is, and the earlier payments to them that the user was warned of. */
  payee?: KnownPayee | null;
  acceptEarlier?: string[] | null;
  source: CoinSource;
  fee: FeeMode;
  change: ChangePolicy;
  swapMemo?: string;
  payment?: { tx: string; recipients: Recipient[] };
  /** dw-engine `TxDraft::require_instant_send`: a BIP70 payment request's draft. */
  instantSend?: boolean;
  /** dw-engine `TxDraft::small_change_to_fee`: a gift card payment's draft. */
  smallChangeToFee?: boolean;
}

const payees = (d: Draft): string[] => (d.contact ? [] : d.recipients.map((r) => r.address));
const spentBy = (inputs: readonly { outpoint: OutPoint }[]): string[] => inputs.map((u) => `${u.outpoint.txid}:${u.outpoint.vout}`);

interface Prepared {
  draft: number;
  walletId: string;
  summary: PreparedTxSummary;
  recipient: Recipient;
  /** The contact a contact payment pays (DP3-01). */
  contact: ContactRecipient | null;
  /** A broadcast's outcome was unknown: it may be on the network, so it is never released. */
  handedOver: boolean;
}

/** A payment the user abandoned that can still confirm, or has (`arrived`): to an address, `identity`'s where it was a person's. */
export interface FixtureAbandoned {
  txid: string;
  duffs: number | null;
  to: string;
  identity?: string;
  arrived?: boolean;
  /** Whom it was to is not known: it may be to any contact or username. */
  nobodys?: boolean;
  /** The coin (`txid:vout`) it spends: a new payment that spends it too can't go beside it. */
  coin?: string;
}

export interface SendWorld {
  abandoned?: FixtureAbandoned[];
  drafts: Record<number, Draft>;
  prepared: Record<number, Prepared>;
  /** The last draft or prepared handle issued. */
  handles: number;
  broadcast: BroadcastMode;
  /** The fixture's own sends: what an abandon gives back. */
  sent: Record<string, { walletId: string; spent: Utxo[]; change: OutPoint | null }>;
  /** `resend_transaction`'s announcements. */
  announced: Record<string, number>;
  /** Each contact's next DIP-15 index, and the one reserved for it until a broadcast hands it
   * out (DP3-01 D7, D21), by `pairKey`. */
  contactIndex: Record<string, { next: number; reserved: number | null }>;
  /** What `resolve_contact_payment_lock` finds for a lock whose payment the fixture did not hand
   * over itself (a scenario's lock); one it handed over is `sent`. */
  lockEvidence: LockResolutionName | null;
  /** InstantSend-locked payments a ChainLocked spend beat: Abandon is offered, and refused until
   * the wallet restarts and rescans (the engine's `rescanFirst`). */
  rescanFirst: string[];
  /** Payments a later payment spends from, which locked while the detail was open: Abandon is
   * offered, and refused (the engine's `settledDescendant`). */
  settledChild: string[];
  /** Payments a later payment spends from that is already locked or confirmed: the detail doesn't
   * offer Abandon (the engine's `settledDescendant`), and an Abandon is refused. */
  settledChildHidden: string[];
  /** Payments that fund an unfinished Platform transfer, credit top-up or username registration,
   * or that one depends on, whose asset lock was built while the detail was open: Abandon is
   * offered, and refused (the engine's `platformFunding`). */
  platformFunding: string[];
  /** Payments whose seller confirms them once Abandon is chosen: refused (the engine's `withSeller`). */
  withSeller: string[];
  /** As `platformFunding`, with the lock already built when the detail opens: the detail doesn't
   * offer Abandon, and an Abandon is refused. */
  platformFundingHidden: string[];
  /** Asset unlocks (unconfirmed incoming `platformTransfer` rows) no block can mine any more: version 1
   * unlocks past their request's 48-block window. Abandon is offered for them, as the engine offers it;
   * every other unconfirmed unlock refuses it (`inMempool`). */
  unlocksExpired: string[];
  /** Payments whose Abandon is refused because a saved transaction of an open wallet doesn't read
   * (the engine's `recordUnreadable`): offered, then refused. Remove Unconfirmed is refused too while
   * any is listed. */
  recordUnreadable: string[];
  /** Payments of this wallet seen by their change before the coins they spent are known: the
   * engine reports their debit as unknown (`totalDebit: null`). */
  debitUnknown: string[];
  abandonedSweepChunks: string[];
  /** Abandoned payments a coin of which the engine's rescan is still checking before giving it
   * back (`checkingSpentCoins`). */
  checkingSpentCoins: string[];
  /** Unconfirmed payments InstantSend had locked before the update: Abandon isn't offered (`lockAwaited`). */
  lockAwaited: string[];
  /** The wallet is catching up after a chain fork: Abandon and Remove Unconfirmed are refused with
   * `rescan_in_progress`. */
  catchingUp: boolean;
  /** Payments that still hold their `restore_hold` from before a restore (Q92 H2), until abandoned. */
  restoreHeld: string[];
  /** Every coin is held until a rescan covers a chain reorganization: spends are refused with
   * `rescanFirst` (the engine's spend exclusions). */
  rescanHold: boolean;
}

/** The coins of `txid` the engine withholds (`coins.pendingUnproven`). */
const withheldCoins = (coins: Utxo[], txid: string) => coins.filter((u) => u.outpoint.txid === txid && u.excluded === "pendingUnproven");

export const newSendWorld = (): SendWorld => ({
  drafts: {},
  prepared: {},
  handles: 0,
  broadcast: "ok",
  sent: {},
  announced: {},
  contactIndex: {},
  lockEvidence: null,
  rescanFirst: [],
  settledChild: [],
  settledChildHidden: [],
  platformFunding: [],
  withSeller: [],
  platformFundingHidden: [],
  unlocksExpired: [],
  recordUnreadable: [],
  debitUnknown: [],
  abandonedSweepChunks: [],
  checkingSpentCoins: [],
  lockAwaited: [],
  catchingUp: false,
  restoreHeld: [],
  rescanHold: false,
});

/** A (wallet, identity, contact) triple: the key of a contact's reservation and lock. */
/** A payer identity and its contact. */
export type Pair = Pick<ContactRecipient, "identity" | "contact">;

const pairKey = (walletId: string, r: Pair) => `${walletId}:${r.identity}:${r.contact}`;

/** The DIP-15 address of index `index` of the wallet's account for paying `r`'s contact: the
 * same one for a contact and index every run. */
export function contactAddress(walletId: string, r: Pick<ContactRecipient, "identity" | "contact">, index: number): string {
  let seed = index * 7919;
  for (const ch of pairKey(walletId, r)) seed = (Math.imul(seed, 31) + ch.charCodeAt(0)) >>> 0;
  return makeIds(prng(seed)).address();
}

/** A wallet's receive side: the first unused receiving index, the last one issued, requests, and
 * "Include my username in payment requests" (DP3-03b). */
export interface ReceiveWorld {
  firstUnused: number;
  tipIndices?: number[];
  issued: number;
  requests: ReceiveRequest[];
  nextRequest: number;
  usernameInRequests: boolean;
}

export const newReceiveWorld = (): ReceiveWorld => ({ firstUnused: 0, issued: 0, requests: [], nextRequest: 1, usernameInRequests: false });

/** The funded wallet's coins: the confirmed ones add up to `FUNDED_BALANCES.confirmed`; the
 * unconfirmed one (neither mined nor InstantSend-locked) cannot be spent yet. It is the output of
 * the history's pending receive, `pendingTxid`, when there is one. */
export function buildCoins(variant: HistoryVariant, pendingTxid?: string, pendingAddress?: string | null): Utxo[] {
  if (variant === "empty") return [];
  const { hex, address } = makeIds(prng(0x5e17));
  const coin = (amount: number, confirmations: number, extra: Partial<Utxo> = {}): Utxo => ({
    outpoint: { txid: hex(64), vout: 0 },
    address: address(),
    amount,
    confirmations,
    blockHeight: confirmations > 0 ? TIP - confirmations + 1 : null,
    timestamp: secs(FIXTURE_NOW) - confirmations * 150,
    instantLocked: confirmations > 0,
    chainLocked: confirmations > 0,
    userLocked: false,
    reserved: false,
    label: null,
    isChange: false,
    isCoinbase: false,
    coinjoinDenominated: false,
    coinjoinRounds: null,
    coinjoinAccount: false,
    spendable: confirmations > 0,
    assetLockSpendable: confirmations > 0,
    excluded: null,
    pendingUnproven: false,
    dustLocked: false, masternodeHeld: false, receivedUnconfirmed: false,
    ...extra,
  });
  return [
    coin(2_000_000_000, 150, { label: "Payroll" }),
    coin(750_000_000, 40),
    coin(250_000_000, 12, { isChange: true }),
    coin(19_698_287, 6),
    coin(20_000_000, 0, pendingTxid ? { outpoint: { txid: pendingTxid, vout: 0 }, ...(pendingAddress ? { address: pendingAddress } : {}) } : {}),
  ];
}

// ---------------------------------------------------------------- text helpers

const BASE58_RE = new RegExp(`^[${BASE58}]+$`);

/** dw-uri's `classify` for the fixture's address shapes: Base58 P2PKH/P2SH of the network
 * (`y`/`8` off mainnet, `X`/`7` on it), and bech32m at the network's HRP (`dash` on mainnet,
 * `tdash` off it): a shielded address's type byte 0x10 reads `z` first, a Platform P2PKH's 0xb0
 * `k` and a P2SH's 0x80 `s`. Another network's HRP is not an address here. */
export function classifyAddress(network: string, text: string): AddressClass {
  const t = text.trim();
  // bech32m is all lower or all upper case (BIP-173), never mixed.
  const bech = /^(t?dash)1([02-9ac-hj-np-z]+)$/.exec(t === t.toUpperCase() ? t.toLowerCase() : t);
  if (bech) {
    if (bech[1] !== (network === "mainnet" ? "dash" : "tdash")) return { kind: "invalid", problem: { kind: "notBech32mOrBase58" } };
    return bech[2].startsWith("z") ? { kind: "shielded" } : { kind: "platform" };
  }
  if (!BASE58_RE.test(t)) return { kind: "invalid", problem: { kind: "notBech32mOrBase58" } };
  if (t.length !== 34) return { kind: "invalid", problem: { kind: "invalidBase58Length" } };
  const [p2pkh, p2sh] = network === "mainnet" ? ["X", "7"] : ["y", "8"];
  if (t[0] !== p2pkh && t[0] !== p2sh) return { kind: "invalid", problem: { kind: "invalidBase58Prefix" } };
  return { kind: "core", scriptHash: t[0] === p2sh };
}

const DECIMALS: Record<DisplayUnit, number> = { dash: 8, milliDash: 5, microDash: 2, duffs: 0 };

/** `BitcoinUnits::parse`: spaces ignored, at most the unit's decimals, and a leading sign as Qt's
 * `toLongLong` takes it: "-1" is a negative amount, which the caller refuses. */
export function parseAmount(text: string, unit: DisplayUnit): number | null {
  const t = text.replace(/[\s ]/g, "");
  const decimals = DECIMALS[unit];
  const parts = t.split(".");
  if (t === "" || parts.length > 2) return null;
  const [signed, frac = ""] = parts;
  const sign = /^[+-]/.test(signed) ? signed[0] : "";
  const whole = signed.slice(sign.length);
  if (frac.length > decimals || !/^\d*$/.test(whole) || !/^\d*$/.test(frac) || signed.length + decimals > 18) return null;
  const digits = whole + frac.padEnd(decimals, "0");
  if (digits === "") return null;
  return sign === "-" ? 0 - Number(digits) : Number(digits);
}

/** Qt's `QUrl::toPercentEncoding`: everything but RFC 3986's unreserved characters. */
const percentEncode = (s: string) => encodeURIComponent(s).replace(/[!'()*]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`);

/** dw-uri's `format_request_uri`: dash-qt's `formatBitcoinURI`, then `user=` last when `user`
 * is set (DP3-03, iOS's `PaymentURIBuilder`). */
export function paymentUri(address: string, amount: number | null, label: string | null, message: string | null, user: string | null = null): string {
  if (amount !== null && (amount < 0 || amount > MAX_MONEY)) throw fail("invalid_argument", "amount out of range");
  const fields: [string, string | null][] = [
    ["amount", amount === null ? null : (amount / 1e8).toFixed(8).replace(/\.?0+$/, "")],
    ["label", label && percentEncode(label)],
    ["message", message && percentEncode(message)],
  ];
  const query = fields.filter(([, v]) => v).map(([k, v]) => `${k}=${v}`);
  if (user) query.push(`user=${percentEncode(user)}`);
  return `dash:${address}${query.length ? `?${query.join("&")}` : ""}`;
}

/** An explicit request choice overrides the wallet default. */
const requestUsername = (world: World, w: FixtureWallet, includeUsername?: boolean | null): string | null => ((includeUsername ?? w.receive.usernameInRequests) ? mainUsername(world.dashpay) : null);

/** A stored request as a read shows it: `username` and its `uri` follow the current main name. */
const withUsername = (r: ReceiveRequest, username: string | null): ReceiveRequest => ({
  ...r,
  username,
  uri: paymentUri(r.address, r.amount, r.label, r.message, username),
});

/** A stand-in for dw-uri's QR encoder: the size of the QR version the text needs, the three
 * finder patterns and timing lines, and modules drawn from the text. Not scannable (D18). */
export function qrMatrix(text: string): QrMatrix {
  if ([...text].length > QR_MAX_CHARS) throw fail("uri.too_long_for_qr", "resulting URI too long");
  const version = Math.min(10, 1 + Math.ceil(text.length / 20));
  const size = 17 + 4 * version;
  let seed = 0;
  for (const ch of text) seed = (Math.imul(seed, 31) + ch.charCodeAt(0)) >>> 0;
  const rand = prng(seed);
  const finder = (r: number, c: number) => {
    for (const [r0, c0] of [[0, 0], [0, size - 7], [size - 7, 0]]) {
      const y = r - r0;
      const x = c - c0;
      if (y >= -1 && y <= 7 && x >= -1 && x <= 7) {
        if (y < 0 || y > 6 || x < 0 || x > 6) return false;
        const ring = Math.min(y, x, 6 - y, 6 - x);
        return ring !== 1;
      }
    }
    return null;
  };
  const modules = Array.from({ length: size * size }, (_, i) => {
    const r = Math.floor(i / size);
    const c = i % size;
    const f = finder(r, c);
    if (f !== null) return f;
    if (r === 6 || c === 6) return (r + c) % 2 === 0;
    return rand() < 0.5;
  });
  return { size, modules };
}

// ---------------------------------------------------------------- coins and the estimate

const sizeOf = (inputs: number, outputs: number) => 10 + 148 * inputs + 34 * outputs;
/** How much smaller than `sizeOf` says the outputs to `addresses` are: two bytes for each script address (P2SH). */
const smallerBy = (network: string, addresses: readonly (string | null)[]) =>
  2 * addresses.filter((a) => { const c = classifyAddress(network, a ?? ""); return c.kind === "core" && c.scriptHash; }).length;
/** dw-engine `plan::MAX_INPUTS`. */
const MAX_INPUTS = 500;
/** dw-engine `plan::dust_threshold`: an output below it is dust, a smaller one for a script address. */
const dustOf = (network: string, address: string | null) => DUST - 3 * smallerBy(network, [address]);
const feeFor = (bytes: number, perKb: number) => Math.ceil((bytes * perKb) / 1000);
const rateOf = (fee: FeeMode) => (fee.kind === "perKb" ? fee.duffsPerKb : RECOMMENDED_FEE_PER_KB);
const sameOutpoint = (a: OutPoint, b: OutPoint) => a.txid === b.txid && a.vout === b.vout;

export function feePolicy(): FeePolicy {
  return {
    source: "recommended",
    minRelayPerKb: MIN_FEE_PER_KB,
    maxCustomPerKb: MAX_FEE_PER_KB,
    maxTxFee: MAX_TX_FEE,
    maxBroadcastRatePerKb: MAX_BROADCAST_RATE_PER_KB,
    targets: FEE_TARGETS.map((targetBlocks) => ({ targetBlocks, duffsPerKb: RECOMMENDED_FEE_PER_KB })),
  };
}

function checkRate(fee: FeeMode) {
  if (fee.kind === "perKb" && (fee.duffsPerKb < MIN_FEE_PER_KB || fee.duffsPerKb > MAX_FEE_PER_KB))
    throw fail("invalid_argument", `fee rate out of range: ${fee.duffsPerKb}`);
}

/** The coins `source` may spend, largest first. */
/** The engine's coin reads and spends while every coin is held until a rescan. */
export function rescanHeld(world: World): undefined {
  if (world.send.rescanHold)
    throw fail("tx_action_refused", "[fixture engine] Run Rescan from block 100 or earlier before spending.", { kind: "txAction", refusal: "rescanFirst", walletId: null });
  return undefined;
}

/** `replay_guard`: the wallet signs no payment while it is scanned again, or has to be. */
export function refuseRescan({ paymentSync }: World): void {
  if (paymentSync === "rescanning") throw fail("rescan_in_progress", "a rescan is in progress");
  if (paymentSync === "rescanInterrupted") throw fail("rescan_interrupted", "a rescan was interrupted");
  if (paymentSync === "rescanFirst") throw fail("tx_action_refused", "a rescan has to run first", { kind: "txAction", refusal: "rescanFirst", walletId: null });
}

/** Confirmed or InstantSend-locked: what the fixture marks `spendable` from the start. */
const isTrusted = (u: Utxo) => u.confirmations > 0 || u.instantLocked;

/** An unconfirmed coin held by nothing and not immature: coin control may pick it (dw-engine
 * `WalletCoin::chosen_selectable`). */
const isFreeUnconfirmed = (u: Utxo) =>
  !isTrusted(u) && !u.reserved && !u.userLocked && !u.isCoinbase && !u.pendingUnproven && u.excluded === null;

/** The wallet's own unconfirmed coin (dw-engine `own_unconfirmed`, Dash Core's `CachedTxIsTrusted`):
 * change, an unshield or withdrawal, or what its own payment left. */
function isOwnUnconfirmed(wallet: FixtureWallet, u: Utxo): boolean {
  const row = wallet.rows.find((r) => r.txid === u.outpoint.txid);
  return u.isChange || row?.txType === "platformTransfer" || row?.category === "sent";
}

/** Someone else's payment, neither locked nor confirmed: coin control only (`received_unconfirmed`). */
export function isReceivedUnconfirmed(wallet: FixtureWallet, u: Utxo): boolean {
  return !isTrusted(u) && !isOwnUnconfirmed(wallet, u);
}

/** The coins `source` may spend: a normal payment takes trusted coins first, then, with "Spend
 * unconfirmed funds" on, the wallet's own unconfirmed ones (dw-engine `AutoRound`), never one
 * received and unconfirmed; coin control may pick any coin held by nothing. */
function sourceCoins(world: World, wallet: FixtureWallet, source: CoinSource): Utxo[] {
  rescanHeld(world);
  const reach = (u: Utxo) =>
    isFreeUnconfirmed(u) && (source.kind === "outpoints" || (source.kind === "any" && world.settings.spendUnconfirmedChange && isOwnUnconfirmed(wallet, u)));
  const coins = wallet.coins.filter((u) => isFree(u) || reach(u));
  const picked = pickCoins(world, wallet, coins, source);
  return source.kind === "any"
    ? picked.toSorted((a, b) => denomRound(a) - denomRound(b) || Number(!isTrusted(a)) - Number(!isTrusted(b)) || b.amount - a.amount)
    : picked.toSorted((a, b) => b.amount - a.amount);
}

/** A coin of a funding account (BIP44, BIP32, DashPay), as against the CoinJoin account's. */
const isSendAccount = (u: Utxo) => !u.coinjoinDenominated && u.coinjoinRounds === null;

export function isAssetLockSpendable(coin: Utxo): boolean {
  const held = coin as Utxo & { lockInput?: boolean };
  const collateral = coin.amount === 100_000_000_000 || coin.amount === 400_000_000_000;
  const trackedCollateral = Boolean(held.lockInput && collateral && !held.userLocked && !held.dustLocked);
  return isSendAccount(coin) && coin.spendable && (trackedCollateral || (!coin.userLocked && !held.dustLocked && !coin.reserved && !coin.pendingUnproven && coin.excluded === null && !held.masternodeHeld)) && (coin.confirmations > 0 || coin.instantLocked);
}

/** One an asset lock takes: free, and worth more than it costs there (dw-engine `costs_a_lock`). */
export const paysALock = (coin: Utxo) => isAssetLockSpendable(coin) && coin.amount > LOCK_INPUT_FEE;

/** The fixture's funding-policy summary, matching dw-engine's held amount and main reason. */
export function fundingHeld(world: World, wallet: FixtureWallet): { held: number; heldReason: "userLocked" | "masternode" | "reserved" | "denomination" | "unavailable" | undefined } {
  const held = wallet.coins.filter((coin) => (isSendAccount(coin) || isRestoredDenom(world, coin)) && coin.excluded === null && !coin.dustLocked && !isAssetLockSpendable(coin));
  const reasonOf = (coin: Utxo): "userLocked" | "masternode" | "reserved" | "denomination" | "unavailable" => {
    if (coin.masternodeHeld) return "masternode";
    if (coin.reserved || coin.pendingUnproven) return "reserved";
    if (coin.userLocked) return "userLocked";
    if (coin.coinjoinDenominated) return "denomination";
    return "unavailable";
  };
  const priority = ["userLocked", "masternode", "reserved", "denomination", "unavailable"] as const;
  const reasons = new Set(held.map(reasonOf));
  const heldReason = priority.find((reason) => reasons.has(reason));
  return { held: held.reduce((sum, coin) => sum + coin.amount, 0), heldReason };
}

/** As the engine: dust protection locks the small received coins (`smallReceived`) at or below the limit set now, and no
 * other. A coin the user locked too (`lockedByHand`) stays locked without it. */
export function limitDust(world: World): void {
  const limit = world.settings.dust;
  for (const coin of world.wallets.flatMap((w) => w.coins) as (Utxo & { smallReceived?: boolean; lockedByHand?: boolean })[]) {
    if (!coin.smallReceived) continue;
    coin.lockedByHand ??= coin.userLocked && !coin.dustLocked;
    coin.dustLocked = limit !== null && coin.amount <= limit;
    coin.userLocked = coin.dustLocked || coin.lockedByHand;
  }
}

/** As the engine's funding policy: a coin of a masternode's size that something unfinished holds refuses the funding,
 * unless the user locked it. `operationHold` (a masternode's operation or shared session not finished) refuses all the same. */
export const refusesFunding = (coin: Utxo & { operationHold?: boolean }) =>
  isSendAccount(coin) &&
  coin.excluded === null &&
  (coin.amount === 100_000_000_000 || coin.amount === 400_000_000_000) &&
  (Boolean(coin.operationHold) || (!coin.userLocked && !coin.dustLocked && !isAssetLockSpendable(coin) && Boolean(coin.reserved || coin.pendingUnproven)));

/** The engine's `mixing_idle`: no session mixing, and none still winding down. */
const mixerIdle = (world: World, wallet: FixtureWallet) => {
  const m = world.coinjoin.mixers[wallet.summary.walletId];
  return !m || (m.state === "idle" && m.sessions.length === 0);
};

const isRestoredDenom = (world: World, u: Utxo) => !!world.coinjoin.restoredOutpoints?.includes(`${u.outpoint.txid}:${u.outpoint.vout}`);

export const onCoinJoinAccount = (world: World, u: Utxo) => !isSendAccount(u) && !isRestoredDenom(world, u);

const isFree = (u: Utxo) => u.spendable && !u.reserved && !u.userLocked;
/** dw-engine `payment_may_choose`: chosen coins are send-account coins only, never the CoinJoin account's. */
const paymentMayChoose = (world: World, u: Utxo) => (isFree(u) || isFreeUnconfirmed(u)) && (isSendAccount(u) || isRestoredDenom(world, u));

/** The CoinJoin rounds that make a denomination fully mixed (the engine's default target). */
const MIXED_ROUNDS = 4;
const isFullyMixed = (u: Utxo) => u.coinjoinRounds !== null && u.coinjoinRounds >= MIXED_ROUNDS;

/** A normal payment's rounds: the ordinary coins, then (no mixing session running) the CoinJoin
 * denominations not fully mixed, then the fully mixed (dw-engine send/mod.rs, coins.rs). */
const denomRound = (u: Utxo) => (isSendAccount(u) ? 0 : isFullyMixed(u) ? 2 : 1);

function pickCoins(world: World, wallet: FixtureWallet, coins: Utxo[], source: CoinSource): Utxo[] {
  switch (source.kind) {
    // A normal payment leaves the CoinJoin account's coins alone while a session mixes them; idle, it may
    // spend them after the ordinary coins.
    case "any":
      // A restored BIP44 denomination is the send account's own coin (coins.rs `denomination_round`).
      return mixerIdle(world, wallet) ? coins : coins.filter((u) => isSendAccount(u) || isRestoredDenom(world, u));
    case "fullyMixedOnly":
      return coins.filter(isFullyMixed);
    case "outpoints":
      return source.outpoints.map((o) => {
        const u = coins.find((x) => sameOutpoint(x.outpoint, o) && paymentMayChoose(world, x));
        if (!u) throw fail("send.outpoint_unavailable", "coin unavailable", { kind: "outpoint", txid: o.txid, vout: o.vout });
        return u;
      });
  }
}

interface Built extends Omit<TxEstimate, "earlier"> {
  inputs: Utxo[];
  /** What each recipient receives, in order (plan.rs: subtract-fee payers split the fee equally,
   * the first of them paying the remainder). */
  amounts: number[];
}

/** Each recipient's amount once the subtract-fee payers took `reduce` from theirs (plan.rs). */
function paidAmounts(recipients: readonly Pick<Draft["recipients"][number], "amount" | "subtractFeeFromAmount">[], reduce: number): number[] {
  const payers = recipients.flatMap((r, i) => (r.subtractFeeFromAmount ? [i] : []));
  const share = payers.length ? Math.floor(reduce / payers.length) : 0;
  const amounts = recipients.map((r) => r.amount);
  payers.forEach((i, n) => (amounts[i] -= share + (n === 0 ? reduce - share * payers.length : 0)));
  return amounts;
}

/** The draft's transaction: its checks in dw-engine's order, then the inputs, fee and change. */
function build(world: World, wallet: FixtureWallet, d: Draft): Built {
  if (d.recipients.length === 0) throw fail("send.no_recipients", "no recipients");
  const network = world.launch.network.dirName;
  d.recipients.forEach((r, index) => {
    const cls = classifyAddress(network, r.address);
    if (cls.kind === "platform") throw fail("send.platform_address", "platform address", { kind: "recipient", index });
    if (cls.kind !== "core") throw fail("send.invalid_address", "invalid address", { kind: "recipient", index });
    if (r.amount <= 0 || r.amount > MAX_MONEY) throw fail("send.invalid_amount", "invalid amount", { kind: "recipient", index });
    if (r.amount < dustOf(network, r.address)) throw fail("send.dust_amount", "dust amount", { kind: "recipient", index });
  });
  if (d.change.kind === "address" && classifyAddress(network, d.change.address).kind !== "core")
    throw fail("send.invalid_change_address", "invalid change address");
  checkRate(d.fee);
  const rate = rateOf(d.fee);
  const pay = d.recipients.reduce((n, r) => n + r.amount, 0);
  const subtract = d.recipients.some((r) => r.subtractFeeFromAmount);
  const coins = sourceCoins(world, wallet, d.source);
  const available = coins.reduce((n, u) => n + u.amount, 0);
  const outputs = d.recipients.length;
  const memoBytes = d.swapMemo ? new TextEncoder().encode(d.swapMemo).length : 0;
  const memoOutputSize = memoBytes ? 11 + memoBytes + Number(memoBytes > 75) : 0;
  if (pay > available) {
    if (d.source.kind === "fullyMixedOnly") throw fail("send.insufficient_mixed_funds", "not enough mixed funds", { kind: "duffs", needed: pay, available });
    throw fail("send.amount_exceeds_balance", "amount exceeds balance", { kind: "duffs", needed: pay, available });
  }
  // plan.rs checks this once the coins cover the amount, before the fee.
  if (d.source.kind === "outpoints" && coins.length > MAX_INPUTS) throw fail("send.tx_too_large", "transaction too large");
  // Coin control spends every selected coin; otherwise the largest coins until they cover it.
  const sizeWith = (inputs: number, change: boolean) => sizeOf(inputs, outputs + Number(change)) + memoOutputSize - smallerBy(network, [...d.recipients.map((r) => r.address), change && d.change.kind === "address" ? d.change.address : null]);
  const feeWith = (inputs: number, change: boolean) => feeFor(sizeWith(inputs, change), rate);
  // A round's coins join the earlier rounds' only while those can't pay, and the largest of them all go
  // first (dw-engine `resolve`): a small trusted coin is not spent where a larger unconfirmed one pays.
  const round = (u: Utxo) => 2 * denomRound(u) + Number(!isTrusted(u));
  const pays = (some: Utxo[]) => some.reduce((n, u) => n + u.amount, 0) >= (subtract ? pay : pay + feeWith(some.length, true));
  const reached = [0, 1, 2, 3, 4, 5].map((last) => coins.filter((u) => round(u) <= last)).find(pays) ?? coins;
  const offered = d.source.kind === "any" ? reached.toSorted((a, b) => b.amount - a.amount) : coins;
  const inputs: Utxo[] = [];
  let sum = 0;
  for (const u of offered) {
    inputs.push(u);
    sum += u.amount;
    if (d.source.kind !== "outpoints" && sum >= (subtract ? pay : pay + feeWith(inputs.length, true))) break;
  }
  // A swap deposit must arrive within the provider's window (dw-engine `resolve`).
  const waitsForIncoming = inputs.some((u) => isReceivedUnconfirmed(wallet, u));
  if (waitsForIncoming && (d.swapMemo || d.instantSend)) throw fail("invalid_argument", WAITS_FOR_INCOMING);
  // `base`: the transaction's fee at the rate, which a subtract-fee recipient pays.
  let base = feeWith(inputs.length, true);
  let change: number | null = sum - pay - (subtract ? 0 : base);
  let rest = 0;
  // Change at or below dust, or the draft's small change, is not made (as plan.rs `ChangeRule`): the
  // transaction is smaller and the rest goes to the fee. A fully mixed spend makes none at all, so
  // its rest pays the fee first and a subtract-fee recipient pays only what it leaves (plan.rs
  // `plan_with`, no_change).
  const least = d.smallChangeToFee && d.change.kind === "auto" ? SMALL_CHANGE : dustOf(network, d.change.kind === "address" ? d.change.address : null);
  if (change <= least || d.source.kind === "fullyMixedOnly") {
    base = feeWith(inputs.length, false);
    rest = sum - pay - (subtract ? 0 : base);
    if (rest < 0) {
      if (d.source.kind === "fullyMixedOnly") throw fail("send.insufficient_mixed_funds", "not enough mixed funds", { kind: "duffs", needed: pay + base, available });
      throw fail("send.amount_with_fee_exceeds_balance", "amount with fee exceeds balance", { kind: "fee", fee: base, available });
    }
    change = null;
  }
  // A dust rest pays the fee first; subtract-fee recipients pay only what it leaves (plan.rs).
  const reduce = subtract ? Math.max(0, base - rest) : 0;
  let fee = (subtract ? reduce : base) + rest;
  const totalSent = pay - reduce;
  // A fully mixed spend makes no change: the rest is fee (dw-engine `send::finish`).
  if (d.source.kind === "fullyMixedOnly" && change !== null) [fee, change] = [fee + change, null];
  const amounts = paidAmounts(d.recipients, reduce);
  const tooSmall = amounts.findIndex((a, i) => d.recipients[i].subtractFeeFromAmount && a < dustOf(network, d.recipients[i].address));
  if (tooSmall >= 0) throw fail("send.amount_too_small_after_fee", "amount too small after the fee", { kind: "recipient", index: tooSmall });
  if (fee > MAX_TX_FEE) throw fail("send.absurd_fee", "absurd fee", { kind: "fee", fee, available: null });
  const sizeBytes = sizeWith(inputs.length, change !== null);
  // The fee beyond the rate for the size: a dust rest, and a mixed spend's change (dw-engine `Plan::left_over`).
  const leftOver = Math.max(0, fee - feeFor(sizeBytes, rate));
  const spendsFullyMixed = inputs.some(isFullyMixed);
  return { fee, sizeBytes, inputCount: inputs.length, change, totalSent, leftOver, waitsForIncoming, spendsFullyMixed, inputs, amounts };
}

function maxSpendable(world: World, wallet: FixtureWallet, source: CoinSource, fee: FeeMode): number {
  checkRate(fee);
  return sourceCoins(world, wallet, source).reduce((n, u) => n + u.amount, 0);
}

/** Why the wallet can't abandon `row`. Like dash-qt, it abandons any unconfirmed transaction, incoming too, but
 * an asset unlock (the Core side of a move out of Platform) a block may still mine (the engine's `inMempool`):
 * one not in `expiredUnlocks`. */
function abandonRefusal(row: TxRow, expiredUnlocks: readonly string[]): TxActionRefusalName | null {
  if (row.status.kind === "abandoned") return "alreadyAbandoned";
  if (row.txType === "generated") return "coinbase";
  if (row.status.confirmations > 0) return "confirmed";
  if (row.status.instantLocked) return "instantLocked";
  if (row.txType === "platformTransfer" && row.amount > 0 && !expiredUnlocks.includes(row.txid)) return "inMempool";
  return null;
}

/** Why the wallet can't resend `row`: it only resends what it sent. */
function resendRefusal(row: TxRow): TxActionRefusalName | null {
  return row.amount >= 0 && row.category !== "sent" ? "notSentByWallet" : abandonRefusal(row, []);
}

/** The wallet's row for `txid`, or `tx_not_found`. */
function rowOf(wallet: FixtureWallet, txid: string): TxRow {
  const row = wallet.rows.find((r) => r.txid === txid);
  if (!row) throw fail("tx_not_found", `transaction not found: ${txid}`);
  return row;
}

/** The engine's message for `refusal` (dw-engine `TxActionRefusal::message`); the rescanFirst and
 * recordUnreadable steps are marked as the fixture's, so only the renderer's catalog text can show
 * them unmarked. */
const refusalMessage = (refusal: TxActionRefusalName) =>
  refusal === "rescanFirst"
    ? "[fixture engine] Restart DashPay Desktop, run Rescan from the wallet's birth, then try Abandon again."
    : refusal === "recordUnreadable"
      ? "[fixture engine] A saved transaction of an open wallet can't be read."
      : `transaction action refused: ${refusal[0].toUpperCase()}${refusal.slice(1)}`;
export const refused = (refusal: TxActionRefusalName, walletId: string | null = null) =>
  fail("tx_action_refused", refusalMessage(refusal), { kind: "txAction", refusal, walletId });

// ---------------------------------------------------------------- the handlers

export interface SendDeps {
  wallet(w: World, walletId: string): FixtureWallet;
  /** An unused `payment` grant of the wallet that a key can use, or `null`. */
  paymentGrant(w: World, grantId: string, walletId: string): FixtureGrant | null;
  /** Redeems (or revokes) a grant. */
  useGrant(w: World, grantId: string): void;
  /** DP3-01's contact checks of `r` (D2 for a draft, D4 for `prepare`), in the engine's order;
   * throws its refusal. `amount`: a draft's amount checks, which the engine makes after the ids
   * and before the payee (`validate_recipients`). */
  checkContact(w: World, walletId: string, r: Pair, stage: "draft" | "prepare", amount?: () => void): void;
  /** For a `begin_flow` lease id: charges `outflow` to the lease's Spend budget, or throws the
   * engine's refusal; `false` when `id` is not a lease id (a vault grant). */
  chargeLease(ctx: Ctx, walletId: string, id: string, outflow: number, pays: string): boolean;
  /** The pair's payment lock (DP3-01 D8); `null` when none. */
  paymentLock(w: World, walletId: string, r: Pair): PaymentLockInfo | null;
  /** Sets or (`null`) clears the pair's payment lock, signalled. */
  setPaymentLock(ctx: Ctx, walletId: string, r: Pair, lock: PaymentLockInfo | null): void;
  /** A payment to `r`'s contact reached the wallet's history: its activity and last activity
   * (DP3-02), signalled; returns the history's counterparty. */
  contactPaid(ctx: Ctx, walletId: string, r: ContactRecipient, txid: string, amount: number): TxCounterparty;
}

const unknownHandle = (h: number) => fail("app.unknown_handle", `unknown handle: ${h}`);

/** An address of the wallet's receiving chain: the same one for an index every run. */
/** How the engine learned of a payment: relayed with its InstantSend lock, relayed before any lock
 * (`unlocked`: `lockPayment` locks it later), or found by the catch-up scan in an old block
 * (`newTransactions`' `live`). */
export type PaymentSource = "live" | "unlocked" | "scanned";

/** A payment of `duffs` to the wallet's current receiving address (or to `to`), as the engine reports one: the row,
 * the address used (the next one is current from now on), `historyChanged` and `newTransactions`, its
 * `catchUp` the world's sync. Returns the paid address. */
export function receivePayment(ctx: Ctx, walletId: string, duffs: number, to?: string, source: PaymentSource = "live"): string {
  const w = ctx.world.wallets.find((x) => x.summary.walletId === walletId)!;
  const current = receiveAddress(w, w.receive.firstUnused, null).address;
  const address = to ?? current;
  const txid = (0xfeed0000 + w.rows.length).toString(16).padStart(64, "0");
  const live = source !== "scanned";
  const sync = ctx.world.sync;
  const tip = sync.tipHeight ?? 0;
  const scannedAt = Math.max(1, sync.phases.find((p) => p.phase === "filters")?.currentHeight ?? tip);
  w.rows = [
    {
      txid,
      recordIndex: 0,
      txType: "recvWithAddress",
      category: "received",
      status: source === "unlocked"
        ? { kind: "unconfirmed", confirmations: 0, instantLocked: false, chainLocked: false, maturesIn: null }
        : live
        ? { kind: "confirming", confirmations: 0, instantLocked: true, chainLocked: false, maturesIn: null }
        : { kind: "confirmed", confirmations: Math.max(1, tip - scannedAt + 1), instantLocked: false, chainLocked: true, maturesIn: null },
      timestamp: live ? secs(FIXTURE_NOW) : secs(FIXTURE_NOW) - (tip - scannedAt) * 150,
      blockHeight: live ? null : scannedAt,
      amount: duffs,
      fee: null,
      address,
      label: null,
      countsTowardBalance: true,
      involvesWatchOnly: false,
    },
    ...w.rows,
  ];
  // Only the engine's current address moves it on; an address issued by "New address" does not.
  if (address === current) {
    do { w.receive.firstUnused++; } while (w.receive.tipIndices?.includes(w.receive.firstUnused));
    w.receive.issued = Math.max(w.receive.issued, w.receive.firstUnused);
  }
  const network = ctx.world.launch.network.dirName;
  ctx.emit({ kind: "historyChanged", network, walletId, txids: [txid] });
  ctx.emit({ kind: "newTransactions", network, walletId, txids: [txid], live: [live], count: 1, catchUp: !sync.caughtUp });
  return address;
}

/** The InstantSend lock of an `unlocked` payment arrives. */
export function lockPayment(ctx: Ctx, walletId: string, txid: string) {
  const w = ctx.world.wallets.find((x) => x.summary.walletId === walletId)!;
  w.rows = w.rows.map((r) => (r.txid === txid ? { ...r, status: { ...r.status, kind: "confirming", instantLocked: true } } : r));
  ctx.emit({ kind: "historyChanged", network: ctx.world.launch.network.dirName, walletId, txids: [txid] });
}

export function receiveAddress(wallet: FixtureWallet, index: number, label: string | null): AddressInfo {
  const seed = parseInt(wallet.summary.walletId.slice(0, 6), 16) + index * 7919;
  return {
    address: makeIds(prng(seed)).address(),
    chain: "receiving",
    index,
    derivationPath: `m/44'/1'/0'/0/${index}`,
    used: false,
    label,
    balance: 0,
    txCount: 0,
  };
}

/** Whether the wallet owns `address`: a coin's, or a receiving address it issued. */
export function owns(wallet: FixtureWallet, address: string): boolean {
  if (wallet.coins.some((u) => u.address === address)) return true;
  for (let i = 0; i <= wallet.receive.issued; i++) if (receiveAddress(wallet, i, null).address === address) return true;
  return false;
}

/** Issues the next receiving address, up to the gap limit. */
function issueAddress(wallet: FixtureWallet, label: string | null): AddressInfo {
  if (wallet.receive.issued - wallet.receive.firstUnused + 1 >= GAP_LIMIT) throw fail("gap_limit", "gap limit reached");
  wallet.receive.issued += 1;
  return receiveAddress(wallet, wallet.receive.issued, label);
}

function changed({ world, emit }: Ctx, wallet: FixtureWallet, txids: string[]) {
  const network = world.launch.network.dirName;
  emit({ kind: "balances", network, walletId: wallet.summary.walletId, balances: wallet.summary.balances });
  emit({ kind: "historyChanged", network, walletId: wallet.summary.walletId, txids });
}

/** Moves the Dash wallet's balance by `delta` duffs, as a lock's coins leave it or a move back to it
 * arrives, and says so as the engine's balances event does. */
export function moveCoreBalance(ctx: Ctx, walletId: string, delta: number, bucket: "confirmed" | "unconfirmed" = "confirmed") {
  const w = ctx.world.wallets.find((x) => x.summary.walletId === walletId);
  if (!w) return;
  moveBalance(w, delta, bucket);
  ctx.emit({ kind: "balances", network: ctx.world.launch.network.dirName, walletId, balances: w.summary.balances });
}

function moveBalance(wallet: FixtureWallet, delta: number, bucket: "confirmed" | "unconfirmed" = "confirmed") {
  const b = wallet.summary.balances;
  if (!b) return;
  wallet.summary = { ...wallet.summary, balances: { ...b, [bucket]: b[bucket] + delta, total: b.total + delta } };
}

export function sendHandlers({ wallet, paymentGrant, useGrant, checkContact, chargeLease, paymentLock, setPaymentLock, contactPaid }: SendDeps): Handlers {
  const draftOf = (w: World, h: number) => {
    const found = w.send.drafts[h];
    if (!found) throw unknownHandle(h);
    return found;
  };
  const preparedOf = (w: World, d: number, p: number) => {
    const found = w.send.prepared[p];
    if (!found || found.draft !== d) throw unknownHandle(p);
    return found;
  };
  /** Gives a prepared transaction's reserved inputs back and drops its handle. */
  const release = (w: World, p: number) => {
    const prep = w.send.prepared[p];
    if (!prep) return;
    for (const u of wallet(w, prep.walletId).coins)
      if (prep.summary.inputs.some((i) => sameOutpoint(i.outpoint, u.outpoint))) Object.assign(u, { reserved: false, spendable: isTrusted(u) });
    delete w.send.prepared[p];
  };
  /** The wallet records a transaction it handed to the network (once): its inputs are spent, its
   * change is a new coin, a row and the balance move. */
  const handOver = (ctx: Ctx, prep: Prepared) => {
    const s = prep.summary;
    prep.handedOver = true;
    if (ctx.world.send.sent[s.txid]) return;
    const w = wallet(ctx.world, prep.walletId);
    const spent = w.coins.filter((u) => s.inputs.some((i) => sameOutpoint(i.outpoint, u.outpoint)));
    w.coins = w.coins.filter((u) => !spent.includes(u));
    const changeOut = s.outputs.findIndex((o) => o.isChange && o.isMine);
    const change: OutPoint | null = changeOut < 0 ? null : { txid: s.txid, vout: changeOut };
    if (change)
      w.coins.push({
        ...spent[0],
        outpoint: change,
        address: s.outputs[changeOut].address!,
        amount: s.outputs[changeOut].amount,
        confirmations: 0,
        blockHeight: null,
        timestamp: secs(FIXTURE_NOW),
        // The fixture's network InstantSend-locks it at once, so it can pay again.
        instantLocked: true,
        chainLocked: false,
        reserved: false,
        label: null,
        isChange: true,
        // Automatic change always goes to an ordinary account, whatever coin paid.
        coinjoinDenominated: false,
        coinjoinRounds: null,
        spendable: true,
        assetLockSpendable: true,
        pendingUnproven: false,
        dustLocked: false, masternodeHeld: false, receivedUnconfirmed: false,
      });
    const row: TxRow = {
      txid: s.txid,
      recordIndex: 0,
      txType: "sendToAddress",
      category: "sent",
      status: { kind: "unconfirmed", confirmations: 0, instantLocked: false, chainLocked: false, maturesIn: null },
      timestamp: secs(FIXTURE_NOW),
      blockHeight: null,
      amount: -s.totalDebit,
      fee: s.fee,
      address: prep.recipient.address,
      label: prep.recipient.label,
      countsTowardBalance: true,
      involvesWatchOnly: false,
      ...(prep.contact && { counterparty: contactPaid(ctx, prep.walletId, prep.contact, s.txid, s.totalSent) }),
    };
    w.rows = [row, ...w.rows];
    moveBalance(w, -s.totalDebit);
    ctx.world.send.sent[s.txid] = { walletId: prep.walletId, spent, change };
    changed(ctx, w, [s.txid]);
    // Credit any other open wallet in the session that owns a paid non-change output,
    // and rotate its current receive address so repeated wallet-to-wallet sends use fresh addresses.
    for (const [vout, out] of s.outputs.entries()) {
      if (out.isChange || !out.address) continue;
      const dest = out.address;
      const recv = ctx.world.wallets.find(
        (other) =>
          other.summary.walletId !== prep.walletId &&
          (receiveAddress(other, other.receive.firstUnused, null).address === dest || owns(other, dest)),
      );
      if (!recv) continue;
      recv.coins.push({
        outpoint: { txid: s.txid, vout },
        address: dest,
        amount: out.amount,
        confirmations: 0,
        blockHeight: null,
        timestamp: secs(FIXTURE_NOW),
        instantLocked: true,
        chainLocked: false,
        isCoinbase: false,
        isChange: false,
        coinjoinDenominated: false,
        coinjoinRounds: null,
        coinjoinAccount: false,
        userLocked: false,
        reserved: false,
        label: null,
        spendable: true,
        assetLockSpendable: true,
        excluded: null,
        pendingUnproven: false,
        dustLocked: false, masternodeHeld: false, receivedUnconfirmed: false,
      });
      recv.rows = [
        {
          txid: s.txid,
          recordIndex: 0,
          txType: "recvWithAddress",
          category: "received",
          status: { kind: "unconfirmed", confirmations: 0, instantLocked: false, chainLocked: false, maturesIn: null },
          timestamp: secs(FIXTURE_NOW),
          blockHeight: null,
          amount: out.amount,
          fee: null,
          address: dest,
          label: null,
          countsTowardBalance: true,
          involvesWatchOnly: recv.summary.watchOnly,
        },
        ...recv.rows,
      ];
      if (receiveAddress(recv, recv.receive.firstUnused, null).address === dest) {
        recv.receive.firstUnused += 1;
        recv.receive.issued = Math.max(recv.receive.issued, recv.receive.firstUnused);
      }
      moveBalance(recv, out.amount);
      changed(ctx, recv, [s.txid]);
    }
  };
  const set = (w: World, h: number, patch: Partial<Draft>) => {
    w.send.drafts[h] = { ...draftOf(w, h), ...patch };
    return null;
  };
  /** The pair's DIP-15 indexes. */
  const indexesOf = (w: World, walletId: string, r: Pair) => (w.send.contactIndex[pairKey(walletId, r)] ??= { next: 0, reserved: null });

  return {
    fee_policy: () => feePolicy(),
    classify_address: ({ network, text }) => classifyAddress(network, text),
    parse_amount: ({ text, unit }) => parseAmount(text, unit),
    build_payment_uri: ({ address, amount, label, message, user }) => paymentUri(address, amount, label, message, user),
    qr_matrix: ({ text }) => qrMatrix(text),
    payment_authentication: (_, { world }) => world.paymentAuth,

    utxos: ({ walletId, filter }, { world }) =>
      rescanHeld(world) ??
      wallet(world, walletId).coins
        .filter(
          (u) =>
            (filter.includeLocked || !u.userLocked) &&
            (!filter.fullyMixedOnly || isFullyMixed(u)) &&
            (filter.minConfirmations === null || u.confirmations >= filter.minConfirmations),
        )
        .map((coin) => ({
          ...coin,
          spendable: coin.spendable || isFreeUnconfirmed(coin),
          assetLockSpendable: paysALock(coin),
          coinjoinAccount: onCoinJoinAccount(world, coin),
          receivedUnconfirmed: isReceivedUnconfirmed(wallet(world, walletId), coin),
        })),
    coin_selection_summary: ({ walletId, outpoints, payment, recipients, changeAddress, fee, allChangeToFee }, { world }) => {
      checkRate(fee);
      const coins = wallet(world, walletId).coins;
      const found = outpoints.map((o) => coins.find((u) => sameOutpoint(u.outpoint, o) && (!payment || paymentMayChoose(world, u))));
      const usable = found.filter((u): u is Utxo => !!u);
      const amount = usable.reduce((n, u) => n + u.amount, 0);
      const pay = recipients.reduce((n, r) => n + r.amount, 0);
      const unavailable = outpoints.filter((_, i) => !found[i]);
      // As fees.rs `summarize`: no coin, no transaction.
      if (usable.length === 0)
        return { quantity: 0, amount: 0, bytes: 0, fee: 0, afterFee: 0, change: 0, changeToFee: false, insufficientFunds: pay > 0, refusal: null, feeTolerancePerInput: 0, unavailable };
      const subtract = recipients.some((r) => r.subtractFee);
      const network = world.launch.network.dirName;
      const sized = (outputs: number, change: boolean) => {
        const bytes = sizeOf(usable.length, outputs) - smallerBy(network, [...recipients.map((r) => r.address), change ? changeAddress : null]);
        return { bytes, fee: feeFor(bytes, rateOf(fee)) };
      };
      // Before an amount: a payment and its change are assumed, and no change is said.
      const outputs = pay === 0 ? Math.max(2, recipients.length + 1) : recipients.length;
      const [without, withChange] = [sized(outputs, pay === 0), sized(outputs + 1, true)];
      const left = pay === 0 ? without.fee : amount - pay;
      // A recipient that pays the fee leaves all of the rest as change (plan.rs).
      const change = left - (subtract ? 0 : withChange.fee);
      const wouldMakeChange = pay > 0 && !allChangeToFee && change > dustOf(network, changeAddress);
      // As plan.rs: more coins than one transaction takes, once they cover the amount.
      const tooMany = pay > 0 && left >= 0 && usable.length > MAX_INPUTS;
      const insufficientFunds = !tooMany && left < (subtract ? 0 : without.fee);
      const share = wouldMakeChange ? withChange.fee : Math.max(0, without.fee - left);
      const paid = paidAmounts(recipients.map((r) => ({ amount: r.amount, subtractFeeFromAmount: r.subtractFee })), share);
      const refusal = tooMany ? "txTooLarge" : insufficientFunds || pay === 0 ? null : recipients.some((r, i) => r.subtractFee && paid[i] < dustOf(network, r.address)) ? "tooSmallAfterFee" : null;
      const makesChange = wouldMakeChange && refusal === null;
      const bytes = makesChange ? withChange.bytes : without.bytes;
      const txFee = makesChange ? withChange.fee : refusal ? without.fee : Math.max(left, without.fee);
      return {
        quantity: usable.length,
        amount,
        bytes,
        fee: txFee,
        afterFee: Math.max(0, amount - txFee),
        change: makesChange ? change : 0,
        changeToFee: !makesChange && refusal === null && left > without.fee,
        insufficientFunds,
        refusal,
        feeTolerancePerInput: feeFor(148, rateOf(fee)),
        unavailable,
      };
    },
    max_spendable: ({ walletId, source, fee }, { world }) => maxSpendable(world, wallet(world, walletId), source, fee),

    new_tx_draft: ({ walletId }, { world }) => {
      wallet(world, walletId);
      const h = ++world.send.handles;
      world.send.drafts[h] = { walletId, recipients: [], contact: null, source: { kind: "any" }, fee: { kind: "recommended", targetBlocks: 6 }, change: { kind: "auto" } };
      return h;
    },
    // A transaction that may be on the network keeps its inputs; its handle goes with the draft.
    close_draft: ({ draft }, { world }) => {
      if (!world.send.drafts[draft]) return false;
      for (const [p, prep] of Object.entries(world.send.prepared))
        if (prep.draft === draft) prep.handedOver ? delete world.send.prepared[Number(p)] : release(world, Number(p));
      delete world.send.drafts[draft];
      return true;
    },
    draft_set_recipients: ({ draft, recipients, payee, acceptEarlier }, { world }) => set(world, draft, { recipients, contact: null, payee, acceptEarlier }),
    // TxDraft::set_contact_recipient (DP3-01 D1, D2): the contact checks, the amount among them
    // as `set_recipients` checks it; the contact becomes the only recipient, planned with a
    // placeholder of a DIP-15 address's size (D3).
    draft_set_contact_recipient: ({ draft, recipient, payee, acceptEarlier }, { world }) => {
      const d = draftOf(world, draft);
      checkContact(world, d.walletId, recipient, "draft", () => {
        if (recipient.amount <= 0 || recipient.amount > MAX_MONEY) throw fail("send.invalid_amount", "invalid amount", { kind: "recipient", index: 0 });
        if (recipient.amount < DUST) throw fail("send.dust_amount", "dust amount", { kind: "recipient", index: 0 });
      });
      const placeholder: Recipient = {
        address: contactAddress(d.walletId, recipient, -1),
        amount: recipient.amount,
        subtractFeeFromAmount: recipient.subtractFee,
        label: null,
        message: recipient.note,
      };
      return set(world, draft, { recipients: [placeholder], contact: recipient, payee, acceptEarlier });
    },
    draft_set_source: ({ draft, source }, { world }) => set(world, draft, { source }),
    draft_set_fee: ({ draft, fee }, { world }) => set(world, draft, { fee }),
    draft_set_change: ({ draft, change }, { world }) => set(world, draft, { change }),
    draft_estimate: ({ draft }, { world }) => {
      const d = draftOf(world, draft);
      if (d.contact) checkContact(world, d.walletId, d.contact, "draft");
      const { inputs, amounts: __, ...estimate } = build(world, wallet(world, d.walletId), d);
      return { ...estimate, earlier: d.acceptEarlier === null ? [] : abandonedOf(world, payees(d), d.payee, spentBy(inputs)) };
    },
    // dash-qt "Create Unsigned" (QT-077): the draft's plan as a PSBT the PSBT tab can analyze,
    // sign and broadcast (tools.ts); nothing is signed or reserved.
    draft_create_unsigned: ({ draft }, { world }) => {
      const d = draftOf(world, draft);
      if (d.acceptEarlier !== null) admitPayee(world, d.payee, d.acceptEarlier, payees(d));
      const w = wallet(world, d.walletId);
      const built = build(world, w, d);
      const change = d.change.kind === "address" ? d.change.address : receiveAddress(w, 2000 + draft, null).address;
      const psbt = btoa(`psbt\xffdraft-${draft}`);
      const outputs = [
        ...d.recipients.map((r, i) => ({ address: r.address, amount: built.amounts[i], isMine: owns(w, r.address) })),
        ...(built.change === null ? [] : [{ address: change, amount: built.change, isMine: d.change.kind === "auto" || owns(w, change) }]),
      ];
      const tx = JSON.stringify([built.inputs, outputs.map((o) => [o.address, o.amount])]);
      d.payment = { tx, recipients: d.recipients };
      world.tools.psbts[psbt] = {
        outputs,
        fee: built.fee,
        inputs: built.inputs.length,
        signedInputs: 0,
        signer: d.walletId,
        tx,
      };
      return psbt;
    },

    // The `payment` grant is for this draft's payment and caps what leaves the wallet: the outputs it does not own (recipients, a
    // foreign change address) plus the fee. The plan is checked before the grant, as the engine.
    // A contact payment (DP3-01 D4) checks the contact again first, takes a lease id too, and
    // only once the grant is charged reserves the contact's address (reused until handed out).
    draft_prepare: ({ draft, grantId }, ctx) => {
      const { world } = ctx;
      const d = draftOf(world, draft);
      const w = wallet(world, d.walletId);
      // The engine refuses a wallet without keys when signing, not before: its estimate and
      // Create Unsigned work (dw-engine `prepare_inner`).
      if (w.summary.watchOnly) throw fail("send.watch_only", "the wallet has no keys");
      if (d.contact) checkContact(world, d.walletId, d.contact, "prepare");
      refuseRescan(world);
      const built = build(world, w, d);
      if (d.acceptEarlier !== null) admitPayee(world, d.payee, d.acceptEarlier, payees(d), spentBy(built.inputs));
      const h = world.send.handles + 1;
      const recipient = d.recipients[0];
      const changeAddress = d.change.kind === "address" ? d.change.address : receiveAddress(w, 1000 + h, null).address;
      const outputs = [
        ...d.recipients.map((r, i) => ({ address: r.address, amount: built.amounts[i], isChange: false, label: r.label, isMine: !d.contact && owns(w, r.address) })),
        ...(built.change === null ? [] : [{ address: changeAddress, amount: built.change, isChange: true, label: null, isMine: d.change.kind === "auto" || owns(w, changeAddress) }]),
      ];
      const externalSent = outputs.filter((o) => !o.isMine).reduce((n, o) => n + o.amount, 0);
      const debit = externalSent + built.fee;
      // A lease is charged here (its refusal thrown); a vault grant is checked below.
      const leased = d.contact !== null && chargeLease(ctx, d.walletId, grantId, debit, termsOf(d, built.amounts));
      if (!leased) {
        const grant = paymentGrant(world, grantId, d.walletId);
        if (!grant || grant.pays !== termsOf(d, built.amounts)) throw fail("send.grant_invalid", "grant invalid");
        const cap = grant.grant.purpose.kind === "payment" ? grant.grant.purpose.maxDuffs : 0;
        useGrant(world, grantId);
        if (debit > cap) throw fail("send.grant_exceeded", "grant exceeded", { kind: "spendCap", maxDuffs: cap, outflow: debit });
      }
      if (d.contact) {
        const index = indexesOf(world, d.walletId, d.contact);
        if (index.reserved === null) index.reserved = index.next++;
        outputs[0].address = contactAddress(d.walletId, d.contact, index.reserved);
      }
      for (const u of built.inputs) Object.assign(u, { reserved: true, spendable: false });
      world.send.handles = h;
      const summary: PreparedTxSummary = {
        txid: `5e17${h.toString(16).padStart(4, "0")}`.repeat(8),
        fee: built.fee,
        feeRatePerKb: rateOf(d.fee),
        sizeBytes: built.sizeBytes,
        inputs: built.inputs.map((u) => ({ outpoint: u.outpoint, address: u.address, amount: u.amount })),
        outputs: d.swapMemo ? [...outputs, { address: null, amount: 0, isChange: false, label: null, isMine: false }] : outputs,
        totalSent: built.totalSent,
        totalDebit: debit,
        externalSent,
        waitsForIncoming: built.waitsForIncoming,
        spendsFullyMixed: built.spendsFullyMixed,
      };
      const paid = { ...recipient, address: outputs[0].address };
      world.send.prepared[h] = { draft, walletId: d.walletId, summary, recipient: paid, contact: d.contact, handedOver: false };
      return { handle: h, summary };
    },

    // E0-13 D8: accepted or released, the handle is dropped; after `broadcast_unknown` it stays.
    // Only a first attempt is released: once unknown, a failure stays unknown. The wallet records
    // the transaction when it is handed over, whatever the outcome.
    draft_broadcast: ({ draft, prepared }, ctx) => {
      const { world } = ctx;
      const prep = preparedOf(world, draft, prepared);
      const mode = world.send.broadcast;
      const pay = prep.contact;
      // A first broadcast to a contact another payment holds is refused (DP3-01 D8, D23).
      const lock = pay && paymentLock(world, prep.walletId, pay);
      if (lock && !prep.handedOver && lock.txid !== prep.summary.txid) throw fail("contact.payment_locked", "contact payment locked", { kind: "txid", txid: lock.txid });
      if (mode === "noPeers" || mode === "rejected") {
        if (prep.handedOver) throw fail("send.broadcast_unknown", "no answer from the network");
        // Never on the network: the contact keeps its reserved address (D7).
        release(world, prepared);
        throw mode === "noPeers"
          ? fail("send.no_peers", "no peers")
          : fail("send.broadcast_rejected", "rejected", { kind: "reason", reason: "bad-txns-inputs-missingorspent" });
      }
      handOver(ctx, prep);
      // Handed out: the next payment to the contact takes a new address.
      if (pay) indexesOf(world, prep.walletId, pay).reserved = null;
      if (mode === "unknown") {
        if (pay && !lock) setPaymentLock(ctx, prep.walletId, pay, { txid: prep.summary.txid, since: secs(FIXTURE_NOW), source: "core", reference: prep.summary.txid });
        throw fail("send.broadcast_unknown", "no answer from the network");
      }
      if (pay && lock) setPaymentLock(ctx, prep.walletId, pay, null);
      delete world.send.prepared[prepared];
      return { txid: prep.summary.txid };
    },
    draft_waits: ({ draft, waits }, { world }) => {
      if (!world.send.drafts[draft]) throw fail("app.unknown_handle", "unknown handle");
      if (waits) refuseUnsynced(world, "payment");
      world.paymentWaits = waits ? draft : null;
      return null;
    },
    draft_abandon: ({ draft, prepared }, { world }) => {
      if (preparedOf(world, draft, prepared).handedOver) throw fail("send.prepared_tx_spent", "the transaction may be on the network");
      release(world, prepared);
      return null;
    },

    // The transaction actions (QT-105) and the detail sheet's extras.
    tx_detail_extras: ({ walletId, txid }, { world }) => {
      const row = rowOf(wallet(world, walletId), txid);
      const d = txDetails(row);
      const extras: TxDetailExtrasInfo = {
        txid,
        isCoinbase: row.txType === "generated",
        totalCredit: d.outputs.filter((o) => o.isMine).reduce((n, o) => n + (o.amount ?? 0), 0),
        totalDebit: world.send.debitUnknown.includes(txid) ? null : d.inputs.filter((i) => i.isMine).reduce((n, i) => n + (i.amount ?? 0), 0),
        inputsUnresolved: d.inputs.some((i) => !i.isMine),
        net: row.amount,
        maturesIn: row.status.maturesIn,
        inMempool: null,
        abandoned: row.status.kind === "abandoned",
        canAbandon:
          (abandonRefusal(row, world.send.unlocksExpired) === null && !world.send.lockAwaited.includes(txid) && !world.send.settledChildHidden.includes(txid) && !world.send.platformFundingHidden.includes(txid)) ||
          world.send.rescanFirst.includes(txid),
        canResend: resendRefusal(row) === null || (row.status.kind === "abandoned" && world.send.abandonedSweepChunks.includes(txid)),
        dustLockedOutputs: [],
        withheldOutputs: withheldCoins(wallet(world, walletId).coins, txid).map((u) => u.outpoint),
        checkingSpentCoins: world.send.checkingSpentCoins.includes(txid),
        lockAwaited: world.send.lockAwaited.includes(txid),
        lastAnnouncedAt: world.send.announced[txid] ?? null,
        restoreHeld: world.send.restoreHeld.includes(txid),
      };
      return extras;
    },
    abandon_transaction: ({ walletId, txid }, ctx) => {
      const w = wallet(ctx.world, walletId);
      const row = rowOf(w, txid);
      if (ctx.world.send.catchingUp) throw fail("rescan_in_progress", "a rescan is in progress");
      if (ctx.world.restored) throw refused("restored");
      if (ctx.world.send.rescanFirst.includes(txid)) throw refused("rescanFirst");
      if (ctx.world.send.recordUnreadable.includes(txid)) throw refused("recordUnreadable", walletId);
      if (ctx.world.send.lockAwaited.includes(txid)) throw refused("lockAwaited");
      if (ctx.world.send.settledChild.includes(txid) || ctx.world.send.settledChildHidden.includes(txid)) throw refused("settledDescendant");
      if (ctx.world.send.platformFunding.includes(txid) || ctx.world.send.platformFundingHidden.includes(txid)) throw refused("platformFunding");
      if (ctx.world.send.withSeller.includes(txid)) throw refused("withSeller");
      const refusal = abandonRefusal(row, ctx.world.send.unlocksExpired);
      if (refusal) throw refused(refusal);
      w.rows = w.rows.map((r) => (r.txid === txid ? { ...r, status: { ...r.status, kind: "abandoned" }, countsTowardBalance: false } : r));
      // A payment whose coin the engine withholds: its pending coin goes. The coins it spent come
      // back only once the engine's rescan finds them unspent, which the fixture doesn't run.
      const withheld = withheldCoins(w.coins, txid);
      if (withheld.length > 0) {
        w.coins = w.coins.filter((u) => !withheld.includes(u));
        const b = w.summary.balances;
        if (b) w.summary.balances = { ...b, withheld: b.withheld - withheld.reduce((n, u) => n + u.amount, 0) };
        changed(ctx, w, [txid]);
        return null;
      }
      const mine = ctx.world.send.sent[txid];
      if (mine) {
        const isChange = (u: Utxo) => !!mine.change && sameOutpoint(u.outpoint, mine.change);
        // A held change was counted as pending, not confirmed.
        for (const u of w.coins.filter((c) => isChange(c) && c.pendingUnproven)) {
          moveBalance(w, -u.amount, "unconfirmed");
          moveBalance(w, u.amount);
          const b = w.summary.balances;
          if (b && ctx.world.send.restoreHeld.includes(txid) && b.restoreHeld > 0) {
            w.summary.balances = { ...b, restoreHeld: Math.max(0, b.restoreHeld - u.amount) };
          }
        }
        w.coins = [...w.coins.filter((u) => !isChange(u)), ...mine.spent.map((u) => ({ ...u, reserved: false, spendable: isTrusted(u) }))];
        delete ctx.world.send.sent[txid];
        moveBalance(w, -row.amount);
      } else {
        // An incoming payment the wallet abandons: its outputs go, and so does its pending amount.
        w.coins = w.coins.filter((u) => u.outpoint.txid !== txid);
        moveBalance(w, -row.amount, row.status.instantLocked || row.status.confirmations > 0 ? "confirmed" : "unconfirmed");
      }
      // The wallet's own registration abandoned: the shared session's reserved coins are spendable again.
      for (const sh of ctx.world.shared.sessions) if (sh.txid === txid && sh.stage.kind === "sent" && sh.reserved.length > 0) {
        sh.abandonable = true;
        sh.abandonCharge = abandonFee(sh.reserved.length);
      }
      ctx.world.send.restoreHeld = ctx.world.send.restoreHeld.filter((t) => t !== txid);
      changed(ctx, w, [txid]);
      return null;
    },
    resend_transaction: ({ walletId, txid }, ctx) => {
      const { world } = ctx;
      if (world.restored) throw refused("restored");
      const w = wallet(world, walletId);
      const row = rowOf(w, txid);
      if (row.status.kind === "abandoned" && world.send.abandonedSweepChunks.includes(txid)) {
        world.send.abandonedSweepChunks = world.send.abandonedSweepChunks.filter((t) => t !== txid);
        w.rows = w.rows.map((r) => (r === row ? { ...r, status: { ...r.status, kind: "unconfirmed" } } : r));
        changed(ctx, w, [txid]);
      } else {
        const refusal = resendRefusal(row);
        if (refusal) throw refused(refusal);
        // A lock of an Add that Platform takes no more, offered before the version rose.
        if (world.pending.platform?.oldAddressesEnded && world.send.platformFundingHidden.includes(txid)) throw refused("platformFunding");
        if (world.pending.platform?.preCheck === "rulesUnsupported" && world.send.platformFundingHidden.includes(txid)) throw refused("platformRules");
      }
      world.send.announced[txid] = secs(FIXTURE_NOW);
      return null;
    },
    set_tx_label: ({ walletId, txid, label }, ctx) => {
      const w = wallet(ctx.world, walletId);
      rowOf(w, txid);
      const text = label?.trim() || null;
      w.rows = w.rows.map((r) => (r.txid === txid ? { ...r, label: text } : r));
      ctx.emit({ kind: "historyChanged", network: ctx.world.launch.network.dirName, walletId, txids: [txid] });
      return null;
    },

    // Home's last Shielded and Platform figures (dw-appdb `local:` setting `home.last_pools`): kept in
    // the fixture page's own storage, as the app keeps them across launches; none at all forgets them.
    home_pools: ({ walletId }, { world }) => {
      wallet(world, walletId);
      try {
        const raw = JSON.parse(localStorage.getItem(fixtureHomePoolsKey(world, walletId)) ?? "{}") as Partial<HomePools>;
        return { shielded: raw.shielded ?? null, platform: raw.platform ?? null };
      } catch {
        return { shielded: null, platform: null };
      }
    },
    set_home_pools: ({ walletId, pools }, { world }) => {
      wallet(world, walletId);
      try {
        if (pools.shielded === null && pools.platform === null) localStorage.removeItem(fixtureHomePoolsKey(world, walletId));
        else localStorage.setItem(fixtureHomePoolsKey(world, walletId), JSON.stringify(pools));
      } catch {
        // A fixture page without storage keeps nothing.
      }
      return null;
    },

    // Private notes and tax categories (dw-appdb `tx_notes`): any lower-case txid, a note trimmed,
    // a row with neither dropped; an import never replaces a stored note.
    tx_notes: ({ walletId }, { world }) => Object.values(wallet(world, walletId).notes ?? {}).sort((a, b) => (a.txid < b.txid ? -1 : 1)),
    set_tx_note: ({ walletId, txid, note }, { world }) => {
      writeNote(wallet(world, walletId), txid, { note: checkNote(note)?.trim() || null });
      return null;
    },
    set_tx_tax_category: ({ walletId, txid, category }, { world }) => {
      writeNote(wallet(world, walletId), txid, { category });
      return null;
    },
    import_tx_notes: ({ walletId, notes }, { world }) => {
      const w = wallet(world, walletId);
      for (const n of notes) {
        checkTxid(n.txid);
        checkNote(n.note);
      }
      return notes.map(({ txid, note }): TxNoteImportOutcome => {
        const text = note.trim();
        const stored = w.notes?.[txid]?.note ?? null;
        if (!text || stored === text) return "same";
        if (stored !== null) return "kept";
        writeNote(w, txid, { note: text });
        return "imported";
      });
    },

    // Receive: the first unused receiving address, fresh ones up to the gap limit, requests.
    current_receive_address: ({ walletId }, { world }) => {
      const w = wallet(world, walletId);
      return receiveAddress(w, w.receive.firstUnused, null);
    },
    next_receive_address: ({ walletId, label }, { world }) => issueAddress(wallet(world, walletId), label),
    create_receive_request: ({ walletId, amount, label, message, includeUsername, pool }, { world }) => {
      const w = wallet(world, walletId);
      const { platform, shielded } = world.pending;
      const platformOverride = experimentalOverride(world.settings.ui, world.launch.network.dirName, EXP.platformAddressSends);
      const platformOff = platformOverride !== undefined ? !platformOverride : world.launch.network.kind === "mainnet" && world.addressSendsOff === true;
      const shieldedOverride = experimentalOverride(world.settings.ui, world.launch.network.dirName, EXP.shieldedSpends);
      const shieldedSpendsOn = shieldedOverride !== undefined ? shieldedOverride : shielded?.spendsAvailable !== false;
      const available = {
        platform: () => !platformOff && !platform?.oldAddressesEnded && platform?.receive.address,
        shielded: () => shielded?.active && shieldedSpendsOn && (shielded.account ?? "bound") === "bound" && newShieldedAddress(shielded),
      };
      const address = pool === "dash" ? issueAddress(w, label).address : available[pool]();
      if (!address) throw fail("platform.unavailable", "Receive address unavailable");
      const request: ReceiveRequest = {
        pool,
        includeUsername: pool === "shielded" ? false : includeUsername,
        id: w.receive.nextRequest++,
        createdAt: secs(FIXTURE_NOW),
        address,
        amount,
        label,
        message,
        username: null,
        uri: "",
      };
      // Before it is stored: an amount out of range stores nothing, as the engine.
      const shown = withUsername(request, requestUsername(world, w, request.includeUsername));
      w.receive.requests = [request, ...w.receive.requests];
      return shown;
    },
    // The username is the current main name, not stored (DP3-03 D18).
    receive_requests: ({ walletId }, { world }) => {
      const w = wallet(world, walletId);
      return w.receive.requests.map((r) => withUsername(r, requestUsername(world, w, r.includeUsername)));
    },
    receive_username: ({ walletId }, { world }) => requestUsername(world, wallet(world, walletId)),
    username_in_requests: ({ walletId }, { world }) => wallet(world, walletId).receive.usernameInRequests,
    set_username_in_requests: ({ walletId, on }, { world }) => {
      wallet(world, walletId).receive.usernameInRequests = on;
      return null;
    },
    delete_receive_request: ({ walletId, requestId }, { world }) => {
      const w = wallet(world, walletId);
      if (!w.receive.requests.some((r) => r.id === requestId)) throw fail("request_not_found", `no request ${requestId}`);
      w.receive.requests = w.receive.requests.filter((r) => r.id !== requestId);
      return null;
    },
  };
}

const TXID = /^[0-9a-f]{64}$/;

function checkTxid(txid: string) {
  if (!TXID.test(txid)) throw fail("invalid_argument", `txid ${JSON.stringify(txid)} is not 64 lowercase hex`);
}

function checkNote(note: string | null): string | null {
  if (note !== null && [...note].length > 10_000) throw fail("invalid_argument", "a note is at most 10000 characters");
  return note;
}

function writeNote(w: FixtureWallet, txid: string, patch: Partial<Pick<TxNote, "note" | "category">>) {
  checkTxid(txid);
  const notes = (w.notes ??= {});
  const next: TxNote = { ...(notes[txid] ?? { txid, note: null, category: null }), ...patch, updatedAt: secs(FIXTURE_NOW) };
  if (next.note === null && next.category === null) delete notes[txid];
  else notes[txid] = next;
}
