// dw-fixture-module: never in a production build (vite.config.ts, noFixtureModules).
// The sample wallet's chain data: the data of docs/design/ux/home-*.png plus a month of
// history. Deterministic (seeded PRNG, fixed clock), so screenshots and element boxes are
// comparable across engines and runs.

import { COIN } from "../format/amount";
import type { Balances, AppError, CsvUnitName, HistoryRequest, HistoryRows, HistorySortName, SyncStatus, TxCategoryName, TxDetails, TxRow, TxPurpose, TxStatusInfo, TxStatusKindName, TxTypeName, WatchOnlyFilterName } from "../api/generated/types";

/** `default`: the reference wallet; `xss`: hostile labels and names (U6); `empty`: no history;
 * `large`: 10,000 transactions (paging and render cost). */
export type HistoryVariant = "default" | "xss" | "empty" | "large";

const MAX_LOCK_INPUTS = 50;

/** The fee of an asset lock that takes `inputs` coins whole, at 100 duffs a byte (dw-engine fees.rs `asset_lock_drain_fee`). */
export const drainFee = (inputs: number) => 100 * (81 + 149 * Math.min(inputs, MAX_LOCK_INPUTS));

/** What one more input adds to it. */
export const LOCK_INPUT_FEE = drainFee(1) - drainFee(0);

/** The most a lock of a fixed amount from one coin costs (`asset_lock_fee_bound`). */
export const LOCK_FEE_DUFFS = drainFee(1) + 18_200;

/** What `inputs` coins must leave for the library to make a lock of a fixed amount without change (`asset_lock_least_fee`). */
const leastFee = (inputs: number) => 100 * (81 + 148 * Math.min(inputs, MAX_LOCK_INPUTS));

/** What a lock of `duffs` takes of coins worth `amounts`, and the most it costs (`asset_lock_coins`): the fewest that pay
 * it, the largest first, and no more than they leave. `refusal`: they pay it, but are too many (`lock_inputs::too_many`). */
export function lockCoins(amounts: readonly number[], duffs: number): { inputs: number; feeDuffs: number; paid: boolean; refusal: string | null } {
  const sorted = [...amounts].sort((a, b) => b - a);
  let inputs = 0;
  let sum = 0;
  while (inputs < sorted.length && (inputs === 0 || sum < duffs + leastFee(inputs))) sum += sorted[inputs++];
  const paid = sum >= duffs + leastFee(inputs);
  const bound = drainFee(Math.max(1, inputs)) + 18_200;
  const refusal = paid && inputs > MAX_LOCK_INPUTS
    ? `this payment would use ${inputs} coins and at most ${MAX_LOCK_INPUTS} can be used: send Dash to your own wallet first to combine them, then try again`
    : null;
  return { inputs, feeDuffs: paid ? Math.min(bound, sum - duffs) : bound, paid, refusal };
}

/** Fixed "now": Tuesday 6 October 2026, 12:00 local time. */
export const FIXTURE_NOW = new Date(2026, 9, 6, 12, 0, 0);

export const XSS_PAYLOADS = {
  label: `<img src=x onerror="window.__xss='label'">`,
  walletName: `<script>window.__xss='name'</script>Main`,
  contact: `"><svg onload="window.__xss='contact'">`,
};

export const TIP = 1_352_000;

