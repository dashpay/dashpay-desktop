// A Sell swap's reviewed quote and its one deposit. Review pins the quote it opened with: the
// confirm sheet and the signed deposit come from that pin, and a quote fetched later never
// replaces it. dw-app saves the order before it sends the deposit; once the deposit is
// broadcast, nothing pays it again.

import type { Backend } from "../api/backend";
import type { AppError, BroadcastOutcome, DexAsset, DexOrder, DexQuote } from "../api/generated/types";
import { refusedWhileLocked } from "../api/lockGate";
import { firstBroadcastNotSent } from "../screens/pay/model";
import { sameAssetId } from "./picker";

export function dashStringToDuffs(text: string): number | null {
  const s = text.trim();
  if (!/^\d+(?:\.\d{0,8})?$/.test(s)) return null;
  const [whole, frac = ""] = s.split(".");
  const padded = (frac + "00000000").slice(0, 8);
  const val = Number(whole) * 100_000_000 + Number(padded);
  return Number.isSafeInteger(val) && val > 0 ? val : null;
}

export interface ReviewedSell {
  /** What Review shows. */
  quote: DexQuote;
  depositAddress: string;
  amountDuffs: number;
  memo: string | null;
  expiresAt: number;
  toAddress: string;
}

/** The quote Review opened with, or `null` when it cannot be paid as shown. */
export function reviewSell(quote: DexQuote | null | undefined, asset: DexAsset | null, toAddress: string): ReviewedSell | null {
  if (!quote || !asset || quote.direction !== "sell" || !sameAssetId(quote.assetId, asset.id)) return null;
  const amountDuffs = dashStringToDuffs(quote.fromAmount);
  const depositAddress = quote.depositAddress?.trim();
  if (!depositAddress || amountDuffs === null || quote.expiresAt === null) return null;
  return {
    quote,
    depositAddress,
    amountDuffs,
    memo: quote.depositMemo?.trim() || null,
    expiresAt: quote.expiresAt,
    toAddress: toAddress.trim(),
  };
}

/** The quote to show and sign: the pinned one; a fresh quote pins only when none is. */
export function pinReviewed(pinned: ReviewedSell | null, fresh: DexQuote | null | undefined, asset: DexAsset | null, toAddress: string): ReviewedSell | null {
  return pinned ?? reviewSell(fresh, asset, toAddress);
}

export function sellKey(r: ReviewedSell): string {
  return [r.depositAddress, r.amountDuffs, r.memo ?? "", r.expiresAt].join("\n");
}

/** `sent`: the deposit may have reached the network. */
export type SellMode = { kind: "order"; orderId: string } | { kind: "sent"; txid: string };

/** The order dw-app saved for a deposit before it was sent: its transaction names it. */
export const sentOrder = (txid: string): SellMode => ({ kind: "order", orderId: txid });

/** The kept order list once the network took `txid`: a read made while it was being sent still has it waiting. */
export const withSent = (orders: DexOrder[] | undefined, txid: string) =>
  orders?.map((o): DexOrder => (o.id === txid && o.status === "awaitingDeposit" ? { ...o, status: "pending" } : o));

/** What a closed result sheet reported for the deposit. */
export type SellResult = { kind: "sent" | "unknown"; txid: string } | { kind: "failed" };

/** Where the flow goes when the result sheet closes: back to Review (`null`) only when the deposit
 * never left. One that may have reached the network leaves Review, so no new quote is paid. */
export function modeAfterResult(sent: string | null, result: SellResult): SellMode | null {
  if (sent) return sentOrder(sent);
  if (result.kind === "failed") return null;
  return result.kind === "sent" ? sentOrder(result.txid) : { kind: "sent", txid: result.txid };
}

const ALREADY_SENT: AppError = { code: "send.cancelled", message: "This swap was already sent. Its deposit address must not be paid again.", data: null };
export const SWAP_DRAFT_CLOSED: AppError = { code: "send.cancelled", message: "The swap draft is not ready.", data: null };

/** Quotes whose deposit this window broadcast or is broadcasting. */
const sentQuotes = new Set<string>();

/** `inFlight`: its broadcast has not answered yet. */
export type UnsettledSell = Extract<SellMode, { kind: "sent" }> & { inFlight: boolean };

/** Per wallet, by txid: deposits handed to the broadcast whose outcome is not known, or not yet
 * read. Swap shows the oldest in place of its portal, whatever page sent it (a lock or a
 * navigation unmounts that page while the broadcast runs on). */
const unsettled = new Map<string, readonly UnsettledSell[]>();
const pending = new Map<string, SellDeposit>();
const listeners = new Set<() => void>();

function keepUnsettled(walletId: string, update: (list: readonly UnsettledSell[]) => readonly UnsettledSell[]) {
  const list = update(unsettled.get(walletId) ?? []);
  if (list.length > 0) unsettled.set(walletId, list);
  else unsettled.delete(walletId);
  listeners.forEach((l) => l());
}

