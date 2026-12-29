// The moves into Shielded this session sent or finished, one record per move, for the screens that wait
// for Dash on its way there (transfer/shieldArriving.ts). It only watches: no move is sent, tried again
// or finished from here.

import type { ShieldOutcome, ShieldState } from "../api/generated/types";
import { creditsToDuffs } from "../api/pending";

export interface ShieldMove {
  /** This session's own number for it, in the order they started. */
  id: number;
  /** Its lock, `null` while a send runs and has not named it. */
  txid: string | null;
  /** What Shielded gains, the pool's fee out. */
  duffs: number;
  /** What of `duffs` no balance read shows yet. */
  left: number;
  /** `running`: its call is out; `sent`: the list of open locks says the rest; `refused`: Platform
   * refused it in the user's sheet, and it waits for a Finish. */
  state: "running" | "sent" | "landed" | "refused";
  /** When it came to this state (ms). */
  at: number;
  /** `landed`: when the first read that says no pass runs any more was asked for (ms). */
  passAt: number | null;
  /** When the read that shows the last of it was asked for (ms). */
  foundAt: number | null;
  /** Known only from its open lock: it may be the move of a send still out, which names its own later. */
  fromList: boolean;
}

/** A wallet's moves, and its Shielded balance as last read (duffs; `null`: not read yet). */
export interface ShieldArrivals {
  balance: number | null;
  moves: readonly ShieldMove[];
}

/** An open lock of the wallet's list: `waits` while it goes on by itself or at the user's Finish. */
export interface OpenShield {
  txid: string;
  duffs: number;
  waits: boolean;
  /** When it turns late (ms). */
  lateAt: number;
  /** Only the user's Finish goes on with it, late or not. */
  asks?: boolean;
}

/** A move is waited for this long after it came to its state. */
export const ARRIVING_MS = 20 * 60_000;

/** Kept out of a lock whose fee this session did not quote: above the pool's flat fee (0.0021 DASH). */
export const UNKNOWN_FEE_DUFFS = 300_000;
const gainOf = (lockDuffs: number) => Math.max(0, lockDuffs - UNKNOWN_FEE_DUFFS);

let started = 0;
const NONE: ShieldArrivals = { balance: null, moves: [] };
const wallets = new Map<string, ShieldArrivals>();
const listeners = new Set<() => void>();

export const shieldArrivals = (walletId: string): ShieldArrivals => wallets.get(walletId) ?? NONE;

export function onShieldArrivals(f: () => void): () => void {
  listeners.add(f);
  return () => listeners.delete(f);
}

function keep(walletId: string, next: Partial<ShieldArrivals>) {
  wallets.set(walletId, { ...shieldArrivals(walletId), ...next });
  for (const f of listeners) f();
}

const moveOf = (walletId: string, txid: string) => shieldArrivals(walletId).moves.find((m) => m.txid === txid);
const byId = (walletId: string, id: number) => shieldArrivals(walletId).moves.find((m) => m.id === id);

/** Brings the move `id` to `state` where it stands, as the only one of its lock; one that lands keeps what
 * was already found of it. */
function put(walletId: string, id: number, txid: string | null, state: ShieldMove["state"], duffs: number, fromList = false) {
  const { moves } = shieldArrivals(walletId);
  const was = byId(walletId, id);
  const { left, foundAt } = state === "landed" && was?.state === "running" ? was : { left: duffs, foundAt: null };
  const next: ShieldMove = { id, txid, duffs, left, state, at: Date.now(), passAt: null, foundAt, fromList };
  const others = moves.filter((m) => m.id === id || txid === null || m.txid !== txid);
  keep(walletId, { moves: was ? others.map((m) => (m === was ? next : m)) : [...others, next] });
}

const SENT_AS = { applied: "landed", proofWaiting: "sent", notApplied: "refused", consumptionUnknown: null } as const;

/** A send that gives Shielded `duffs` starts. Returns its end, with what it came to (`null`: refused or cancelled). */
export function shieldSending(walletId: string, duffs: number): (outcome: ShieldOutcome | null) => void {
  const id = ++started;
  put(walletId, id, null, "running", duffs);
  return (outcome) => {
    const state = outcome && SENT_AS[outcome.state.kind];
    if (state) put(walletId, id, outcome.txid, state, duffs);
    else keep(walletId, { moves: shieldArrivals(walletId).moves.filter((m) => m.id !== id) });
  };
}

/** What a finish came to: `null` when it was refused, cancelled or not run. */
export type FinishedAs = ShieldState["kind"] | null;

/** A finish of an open lock starts. Returns its end. */
export function shieldFinishing(walletId: string, lock: { txid: string; duffs: number; waits: boolean; checking: boolean }): (came: FinishedAs) => void {
  const { txid } = lock;
  const before = moveOf(walletId, txid);
  const id = before?.id ?? ++started;
  const fromList = before?.fromList ?? true;
  const duffs = before?.duffs ?? gainOf(lock.duffs);
  const waits = lock.waits && before?.state !== "refused";
  if (waits) put(walletId, id, txid, "running", duffs, fromList);
  return (came) => {
    // Its send, still out when this started, may have named the lock since: that record is the move's.
    const now = byId(walletId, id) ?? moveOf(walletId, txid) ?? { id, duffs, fromList, state: null };
    if (now.id !== id && now.state === "landed") return;
    const end = (state: "landed" | "sent") => put(walletId, now.id, txid, state, now.duffs, now.fromList);
    // One being checked may have landed long ago: the balance may hold it already.
    if (came === "applied" && !lock.checking) end("landed");
    // A refused one that got past the refusal is on its way again. The app does not try it by itself after
    // the user's own Finish: with its proof in, it waits for the user to finish it.
    else if ((waits && now.id === id) || (came === "proofWaiting" && !lock.checking)) end("sent");
  };
}

