// Home's shortcut bar (U-03 D16), as each wallet's user arranges it. The catalog lists every
// destination the bar can hold; one shows only where this build and this wallet have it (`shows`),
// so a choice saved where a destination existed and opened where it doesn't is skipped and the bar
// fills its slot from the defaults. Adding a destination is one entry here. The choice is saved per wallet with the other display
// settings (`UiSettings.homeShortcuts`, dw-app `settings.json`); a wallet with none shows the
// defaults, which are what the bar always showed.

/** Where a shortcut can lead; ids are saved, so an id is never renamed. */
export type ShortcutId =
  | "receive"
  | "send"
  | "scan"
  | "transfer"
  | "payContact"
  | "requestAmount"
  | "swap"
  | "stores"
  | "atms"
  | "buyDash"
  | "coinJoin"
  | "shielded"
  | "backup"
  | "walletConnect"
  | "activity"
  | "lock";

/** What decides whether a destination is there. */
export interface ShortcutContext {
  compact: boolean;
  /** WalletConnect is turned on (testnet). */
  walletConnect: boolean;
  /** The wallet has a DashPay username, so it has contacts. */
  joined: boolean;
  /** The wallet can be locked (it has a passphrase and is unlocked). */
  canLock: boolean;
  /** Shielded is active on this network. */
  shielded: boolean;
  /** A paired Trezor account: Core payments only, no DashPay, Platform, Shielded, CoinJoin or recovery phrase. */
  trezor?: boolean;
  /** False on a phone whose wallet never asked for CoinJoin (app/coinJoinAsked.ts) and has no CoinJoin shortcut placed. */
  coinJoin?: boolean;
}

export interface ShortcutDef {
  id: ShortcutId;
  shows: (ctx: ShortcutContext) => boolean;
}

const always = () => true;
const notTrezor = (c: ShortcutContext) => !c.trezor;

/** Every destination, in the order the editor lists them. */
export const SHORTCUTS: readonly ShortcutDef[] = [
  { id: "receive", shows: always },
  { id: "send", shows: always },
  { id: "scan", shows: always },
  { id: "transfer", shows: notTrezor },
  { id: "payContact", shows: (c) => c.joined && !c.trezor },
  { id: "requestAmount", shows: always },
  { id: "swap", shows: notTrezor },
  { id: "stores", shows: always },
  { id: "atms", shows: always },
  { id: "buyDash", shows: always },
  { id: "coinJoin", shows: (c) => !c.trezor && c.coinJoin !== false },
  { id: "shielded", shows: (c) => c.shielded && !c.trezor },
  { id: "backup", shows: notTrezor },
  { id: "walletConnect", shows: (c) => c.walletConnect },
  { id: "activity", shows: always },
  { id: "lock", shows: (c) => c.canLock },
];

export const SHORTCUT_SLOTS = 4;

/** The bar a wallet starts with: a phone scans where a computer backs up. */
export const defaultShortcuts = (compact: boolean): ShortcutId[] =>
  compact ? ["receive", "send", "scan", "transfer"] : ["receive", "send", "transfer", "backup"];

/** The destinations this context offers, in catalog order. */
export const available = (ctx: ShortcutContext): ShortcutId[] => SHORTCUTS.filter((s) => s.shows(ctx)).map((s) => s.id);

/** Saved ids of destinations merged into another: Gift cards is a filter of Stores now. */
const MERGED: Readonly<Record<string, ShortcutId>> = { explore: "stores" };

/** The four the bar shows: the saved ones that are there, in their order, each once; a slot left
 * empty takes the next default, then the next destination, that is there and not shown yet. */