const putUnsettled = (walletId: string, entry: UnsettledSell) =>
  keepUnsettled(walletId, (list) => {
    const i = list.findIndex((e) => e.txid === entry.txid);
    return i < 0 ? [...list, entry] : list.map((e, j) => (j === i ? entry : e));
  });

const dropUnsettled = (walletId: string, txid: string) => keepUnsettled(walletId, (list) => list.filter((e) => e.txid !== txid));

export const subscribeSellDeposits = (listener: () => void) => {
  listeners.add(listener);
  return () => void listeners.delete(listener);
};

export const sellDepositPending = (walletId: string): boolean => pending.has(walletId);

/** The oldest deposit of `walletId` Swap must show before it offers another swap. */
export const unsettledSell = (walletId: string): UnsettledSell | null => unsettled.get(walletId)?.[0] ?? null;

/** The page of the deposit `txid` was read. */
export const acknowledgeSell = (walletId: string, txid: string) => dropUnsettled(walletId, txid);

/** The deposit of one reviewed quote: broadcast once at most. */
export class SellDeposit {
  readonly key: string;
  #sent: string | null = null;
  #lifetime: symbol | null = null;
  #draft: Promise<number> | null = null;
  #queue: Promise<unknown> = Promise.resolve();

  constructor(
    private readonly api: Pick<Backend, "dexSellBroadcast">,
    private readonly walletId: string,
    readonly reviewed: ReviewedSell,
    private readonly onSent: (txid: string) => void,
  ) {
    this.key = sellKey(reviewed);
  }

  get sent(): string | null {
    return this.#sent;
  }

  get active(): boolean {
    return this.#lifetime !== null;
  }

  activate(): void {
    this.#lifetime = Symbol();
  }

  beginPayment(): boolean {
    if (!this.active || pending.has(this.walletId) || unsettledSell(this.walletId)) return false;
    pending.set(this.walletId, this);
    listeners.forEach((l) => l());
    return true;
  }

  finishPayment(): void {
    if (pending.get(this.walletId) !== this) return;
    pending.delete(this.walletId);
    listeners.forEach((l) => l());
  }

  retire(): Promise<number> | null {
    this.#lifetime = null;
    const pending = this.#draft;
    this.#draft = null;
    return pending;
  }

  withDraft<T>(
    create: (reviewed: ReviewedSell) => Promise<number>,
    locked: () => boolean,
    job: (handle: number) => Promise<T>,
  ): Promise<T> {
    const lifetime = this.#lifetime;
    if (!lifetime) return Promise.reject(SWAP_DRAFT_CLOSED);
    const checkActive = () => {
      if (this.#lifetime !== lifetime || locked()) throw SWAP_DRAFT_CLOSED;
    };
    const run = this.#queue.then(async () => {
      checkActive();
      this.refuseIfSent();
      const pending = this.#draft ??= create(this.reviewed);
      const handle = await pending.catch((e: unknown) => {
        if (this.#draft === pending) this.#draft = null;
        throw e;
      });
      checkActive();
      return job(handle);
    });
    this.#queue = run.catch(() => undefined);
    return run;
  }

  /** Refuses signing once this quote's deposit was broadcast or is being broadcast. */
  refuseIfSent(): void {
    if (this.#sent || sentQuotes.has(this.key)) throw ALREADY_SENT;
  }

  /** `txid`: the prepared transaction's. `retry`: the same prepared transaction again, after an
   * unknown outcome. */
  async broadcast(draft: number, prepared: number, txid: string, retry = false): Promise<BroadcastOutcome> {
    if (this.#sent || (!retry && sentQuotes.has(this.key))) throw ALREADY_SENT;
    if (!txid) throw { code: "invalid_argument", message: "The swap deposit names no transaction.", data: null } satisfies AppError;
    sentQuotes.add(this.key);
    putUnsettled(this.walletId, { kind: "sent", txid, inFlight: true });
    let outcome: BroadcastOutcome;
    try {
      outcome = await this.api.dexSellBroadcast(draft, prepared);
    } catch (e) {
      if (!retry && notSent(e)) {
        sentQuotes.delete(this.key);
        dropUnsettled(this.walletId, txid);
      } else putUnsettled(this.walletId, { kind: "sent", txid, inFlight: false });
      throw e;
    }
    this.#sent = outcome.txid;
    this.onSent(outcome.txid);
    dropUnsettled(this.walletId, txid);
    return outcome;
  }
}

/** A first broadcast's refusal after which the transaction never reached the network: what Pay's
 * result sheet reports as not sent, or the window locked before the broadcast was asked. */
function notSent(e: unknown): boolean {
  return firstBroadcastNotSent(e) || refusedWhileLocked(e);
}
