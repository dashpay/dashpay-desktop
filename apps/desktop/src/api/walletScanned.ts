// Whether a wallet's scan of the Dash chain has reached the tip since the network was opened. Until it has, a
// wallet restored from its phrase doesn't know its own history: an address it takes for unused may have been paid
// before, and Dash it moves to itself may not show for hours. While a wallet is scanned again, the engine estimates
// a payment but doesn't sign it. No Dash moves from Shielded for a payment in either case, as far as the scan height
// says: the engine reports a rescan for a contact's old payments late, or not at all where it is short.

import type { SyncStatus } from "./generated/types";
import type { Backend } from "./backend";

type Api = Pick<Backend, "syncStatus" | "walletScanHeight">;
type Tip = Pick<SyncStatus, "caughtUp" | "tipHeight">;

/** The highest each wallet's scan was read at since it reached the tip. */
const reached = new Map<string, number>();
/** Reads are numbered as they begin; by wallet, the last one that counted. One that began before it is behind. */
let asked = 0;
const counted = new Map<string, number>();
/** The last read that began before wallets were forgotten: it says nothing after. */
let forgotten = 0;

/** Goes by `height`, read from `began` on beside `sync`. A wallet at the tip stays so while new blocks come, or another
 * wallet's scan holds its own back. Any step back is a rescan: that is done only at the tip, however far past the old
 * height it is before. */
function note(walletId: string, began: number, sync: Tip, height: number | null): boolean {
  if (began > forgotten && began > (counted.get(walletId) ?? 0)) {
    counted.set(walletId, began);
    const atTip = height !== null && sync.caughtUp && sync.tipHeight !== null && height >= sync.tipHeight;
    const goesOn = height !== null && height >= (reached.get(walletId) ?? Infinity);
    if (atTip || goesOn) reached.set(walletId, height);
    else reached.delete(walletId);
  }
  return reached.has(walletId);
}

/** Whether `walletId` is scanned to the tip, as the engine answers now. Rejects where it can't be read. */
export async function askScanned(api: Api, walletId: string): Promise<boolean> {
  const began = ++asked;
  const [sync, height] = await Promise.all([api.syncStatus(), api.walletScanHeight(walletId)]);
  return note(walletId, began, sync, height);
}

/** `askScanned`; not while it can't be read. */
export const readScanned = (api: Api, walletId: string): Promise<boolean> => askScanned(api, walletId).catch(() => false);

/** The wallets a sync event's read is out for. */
const reading = new Set<string>();

/** A sync event: reads how far each of `wallets` is, whether or not a payment is open. So a wallet at the tip is known
 * before another one's scan holds the network back, and a rescan the scan height shows is seen while it is behind. */
export function noteScanned(api: Pick<Backend, "walletScanHeight">, sync: Tip, wallets: readonly { walletId: string }[]) {
  for (const { walletId } of wallets) {
    if (reading.has(walletId)) continue;
    reading.add(walletId);
    const began = ++asked;
    void Promise.resolve()
      .then(() => api.walletScanHeight(walletId))
      .then((height) => note(walletId, began, sync, height), () => undefined)
      .finally(() => reading.delete(walletId));
  }
}

/** The wallet was removed; or without one, the network closed or opened, or events were lost. */
export function forgetScanned(walletId?: string) {
  forgotten = asked;
  if (walletId === undefined) reached.clear();
  else reached.delete(walletId);
}