export function shownShortcuts(saved: readonly string[] | undefined, ctx: ShortcutContext): ShortcutId[] {
  const offered = new Set(available(ctx));
  const out: ShortcutId[] = [];
  const add = (saved: string) => {
    const id = Object.hasOwn(MERGED, saved) ? MERGED[saved] : saved;
    if (out.length < SHORTCUT_SLOTS && offered.has(id as ShortcutId) && !out.includes(id as ShortcutId)) out.push(id as ShortcutId);
  };
  for (const id of saved ?? []) add(id);
  for (const id of defaultShortcuts(ctx.compact)) add(id);
  for (const id of offered) add(id);
  return out;
}

/** `bar` with slot `slot` set to `id`; an id already on the bar swaps places with it. */
export function placeShortcut(bar: readonly ShortcutId[], slot: number, id: ShortcutId): ShortcutId[] {
  const next = [...bar];
  const at = next.indexOf(id);
  if (at === slot) return next;
  if (at >= 0) next[at] = next[slot];
  next[slot] = id;
  return next;
}

/** `bar` with slot `slot` moved one place left (`-1`) or right (`1`); unchanged at an end. */
export function moveShortcut(bar: readonly ShortcutId[], slot: number, by: -1 | 1): ShortcutId[] {
  const to = slot + by;
  if (to < 0 || to >= bar.length) return [...bar];
  const next = [...bar];
  [next[slot], next[to]] = [next[to], next[slot]];
  return next;
}

/** `bar` with the shortcut at `from` taken to `to`, the ones between moving over (a drag). */
export function moveShortcutTo(bar: readonly ShortcutId[], from: number, to: number): ShortcutId[] {
  if (from < 0 || from >= bar.length || to < 0 || to >= bar.length) return [...bar];
  const next = [...bar];
  const [id] = next.splice(from, 1);
  next.splice(to, 0, id);
  return next;
}

/** Where a phone's Back up tile goes while the wallet has a backup to make: over the user's own Back up
 * shortcut (one "Back up" on Home), else over Send, wherever the user put it, else over the last slot that is
 * not Receive. Receive and the rest stay where they are; Send stays in the Money button. The bar always has
 * `SHORTCUT_SLOTS` shortcuts, each once (`shownShortcuts` fills a short or emptied choice from the
 * defaults), so one of them is never Receive. */
export function backupTileSlot(bar: readonly ShortcutId[]): number {
  for (const id of ["backup", "send"] as const) if (bar.includes(id)) return bar.indexOf(id);
  for (let i = bar.length - 1; i >= 0; i--) if (bar[i] !== "receive") return i;
  return -1;
}

/** Whether the editor's change from `bar` to `next` keeps what the Back up tile covers where it was saved: the
 * same slot, the same shortcut under it. Any change that would move it, replace it or send the tile elsewhere
 * is refused. */
export function keepsTile(bar: readonly ShortcutId[], next: readonly ShortcutId[]): boolean {
  const at = backupTileSlot(bar);
  return backupTileSlot(next) === at && next[at] === bar[at];
}

/** The editor's selected slot while the tile holds `held`: never the held slot (a slot next to it instead). */
export const selectedSlot = (slot: number, held: number): number => (slot !== held || held < 0 ? slot : held === 0 ? 1 : held - 1);

/** How many wallets' bars the settings keep (dw-app `MAX_SHORTCUT_WALLETS`). */
export const MAX_SHORTCUT_WALLETS = 256;

/** The settings' map with `walletId`'s bar set; the defaults remove its entry. A map that would hold
 * more bars than the settings keep drops those of wallets not in `wallets` (removed since; the map
 * spans every network, so it is pruned only then). */
export function withShortcuts(
  map: Readonly<Record<string, string[]>>,
  walletId: string,
  bar: readonly ShortcutId[] | null,
  wallets: readonly string[] = [],
): Record<string, string[]> {
  const next = { ...map };
  if (bar === null) delete next[walletId];
  else next[walletId] = [...bar];
  if (Object.keys(next).length <= MAX_SHORTCUT_WALLETS || wallets.length === 0) return next;
  const keep = new Set([walletId, ...wallets]);
  return Object.fromEntries(Object.entries(next).filter(([id]) => keep.has(id)));
}
