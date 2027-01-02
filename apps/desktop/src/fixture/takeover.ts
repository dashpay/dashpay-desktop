// dw-fixture-module: never in a production build (vite.config.ts, noFixtureModules).
// An identity of another app and its keys ("Already have a username?"), as the engine's `takeover.rs` answers them.

import type { AppError } from "../api/generated/commands";
import type { FlowKindName, IdentitySummary, TakeoverCheck } from "../api/generated/types";
import { IDENTITY, registered, type DashPayWorld } from "./dashpay";
import type { Ctx, Handlers } from "./handlers";
import type { World } from "./scenarios";

interface Deps {
  fail: (code: AppError["code"], message: string, data?: AppError["data"]) => AppError;
  dashpay: (w: World, walletId: string) => DashPayWorld;
  writeLease: (ctx: Ctx, walletId: string, grant: string, flows: FlowKindName[], quote: bigint) => () => void;
}

type Ready = Extract<TakeoverCheck, { kind: "ready" }>;
const MAX_FEE = 436_000_000n;
const old: Ready = { kind: "ready", identity: IDENTITY.judy, names: ["nora", "nora-shop", "tea"], balance: "29360000000", maxFee: MAX_FEE.toString(), hasContacts: false };

/** Private keys of identities of other apps, by what the engine answers for them: never a real key. */
const KEYS: Record<string, TakeoverCheck> = {
  "fixture-key-old": old,
  "fixture-key-friends": { ...old, names: ["nora"], hasContacts: true },
  "fixture-key-nameless": { ...old, names: [] },
  "fixture-key-poor": { ...old, balance: "1000000" },
  "fixture-key-high": { kind: "notMaster", identity: old.identity },
  "fixture-key-replaced": { kind: "keyOff", identity: old.identity },
  "fixture-key-left": { kind: "leftWallet", identity: old.identity },
  "fixture-key-many": { kind: "tooManyKeys", identity: old.identity },
  "fixture-key-mainnet": { kind: "wrongNetwork" },
  "fixture-key-address": { kind: "noIdentity" },
};

const moved = (from: Ready): IdentitySummary => ({
  ...registered().identities[0],
  identity: from.identity,
  names: from.names,
  mainName: from.names[0] ?? null,
  balance: (BigInt(from.balance) - MAX_FEE / 2n).toString(),
  profile: null,
});

export function takeoverHandlers(d: Deps): Handlers {
  return {
    takeover_check: ({ walletId, key }, { world }) => {
      const found = KEYS[key.trim()] ?? { kind: "notAKey" };
      if (found.kind !== "ready") return found;
      return d.dashpay(world, walletId).identities.some((i) => i.identity === found.identity) ? { kind: "alreadyHere", identity: found.identity } : found;
    },
    take_over_identity: ({ walletId, identity, key, grant }, ctx) => {
      const dp = d.dashpay(ctx.world, walletId);
      if (dp.identities.some((i) => i.identity === identity)) return null;
      const found = KEYS[key.trim()];
      if (found?.kind !== "ready" || found.identity !== identity) throw d.fail("invalid_argument", "the key is not of the identity shown");
      if (BigInt(found.balance) < MAX_FEE / 2n)
        throw d.fail("platform.insufficient_credits", "insufficient credits", { kind: "credits", needed: MAX_FEE.toString(), available: found.balance });
      d.writeLease(ctx, walletId, grant, ["enableDashPayKeys"], MAX_FEE)();
      dp.identities = [moved(found)];
      dp.status = { kind: "ready", main: identity };
      dp.startup = { ...dp.startup, startup: "ready", identity };
      for (const domain of ["identities", "startup"] as const) ctx.emit({ kind: "platform", network: ctx.world.launch.network.dirName, walletId, change: { domain } });
      return null;
    },
  };
}