/** A Shielded read asked for at `takenAt` (ms): the full status, or the sync's alone, which has no balance.
 * A balance that rose is what was on its way, whoever sent it: it comes off the moves, oldest first, and
 * nothing read or spent later brings it back. */
export function shieldedRead(
  walletId: string,
  takenAt: number,
  read: { syncing: boolean; lastPassFailed: boolean; ready?: boolean; balance?: string; pendingShields?: readonly { txid: string }[] },
) {
  const before = shieldArrivals(walletId);
  const balance = read.ready && read.balance !== undefined ? creditsToDuffs(read.balance) : null;
  let rise = balance === null ? 0 : Math.max(0, balance - (before.balance ?? 0));
  const moves = before.moves.flatMap((m): ShieldMove[] => {
    // Out of the list since it was sent: another way finished it.
    if (m.state === "sent" && takenAt > m.at && read.pendingShields?.every((s) => s.txid !== m.txid)) return [];
    if ((m.state !== "running" && m.state !== "landed") || m.left === 0) return [m];
    const over = m.state === "landed" && takenAt > m.at && !read.syncing && !read.lastPassFailed;
    const passAt = m.passAt ?? (over ? takenAt : null);
    // After its pass the balance holds it, also where a payment meanwhile hides the rise.
    const left = balance !== null && passAt !== null && takenAt >= passAt ? 0 : Math.max(0, m.left - rise);
    rise = Math.max(0, rise - m.left);
    return left === m.left && passAt === m.passAt ? [m] : [{ ...m, left, passAt, foundAt: left === 0 ? takenAt : null }];
  });
  const moved = moves.length !== before.moves.length || moves.some((m, i) => m !== before.moves[i]);
  if (moved || (balance !== null && balance !== before.balance)) keep(walletId, { moves, balance: balance ?? before.balance });
}

export function forgetShieldMoves() {
  if (wallets.size === 0) return;
  wallets.clear();
  for (const f of listeners) f();
}

/** What is on its way to Shielded beyond `shown`, the balance on screen (`null`: nothing is). Once it was
 * found it adds nothing, and still waits for a quote asked for after that. `until` (ms): when this changes
 * by time alone. `unread`: its pass ended, and no balance was read since. `duffs` leaves out what waits for the
 * user's Finish; `toFinish` is both together, `null` when nothing waits for one. */
export function arrivingShields(
  { balance, moves }: ShieldArrivals,
  open: readonly OpenShield[],
  /** `quoteAt`: when the quote on screen was asked for (ms). */
  { now, quoteAt, shown }: { now: number; quoteAt: number; shown: number | null },
): { duffs: number | null; toFinish: number | null; until: number; unread: boolean } {
  let left: number | null = null;
  let until = Infinity;
  let unread = false;
  const count = (more: number, end: number) => {
    left = (left ?? 0) + more;
    until = Math.min(until, end);
  };
  const named = moves.every((m) => m.txid !== null);
  // A lock listed beside a send still out may be that send's: only the send is counted.
  const maybeSent = (m: ShieldMove) => m.fromList && moves.some((o) => o.txid === null && o.id < m.id);
  let asked: number | null = null;
  const asking = new Set<string>();
  for (const l of open) {
    if (!l.asks) continue;
    const m = moves.find((o) => o.txid === l.txid);
    // One the user is finishing now, or that landed, is on its way: counted below.
    if (m ? m.state === "running" || m.state === "landed" || maybeSent(m) : !named) continue;
    asking.add(l.txid);
    asked = (asked ?? 0) + (m?.duffs ?? gainOf(l.duffs));
  }
  for (const m of moves) {
    if (m.txid !== null && asking.has(m.txid)) continue;
    if (maybeSent(m)) continue;
    const end = m.at + ARRIVING_MS;
    if (m.state === "refused" || now >= end) continue;
    const listed = m.state === "sent" ? open.find((l) => l.txid === m.txid) : undefined;
    if (listed && !listed.waits) continue;
    if (m.foundAt === null || m.state === "running" || quoteAt < m.foundAt) count(m.left, listed ? Math.min(listed.lateAt, end) : end);
    if (m.state === "landed" && m.left > 0 && m.passAt !== null) unread = true;
  }
  // The engine takes no second send while one is open: a lock listed beside a running send is that send's.
  if (named)
    for (const l of open) if (l.waits && !asking.has(l.txid) && moves.every((m) => m.txid !== l.txid)) count(gainOf(l.duffs), l.lateAt);
  // The balance on screen may be older or newer than the one last read: both sides count from that one.
  const lacks = (more: number) => (balance === null || shown === null ? more : Math.max(0, balance + more - shown));
  return { duffs: left === null ? null : lacks(left), toFinish: asked === null ? null : lacks((left ?? 0) + asked), until, unread };
}