export function prng(seed: number) {
  let s = seed >>> 0;
  return () => {
    s = (s + 0x6d2b79f5) >>> 0;
    let t = s;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

export const BASE58 = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

export function makeIds(rand: () => number) {
  const hex = (n: number) => Array.from({ length: n }, () => "0123456789abcdef"[Math.floor(rand() * 16)]).join("");
  const address = () => "y" + Array.from({ length: 33 }, () => BASE58[Math.floor(rand() * 58)]).join("");
  return { hex, address };
}

export const secs = (d: Date) => Math.floor(d.getTime() / 1000);
const at = (daysAgo: number, h: number, m: number) =>
  new Date(FIXTURE_NOW.getFullYear(), FIXTURE_NOW.getMonth(), FIXTURE_NOW.getDate() - daysAgo, h, m);

const settled = (confirmations: number): TxStatusInfo => ({
  kind: confirmations >= 6 ? "confirmed" : "confirming",
  confirmations,
  instantLocked: true,
  chainLocked: true,
  maturesIn: null,
});

interface Spec {
  when: Date;
  type: TxTypeName;
  category: TxCategoryName;
  amount: number;
  status: TxStatusInfo;
  label?: string | null;
  fee?: number | null;
  purpose?: TxPurpose;
}

/** `plainWords` adds the rows the plain-words history shows: a username's asset lock, a send to
 * yourself and a run of mixing rows (the `funded` scenario). */
export function buildRows(variant: HistoryVariant, plainWords = false): TxRow[] {
  if (variant === "empty") return [];
  const rand = prng(variant === "large" ? 1010 : 20261006);
  const { hex, address } = makeIds(rand);
  const specs: Spec[] = [
    {
      when: at(0, 1, 40),
      type: "recvWithAddress",
      category: "received",
      amount: 20_000_000,
      status: { kind: "unconfirmed", confirmations: 0, instantLocked: false, chainLocked: false, maturesIn: null },
    },
    {
      when: at(0, 1, 10),
      type: "recvWithAddress",
      category: "received",
      amount: 125_000_000,
      label: "Coffee refund",
      status: { kind: "unconfirmed", confirmations: 0, instantLocked: true, chainLocked: false, maturesIn: null },
    },
    { when: at(1, 5, 46), type: "sendToAddress", category: "sent", amount: -50_000_226, fee: 226, label: "Alice", status: settled(150) },
  ];
  if (plainWords) {
    specs.push(
      {
        when: at(0, 0, 55),
        type: "assetLock",
        category: "platform",
        amount: -100_000_000,
        fee: 226,
        purpose: { kind: "usernameRegistration", username: "dwdemo2611" },
        status: settled(150),
      },
      {
        when: at(0, 0, 50),
        type: "sendToSelf",
        category: "internalTransfer",
        amount: -226,
        fee: 226,
        status: settled(150),
      },
    );
    for (let i = 0; i < 12; i++) {
      specs.push({
        when: at(1, 2, 20 + i),
        type: "coinJoinMixing",
        category: "coinJoin",
        amount: -1_000,
        fee: 0,
        status: settled(150),
      });
    }
  }
  const count = variant === "large" ? 10_000 : 40;
  const kinds: [TxTypeName, TxCategoryName, number][] = [
    ["recvWithAddress", "received", 1],
    ["sendToAddress", "sent", -1],
    ["coinJoinMixing", "coinJoin", 0],
    ["sendToSelf", "internalTransfer", 0],
    ["recvWithAddress", "reward", 1],
  ];
  const labels = [null, null, null, "Rent", "Groceries", "Payroll", null, "Bob", null, "Exchange withdrawal"];
  for (let i = 0; i < count; i++) {
    const [type, category, sign] = kinds[Math.floor(rand() * kinds.length)];
    const daysAgo = 2 + Math.floor((i * (variant === "large" ? 900 : 30)) / count);
    const value = Math.floor(rand() * 4 * COIN) + Math.floor(rand() * 100_000);
    const fee = sign <= 0 ? 226 + Math.floor(rand() * 400) : null;
    specs.push({
      when: at(daysAgo, Math.floor(rand() * 24), Math.floor(rand() * 60)),
      type,
      category,
      amount: sign === 0 ? -(fee ?? 0) : sign * value,
      fee,
      label: type === "coinJoinMixing" || type === "sendToSelf" ? null : labels[Math.floor(rand() * labels.length)],
      status: settled(100 + i * 6),
    });
  }
  if (variant !== "large") {
    specs.push({
      when: at(3, 9, 15),
      type: "generated",
      category: "reward",
      amount: 288_000_000,
      status: { kind: "immature", confirmations: 40, instantLocked: false, chainLocked: true, maturesIn: 61 },
    });
    specs.push({
      when: at(4, 18, 2),
      type: "sendToAddress",
      category: "sent",
      amount: -12_345_678,
      fee: 374,
      status: { kind: "abandoned", confirmations: 0, instantLocked: false, chainLocked: false, maturesIn: null },
    });
  }
  if (variant === "xss") {
    specs[0].label = XSS_PAYLOADS.label;
    specs[2].label = XSS_PAYLOADS.contact;
  }
  const rows: TxRow[] = specs.map((s) => {
    const confirmations = s.status.confirmations;
    return {
      txid: hex(64),
      recordIndex: 0,
      txType: s.type,
      category: s.category,
      status: s.status,
      timestamp: secs(s.when),
      blockHeight: confirmations > 0 ? TIP - confirmations + 1 : null,
      amount: s.amount,
      fee: s.fee ?? null,
      address: address(),
      label: s.label ?? null,
      countsTowardBalance: s.status.kind !== "abandoned",
      involvesWatchOnly: false,
      purpose: s.purpose,
    } satisfies TxRow;
  });
  return rows.sort((a, b) => (b.timestamp ?? 0) - (a.timestamp ?? 0));
}

/** The reference wallet's balances (docs/design/ux/home-*.png). */
export const FUNDED_BALANCES: Balances = {
  confirmed: 3_019_698_287,
  unconfirmed: 20_000_000,
  restoreHeld: 0,
  immature: 0,
  locked: 0,
  total: 3_039_698_287,
  coinjoin: 0,
  withheld: 0,
  catchingUp: false,
  heldUnfinished: 0,
  heldUnvalued: 0,
  heldAwaiting: false,
};

export const ZERO_BALANCES: Balances = { confirmed: 0, unconfirmed: 0, restoreHeld: 0, immature: 0, locked: 0, total: 0, coinjoin: 0, withheld: 0, catchingUp: false, heldUnfinished: 0, heldUnvalued: 0, heldAwaiting: false };

/** Caught up at the fixture tip. */
export function caughtUp(): SyncStatus {
  return {
    running: true,
    phases: (["headers", "filterHeaders", "filters", "masternodes"] as const).map((phase) => ({
      phase,
      currentHeight: TIP,
      targetHeight: TIP,
      done: true,
    })),
    checking: null,
    scan: null,
    activePhase: null,
    tipHeight: TIP,
    tipTime: secs(FIXTURE_NOW) - 90,
    chainlockHeight: TIP,
    connectedPeers: 8,
    caughtUp: true,
    secondsSinceProgress: null,
    stuck: false,
  };
}

// ---------------------------------------------------------------------------
// history_page: dw_engine::history::page over DTO rows (rust/crates/dw-engine/src/history.rs).
// Checked case by case against vectors/history.json, which dw-app generates from the engine
// (history_vectors_tests.rs) and CI regenerates; history.test.ts replays it.
// ---------------------------------------------------------------------------

/** Largest page (`MAX_PAGE`). */
const MAX_PAGE = 500;
/** Longest search text, in Unicode scalar values (`MAX_SEARCH_TEXT`). */
const MAX_SEARCH_TEXT = 256;
const U32_MAX = 0xffff_ffffn;
const U64_MAX = (1n << 64n) - 1n;
const I128_MIN = -(1n << 127n);
const I128_MAX = (1n << 127n) - 1n;

const engineError = (code: "invalid_query" | "stale_cursor", message: string): AppError => ({ code, message, data: null });
const staleCursor = () => engineError("stale_cursor", "history cursor does not match the query");

/** Rust's `char::is_whitespace` (Unicode White_Space): what `str::trim` strips. Not JS `trim`,
 * which also strips U+FEFF and keeps U+0085. */
const RUST_WS = "\\t-\\r \\u0085\\u00a0\\u1680\\u2000-\\u200a\\u2028\\u2029\\u202f\\u205f\\u3000";
const RUST_TRIM = new RegExp(`^[${RUST_WS}]+|[${RUST_WS}]+$`, "gu");
const rustTrim = (s: string) => s.replace(RUST_TRIM, "");

/** Characters Rust's `str` Debug writes as `\u{..}`: grapheme extenders and what
 * `char::is_printable` refuses. Checked against rustc 1.98 for every code point; a Unicode
 * version difference between Rust and the JS engine would only change the fixture's own tag. */
const DEBUG_UNICODE_ESCAPE = /[\p{Grapheme_Extend}\p{Cc}\p{Cf}\p{Co}\p{Cn}\p{Zl}\p{Zp}\p{Zs}\u115f\u1160\u3164\uffa0]/u;
const DEBUG_SHORT: Record<string, string> = { "\0": "\\0", "\t": "\\t", "\r": "\\r", "\n": "\\n", '"': '\\"', "\\": "\\\\" };

/** `format!("{s:?}")` of a Rust `&str`. */
function rustDebugStr(s: string): string {
  let out = '"';
  for (const ch of s) {
    const cp = ch.codePointAt(0)!;
    if (ch in DEBUG_SHORT) out += DEBUG_SHORT[ch];
    else if (cp !== 0x20 && cp !== 0xff9e && cp !== 0xff9f && DEBUG_UNICODE_ESCAPE.test(ch)) out += `\\u{${cp.toString(16)}}`;
    else out += ch;
  }
  return out + '"';
}

/** A serde camelCase variant name back to the Rust variant. */
const variant = (name: string) => name[0].toUpperCase() + name.slice(1);
const debugOpt = (v: number | null) => (v === null ? "None" : `Some(${v})`);

/** The engine's `HistoryFilter` as `HistoryRequest::into_query` builds it. */
interface Filter {
  types: TxTypeName[];
  categories: TxCategoryName[];
  statuses: TxStatusKindName[];
  dateFrom: number | null;
  dateTo: number | null;
  /** Untrimmed; `null` when blank. */
  text: string | null;
  textTxids: string[];
  minAmount: number | null;
  watchOnly: WatchOnlyFilterName;
}

function filterOf(r: HistoryRequest): Filter {
  return {
    types: r.types ?? [],
    categories: r.categories,
    statuses: r.statuses ?? [],
    dateFrom: r.dateFrom ?? null,
    dateTo: r.dateTo ?? null,
    text: r.text != null && rustTrim(r.text) !== "" ? r.text : null,
    textTxids: r.textTxids ?? [],
    minAmount: r.minAmount ?? null,
    watchOnly: r.watchOnly ?? "all",
  };
}

/** `query_tag`: FNV-1a 64 over `format!("{filter:?}|{sort:?}")`. */
function queryTag(f: Filter, sort: HistorySortName): bigint {
  const list = (xs: string[]) => `[${xs.map(variant).join(", ")}]`;
  const debug =
    `HistoryFilter { types: ${list(f.types)}, categories: ${list(f.categories)}, statuses: ${list(f.statuses)}, ` +
    `date_from: ${debugOpt(f.dateFrom)}, date_to: ${debugOpt(f.dateTo)}, ` +
    `text: ${f.text == null ? "None" : `Some(${rustDebugStr(f.text)})`}, text_txids: [${f.textTxids.map(rustDebugStr).join(", ")}], min_amount: ${debugOpt(f.minAmount)}, ` +
    `watch_only: ${variant(f.watchOnly)} }|${variant(sort)}`;
  let h = 0xcbf2_9ce4_8422_2325n;
  for (const b of new TextEncoder().encode(debug)) h = BigInt.asUintN(64, (h ^ BigInt(b)) * 0x0100_0000_01b3n);
  return h;
}

/** `validate_query`: limit, then date range, then text length. */
function validate(limit: number, f: Filter) {
  if (limit === 0 || limit > MAX_PAGE) throw engineError("invalid_query", `limit ${limit} outside 1..=${MAX_PAGE}`);
  if (f.dateFrom != null && f.dateTo != null && f.dateFrom > f.dateTo)
    throw engineError("invalid_query", `date_from ${f.dateFrom} is after date_to ${f.dateTo}`);
  if (f.text != null && [...f.text].length > MAX_SEARCH_TEXT)
    throw engineError("invalid_query", `search text longer than ${MAX_SEARCH_TEXT} characters`);
}

/** `matches`; `needle` is the trimmed, lowercased text. */
function matches(r: TxRow, f: Filter, needle: string | null): boolean {
  if (f.types.length > 0 && !f.types.includes(r.txType)) return false;
  if (f.categories.length > 0 && !f.categories.includes(r.category)) return false;
  if (f.statuses.length > 0 && !f.statuses.includes(r.status.kind)) return false;
  if (f.dateFrom != null || f.dateTo != null) {
    const ts = r.timestamp;
    if (ts == null) return false;
    if ((f.dateFrom != null && ts < f.dateFrom) || (f.dateTo != null && ts >= f.dateTo)) return false;
  }
  if (f.minAmount != null && Math.abs(r.amount) < f.minAmount) return false;
  if (f.watchOnly === "yes" && !r.involvesWatchOnly) return false;
  if (f.watchOnly === "no" && r.involvesWatchOnly) return false;
  if (needle != null)
    return (
      r.txid.includes(needle) ||
      !!r.address?.toLowerCase().includes(needle) ||
      !!r.label?.toLowerCase().includes(needle) ||
      (r.purpose?.kind === "usernameRegistration" && r.purpose.username.toLowerCase().includes(needle)) ||
      shownNames(r).some((name) => name.includes(needle)) ||
      f.textTxids.includes(r.txid)
    );
  return true;
}

/** Rust `shown_names`: the lowercase names a row's title shows for its move. */
function shownNames(r: TxRow): string[] {
  switch (r.purpose?.kind) {
    case "shield":
      return ["shield", "shielded"];
    case "fromShielded":
      return ["unshield", "shielded"];
    case "shieldPayment":
      return ["sent to shielded"];
    case "platformTopUp":
    case "identityTopUp":
      return ["top up"];
    case "fromPlatform":
      return ["withdraw"];
    case undefined:
      return r.txType === "assetLock" ? ["top up"] : [];
    default:
      return [];
  }
}

/** Rust `str` order (UTF-8 bytes, i.e. code points), not JS UTF-16 code-unit order. */
function cmpStr(a: string, b: string): number {
  if (a === b) return 0;
  const n = Math.min(a.length, b.length);
  for (let i = 0; i < n; i++) {
    let x = a.charCodeAt(i);
    let y = b.charCodeAt(i);
    if (x === y) continue;
    // Surrogates (astral code points) sort after U+E000..U+FFFF.
    if (x >= 0xd800 && y >= 0xd800) {
      x = x < 0xe000 ? x + 0x2000 : x - 0x800;
      y = y < 0xe000 ? y + 0x2000 : y - 0x800;
    }
    return x < y ? -1 : 1;
  }
  return a.length < b.length ? -1 : 1;
}

const byTime = (s: HistorySortName) => s === "newestFirst" || s === "oldestFirst";
const descending = (s: HistorySortName) => s === "newestFirst" || s === "amountDescending";

interface CursorKey {
  /** An i128 in the engine. */
  primary: bigint;
  /** The engine's spend depth (time sorts only): fixture rows spend no other row, so 0. */
  depth: bigint;
  txid: string;
  index: number;
}

/** `key_of`: the sort's primary (an unknown time is `u64::MAX`, the newest), spend depth, txid, record index. */
const keyOf = (r: TxRow, s: HistorySortName): CursorKey => ({
  primary: byTime(s) ? (r.timestamp == null ? U64_MAX : BigInt(r.timestamp)) : BigInt(r.amount),
  depth: 0n,
  txid: r.txid,
  index: r.recordIndex,
});

/** `order`: the primary and depth in the sort's direction, then txid, then record index. */
function cmpKey(a: CursorKey, b: CursorKey, s: HistorySortName): number {
  if (a.primary !== b.primary) return (a.primary < b.primary) !== descending(s) ? -1 : 1;
  if (a.depth !== b.depth) return (a.depth < b.depth) !== descending(s) ? -1 : 1;
  return cmpStr(a.txid, b.txid) || Math.sign(a.index - b.index);
}

const encodeCursor = (tag: bigint, k: CursorKey) => `v2.${tag.toString(16).padStart(16, "0")}.${k.primary}.${k.depth}.${k.txid}.${k.index}`;

/** `decode_cursor`, with Rust's integer parsing: an optional `+` (and `-` for the signed
 * primary), any number of digits, in range. */
function decodeCursor(cursor: string, tag: bigint): CursorKey {
  const parts = cursor.split(".");
  if (parts.length !== 6 || parts[0] !== "v2") throw staleCursor();
  const [, t, p, d, txid, i] = parts;
  const big = (re: RegExp, s: string, min: bigint, max: bigint, hex = false) => {
    if (!re.test(s)) throw staleCursor();
    const digits = s.replace(/^\+/, "");
    const v = hex ? BigInt(`0x${digits}`) : BigInt(digits);
    if (v < min || v > max) throw staleCursor();
    return v;
  };
  if (big(/^\+?[0-9a-fA-F]+$/, t, 0n, U64_MAX, true) !== tag) throw staleCursor();
  return {
    primary: big(/^[+-]?[0-9]+$/, p, I128_MIN, I128_MAX),
    depth: big(/^\+?[0-9]+$/, d, 0n, U32_MAX),
    txid,
    index: Number(big(/^\+?[0-9]+$/, i, 0n, U32_MAX)),
  };
}

/** Rust `TxPurpose::own_move`, which the engine sends with every purpose: the money stayed the
 * wallet's own, except an invitation, a Shielded payment and a top-up bound to no identity of the wallet. */
function withOwnMove(r: TxRow): TxRow {
  if (!r.purpose || r.ownMove !== undefined) return r;
  const kind = r.purpose.kind;
  const own = !(kind === "invitation" || kind === "shieldPayment" || (kind === "identityTopUp" && r.purpose.identityIndex === null));
  return { ...r, ownMove: own };
}

/** `history_page` over `rows`: the engine's validation, filters, order and keyset cursors.
 * Throws the engine's `invalid_query` / `stale_cursor` AppErrors. */
export function historyPage(rows: TxRow[], request: HistoryRequest): HistoryRows {
  const { sort, cursor, limit } = request;
  const f = filterOf(request);
  validate(limit, f);
  const tag = queryTag(f, sort);
  const after = cursor != null ? decodeCursor(cursor, tag) : null;
  const needle = f.text == null ? null : rustTrim(f.text).toLowerCase();
  const hits = rows
    .filter((r) => matches(r, f, needle))
    .map((row) => ({ row, key: keyOf(row, sort) }))
    .sort((a, b) => cmpKey(a.key, b.key, sort));
  // `partition_point`: the first row after the cursor's key.
  let start = 0;
  if (after) {
    let hi = hits.length;
    while (start < hi) {
      const mid = (start + hi) >>> 1;
      if (cmpKey(hits[mid].key, after, sort) > 0) hi = mid;
      else start = mid + 1;
    }
  }
  const page = hits.slice(start, start + limit);
  const more = hits.length - start > limit;
  return {
    rows: page.map((h) => withOwnMove(h.row)),
    nextCursor: more ? encodeCursor(tag, page[page.length - 1].key) : null,
    totalMatching: hits.length,
  };
}

/** `export_history_csv` over `rows` (dash-qt's columns, every field quoted, `"` doubled, `\n` line
 * ends, signed amounts): the rows the filter and sort select, all of them, not one page. */
export function historyCsv(rows: TxRow[], filter: Omit<HistoryRequest, "sort" | "cursor" | "limit">, sort: HistorySortName, unit: CsvUnitName, utcOffsetSecs: number): string {
  const places = { dash: 8, milliDash: 5, microDash: 2, duffs: 0 }[unit];
  const name = { dash: "DASH", milliDash: "mDASH", microDash: "μDASH", duffs: "duffs" }[unit];
  const amount = (duffs: number) => (places === 0 ? String(duffs) : (duffs / 10 ** places).toFixed(places));
  const quote = (s: string) => `"${s.replaceAll('"', '""')}"`;
  const date = (ts: number | null) => (ts === null ? "" : new Date((ts + utcOffsetSecs) * 1000).toISOString().slice(0, 19));
  const out = [["Confirmed", "Date", "Type", "Label", "Address", `Amount (${name})`, "ID"].map(quote).join(",")];
  let cursor: string | null = null;
  do {
    const page: HistoryRows = historyPage(rows, { ...filter, sort, cursor, limit: MAX_PAGE });
    for (const r of page.rows)
      out.push([r.status.kind === "confirmed" ? "true" : "false", date(r.timestamp), r.txType, r.label ?? "", r.address ?? "", amount(r.amount), r.txid].map(quote).join(","));
    cursor = page.nextCursor;
  } while (cursor !== null);
  return out.join("\n") + "\n";
}

/** `tx_detail` of `row`: inputs, outputs and a raw size drawn from its txid. */
export function txDetails(row: TxRow): TxDetails {
  const txid = row.txid;
  const rand = prng(parseInt(txid.slice(0, 8), 16));
  const { hex, address } = makeIds(rand);
  const incoming = row.amount >= 0;
  const fee = row.fee ?? 0;
  const value = Math.abs(row.amount);
  const change = incoming ? 0 : Math.floor(rand() * COIN);
  const details = {
    txid,
    rows: [withOwnMove(row)],
    status: row.status,
    timestamp: row.timestamp,
    blockHeight: row.blockHeight,
    blockHash: row.blockHeight ? "000000" + hex(58) : null,
    fee: row.fee,
    sizeBytes: 192 + Math.floor(rand() * 200),
    inputs: [
      {
        previousTxid: hex(64),
        previousVout: Math.floor(rand() * 3),
        address: incoming ? address() : row.address,
        // A send row's amount already includes the fee: inputs = outputs + fee.
        amount: incoming ? null : value + change,
        isMine: !incoming,
      },
    ],
    outputs: [
      { vout: 0, address: row.address, amount: incoming ? value : value - fee, isMine: incoming, isChange: false, dataHex: null },
      ...(change > 0 ? [{ vout: 1, address: address(), amount: change, isMine: true, isChange: true, dataHex: null }] : []),
    ],
    message: null,
    label: row.label,
  };
  // Placeholder bytes of the stated size.
  return { ...details, rawHex: "00".repeat(details.sizeBytes) };
}
