// dw-fixture-module: never in a production build (vite.config.ts, noFixtureModules).
// Money between the wallet's own balances that has left its source and not yet reached its destination, as
// dw-engine's `incoming_transfers` reports it for Platform → Dash, Platform → Shielded, Shielded → Platform and
// Shielded → Dash. The fixture lands such a move at once unless a test holds the arrivals back
// (`world.incoming.defer`); `landIncoming` then credits each destination.
import type { IncomingTransfer } from "../api/generated/types";
import type { Ctx } from "./handlers";
import type { World } from "./scenarios";
import { moveCoreBalance } from "./send";
import { FIXTURE_NOW } from "./wallet";

const CREDITS_PER_DUFF = 1000n;

export interface Arrival {
  walletId: string;
  transfer: IncomingTransfer;
  /** The Platform address a Platform arrival credits. */
  address?: string;
}

export interface IncomingWorld {
  defer: boolean;
  arrivals: Arrival[];
}

/** Holds the arrival of `credits` from `from` to `to` (record `id`) when the test defers arrivals; `false`
 * when the caller lands it now. */
export function arriveLater(world: World, walletId: string, id: string, from: IncomingTransfer["from"], to: IncomingTransfer["to"], credits: bigint, address?: string): boolean {
  if (!world.incoming?.defer) return false;
  const transfer: IncomingTransfer = { id, from, to, credits: String(credits), duffs: Number(credits / CREDITS_PER_DUFF), since: Math.floor(FIXTURE_NOW.getTime() / 1000) };
  world.incoming.arrivals.push({ walletId, transfer, ...(address !== undefined ? { address } : {}) });
  return true;
}

export const incomingOf = (world: World, walletId: string): IncomingTransfer[] => (world.incoming?.arrivals ?? []).filter((a) => a.walletId === walletId).map((a) => a.transfer);

/** Every held arrival reaches its destination. */
export function landIncoming(ctx: Ctx) {
  const { world } = ctx;
  if (!world.incoming) throw new Error("landIncoming: no arrival was held back (call deferArrivals before the move)");
  // Off the list first: a destination's new reading may read the list again at once.
  const landed = world.incoming.arrivals;
  world.incoming.arrivals = [];
  for (const a of landed) {
    const credits = BigInt(a.transfer.credits);
    if (a.transfer.to === "core") moveCoreBalance(ctx, a.walletId, a.transfer.duffs, "unconfirmed");
    else if (a.transfer.to === "shielded") {
      const s = world.pending.shielded;
      if (s) s.balance = String(BigInt(s.balance) + credits);
    } else {
      const p = world.pending.platform;
      const held = p?.addresses.find((x) => x.address === a.address);
      if (held) held.credits = String(BigInt(held.credits) + credits);
      else if (p && a.address) p.addresses = [...p.addresses, { address: a.address, credits: String(credits) }];
    }
  }
  // The Shielded and Platform balances changed: read them again, as the engine's Platform change does.
  for (const walletId of new Set(landed.filter((a) => a.transfer.to !== "core").map((a) => a.walletId)))
    ctx.emit({ kind: "platform", network: world.launch.network.dirName, walletId, change: { domain: "events", identity: "" } });
}
