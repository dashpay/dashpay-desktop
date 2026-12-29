// dw-fixture-module: never in a production build (vite.config.ts, noFixtureModules).
// The fixture's DPNS username marketplace (marketplace.rs): names in normalized-label order with an
// optional price in credits, and each name's history. The writes refuse as the facade does: a name
// that is not the identity's (or, for a purchase, is the identity's or not for sale), a price that
// moved since the user saw it, too few credits; then they spend the grant like any DashPay write.
// The fee is the whole reserve here; Platform charges what it meters.

import type { AppError } from "../api/generated/commands";
import type { FlowKindName, MarketplaceHistoryEvent, MarketplaceName, OldIdentityCheck } from "../api/generated/types";
import { IDENTITY } from "./dashpay";
import type { Ctx, Handlers } from "./handlers";
import type { World } from "./scenarios";
import { FIXTURE_NOW } from "./wallet";

/** flows.rs `DOCUMENT_10K_CREDITS`: every marketplace write's fee reserve. */
const DOCUMENT_10K_CREDITS = 300_000_000n;
const DASH = 100_000_000_000n;
const DAY_MS = 86_400_000;
const NOW_MS = FIXTURE_NOW.getTime();

export interface MarketplaceWorld {
  names: MarketplaceName[];
  history: Record<string, MarketplaceHistoryEvent[]>;
}

interface Deps {
  fail: (code: AppError["code"], message: string, data?: AppError["data"]) => AppError;
  wallet: (w: World, walletId: string) => unknown;
  identityOf: (w: World, walletId: string, identity: string) => World["dashpay"]["identities"][number];
  writeLease: (ctx: Ctx, walletId: string, grant: string, flows: FlowKindName[], quote: bigint) => () => void;
  requireAsked: (w: World, grant: string) => void;
  isIdentityId: (s: string) => boolean;
  /** `identity` when it is one of this wallet's, else `null`. */
  ownIdentity: (w: World, walletId: string, identity: string) => World["dashpay"]["identities"][number] | null;
  /** The owner of a DPNS name outside the marketplace world (the DashPay directory's), if any. */
  domainOwner: (w: World, walletId: string, label: string) => string | null;
}

/** Private keys of other identities, by what the engine answers for them: never a real key. */
const OLD_KEYS: Record<string, OldIdentityCheck> = {
  "fixture-key-carol": { kind: "ready", identity: IDENTITY.carol, names: [] },
  "fixture-key-dave": { kind: "ready", identity: IDENTITY.dave, names: [] },
  "fixture-key-empty": { kind: "noUsernames", identity: IDENTITY.carol },
  "fixture-key-master": { kind: "masterKey", identity: IDENTITY.carol },
  "fixture-key-transfer": { kind: "keyCannotSign", identity: IDENTITY.carol },
  "fixture-key-mainnet": { kind: "wrongNetwork" },
  "fixture-key-address": { kind: "noIdentity" },
};

const event = (kind: MarketplaceHistoryEvent["kind"], daysAgo: number, extra: Partial<MarketplaceHistoryEvent> = {}): MarketplaceHistoryEvent => ({
  kind,
  atMs: NOW_MS - daysAgo * DAY_MS,
  price: null,
  seller: null,
  buyer: null,
  from: null,
  to: null,
  ...extra,
});

function entry(label: string, owner: string, price: bigint | null, daysAgo: number): MarketplaceName {
  const n = label.toLowerCase();
  return {
    documentId: `Doc${n.replace(/[^a-z0-9]/g, "x").padEnd(40, "1").slice(0, 40)}`,
    label,
    normalizedLabel: n,
    ownerId: owner,
    price: price === null ? null : price.toString(),
    createdAtMs: NOW_MS - daysAgo * DAY_MS,
    updatedAtMs: NOW_MS - Math.max(daysAgo - 3, 0) * DAY_MS,
    transferredAtMs: null,
  };
}

/** Names nobody listed, as a test network fills up with them: they sort before every word. */
const UNLISTED = ["000", "0000", "00000", "0000-0000-0000-00001", "007", "0x0", "123", "a-b-c", "aa", "abc", "dash-fan", "test", "test-2", "testing", "user-9", "zz"];

/** Listed and unlisted names of other identities, and two of @alice's (one listed). */
export function marketplaceWorld(): MarketplaceWorld {
  const owners = [IDENTITY.dave, IDENTITY.frank, IDENTITY.grace, IDENTITY.heidi];
  const names = [
    entry("alice", IDENTITY.alice, null, 120),
    entry("alice-art", IDENTITY.alice, DASH, 40),
    entry("bob-shop", IDENTITY.bob, DASH / 2n, 60),
    entry("coffee", IDENTITY.carol, 2n * DASH, 90),
    entry("satoshi", IDENTITY.erin, 25n * DASH, 200),
    entry("moon", IDENTITY.frank, DASH / 4n, 15),
    entry("pizza", IDENTITY.grace, 3n * DASH, 75),
    entry("vault", IDENTITY.heidi, (25n * DASH) / 2n, 110),
    entry("dash-dev", IDENTITY.ivan, (3n * DASH) / 4n, 22),
    // A label as long as DPNS allows, with nowhere to break, and a price in the thousands.
    entry("averylongusernamewithoutanyplacetobreakit0123456789abcdefghijkm", IDENTITY.judy, (3n * DASH) / 2n, 18),
    entry("whale", IDENTITY.mallory, 2500n * DASH, 5),
    ...UNLISTED.map((label, i) => entry(label, owners[i % owners.length], null, 10 + i * 7)),
  ].sort((a, b) => a.normalizedLabel.localeCompare(b.normalizedLabel));
  const history: Record<string, MarketplaceHistoryEvent[]> = {};
  for (const n of names) {
    const created = Math.round((NOW_MS - (n.createdAtMs ?? NOW_MS)) / DAY_MS);
    history[n.normalizedLabel] = [
      ...(n.price !== null ? [event("priceSet", Math.max(created - 3, 0), { price: n.price })] : []),
      event("registered", created),
    ];
  }
  history["coffee"].splice(1, 0, event("purchased", 50, { price: (DASH / 4n).toString(), seller: IDENTITY.frank, buyer: IDENTITY.carol }));
  return { names, history };
}

function market(w: World): MarketplaceWorld {
  return (w.marketplace ??= marketplaceWorld());
}

export function marketplaceHandlers(d: Deps): Handlers {
  const find = (w: World, name: string) => {
    const n = market(w).names.find((x) => x.normalizedLabel === name.trim().toLowerCase());
    if (!n) throw d.fail("invalid_argument", `no such name: ${name}`);
    return n;
  };
  /** A name of the wallet's own identity is a DPNS name like any other, listed here or not. */
  const ownName = (w: World, walletId: string, identity: string, name: string) => {
    const label = d.identityOf(w, walletId, identity).names.find((n) => n.toLowerCase() === name.trim().toLowerCase());
    if (label !== undefined && !market(w).names.some((x) => x.normalizedLabel === label.toLowerCase())) {
      market(w).names = [...market(w).names, entry(label, identity, null, 90)].sort((a, b) => a.normalizedLabel.localeCompare(b.normalizedLabel));
    }
    return find(w, name);
  };
  /** platform-wallet's bookkeeping after a transfer: the sender loses the label, and with it a main
   * name; a recipient that is the wallet's own gains it. */
  const moveLabel = (w: World, walletId: string, from: string, to: string, label: string) => {
    const sender = d.identityOf(w, walletId, from);
    sender.names = sender.names.filter((n) => n.toLowerCase() !== label.toLowerCase());
    if (sender.mainName?.toLowerCase() === label.toLowerCase()) sender.mainName = sender.names[0] ?? null;
    const recipient = d.ownIdentity(w, walletId, to);
    if (recipient && !recipient.names.some((n) => n.toLowerCase() === label.toLowerCase())) {
      recipient.names = [...recipient.names, label];
      recipient.mainName ??= label;
    }
  };
  const record = (w: World, n: MarketplaceName, e: MarketplaceHistoryEvent) => {
    (market(w).history[n.normalizedLabel] ??= []).unshift(e);
  };
  const update = (w: World, n: MarketplaceName, change: Partial<MarketplaceName>): MarketplaceName => {
    const next = { ...n, ...change, updatedAtMs: NOW_MS };
    market(w).names = market(w).names.map((x) => (x.documentId === n.documentId ? next : x));
    return next;
  };
  /** The identity's credits against `quote`, then the grant; the returned step spends both. */
  const charge = (ctx: Ctx, walletId: string, identity: string, grant: string, quote: bigint) => {
    const me = d.identityOf(ctx.world, walletId, identity);
    const balance = BigInt(me.balance ?? "0");
    if (balance < quote) throw d.fail("platform.insufficient_credits", "insufficient credits", { kind: "credits", needed: String(quote), available: me.balance ?? "0" });
    const spend = d.writeLease(ctx, walletId, grant, ["marketplaceTrade"], quote);
    return () => {
      spend();
      me.balance = String(balance - quote);
      ctx.emit({ kind: "platform", network: ctx.world.launch.network.dirName, walletId, change: { domain: "identities" } });
    };
  };
  const owned = (n: MarketplaceName, identity: string) => {
    if (n.ownerId !== identity) throw d.fail("invalid_argument", "the identity does not own this name");
  };
  const identityArg = (identity: string) => {
    if (!d.isIdentityId(identity)) throw d.fail("invalid_argument", "not an identity id");
  };

  return {
    refresh_usernames: ({ walletId, identity }, { world, emit }) => {
      const recipient = d.identityOf(world, walletId, identity);
      const received = market(world).names.filter((name) => name.ownerId === identity && name.transferredAtMs !== null);
      recipient.names = [...new Set([...recipient.names, ...received.map((name) => name.label)])];
      recipient.mainName ??= recipient.names[0] ?? null;
      if (recipient.mainName) {
        recipient.namesCheck = null;
        recipient.namesUpdating = false;
      }
      emit({ kind: "platform", network: world.launch.network.dirName, walletId, change: { domain: "names" } });
      return null;
    },
    search_marketplace_names: ({ walletId, prefix, limit, startAfter }, { world }) => {
      d.wallet(world, walletId);
      const p = prefix.trim().toLowerCase();
      const all = market(world).names.filter((n) => n.normalizedLabel.startsWith(p));
      const from = startAfter === null ? 0 : all.findIndex((n) => n.documentId === startAfter) + 1;
      return all.slice(from, from + limit);
    },
    marketplace_name_state: ({ walletId, name }, { world }) => {
      d.wallet(world, walletId);
      const label = name.trim().toLowerCase();
      const listed = market(world).names.find((n) => n.normalizedLabel === label);
      if (listed) return listed;
      const owner = d.domainOwner(world, walletId, label);
      return owner === null ? null : entry(label, owner, null, 90);
    },
    marketplace_name_history: ({ walletId, name }, { world }) => {
      d.wallet(world, walletId);
      return market(world).history[name.trim().toLowerCase()] ?? [];
    },
    marketplace_set_price: ({ walletId, identity, name, price, grant }, ctx) => {
      identityArg(identity);
      const n = ownName(ctx.world, walletId, identity, name);
      owned(n, identity);
      if (BigInt(price) <= 0n) throw d.fail("invalid_argument", "price must be above zero");
      d.requireAsked(ctx.world, grant);
      charge(ctx, walletId, identity, grant, DOCUMENT_10K_CREDITS)();
      record(ctx.world, n, event("priceSet", 0, { price }));
      return update(ctx.world, n, { price });
    },
    marketplace_delist: ({ walletId, identity, name, grant }, ctx) => {
      identityArg(identity);
      const n = find(ctx.world, name);
      owned(n, identity);
      if (n.price === null) throw d.fail("platform.not_for_sale", "the name is not for sale");
      charge(ctx, walletId, identity, grant, DOCUMENT_10K_CREDITS)();
      return update(ctx.world, n, { price: null });
    },
    marketplace_purchase: ({ walletId, identity, name, expectedPrice, grant }, ctx) => {
      identityArg(identity);
      const n = find(ctx.world, name);
      if (n.ownerId === identity) throw d.fail("invalid_argument", "the identity already owns this name");
      if (n.price === null) throw d.fail("platform.not_for_sale", "the name is not for sale");
      if (n.price !== expectedPrice) throw d.fail("platform.price_changed", `the name's price changed: confirmed at ${expectedPrice} credits, listed at ${n.price}`);
      charge(ctx, walletId, identity, grant, BigInt(expectedPrice) + DOCUMENT_10K_CREDITS)();
      record(ctx.world, n, event("purchased", 0, { price: expectedPrice, seller: n.ownerId, buyer: identity }));
      return update(ctx.world, n, { ownerId: identity, price: null, transferredAtMs: NOW_MS });
    },
    marketplace_transfer: ({ walletId, identity, name, recipient, grant }, ctx) => {
      identityArg(identity);
      identityArg(recipient);
      const n = ownName(ctx.world, walletId, identity, name);
      owned(n, identity);
      if (recipient === identity) throw d.fail("invalid_argument", "the recipient already owns this name");
      d.requireAsked(ctx.world, grant);
      const spend = charge(ctx, walletId, identity, grant, DOCUMENT_10K_CREDITS);
      moveLabel(ctx.world, walletId, identity, recipient, n.label);
      spend();
      record(ctx.world, n, event("transferred", 0, { from: identity, to: recipient }));
      return update(ctx.world, n, { ownerId: recipient, price: null, transferredAtMs: NOW_MS });
    },
    old_identity_check: ({ walletId, identity, key }, { world }) => {
      d.identityOf(world, walletId, identity);
      const known = OLD_KEYS[key.trim()];
      if (known === undefined) return { kind: "notAKey" };
      if (known.kind !== "ready") return known;
      if (known.identity === identity) return { kind: "sameIdentity" };
      const names = market(world).names.filter((n) => n.ownerId === known.identity).map((n) => n.label);
      return names.length === 0 ? { kind: "noUsernames", identity: known.identity } : { kind: "ready", identity: known.identity, names };
    },
    old_identity_transfer: ({ walletId, identity, from, name, key }, { world }) => {
      d.identityOf(world, walletId, identity);
      const known = OLD_KEYS[key.trim()];
      const n = find(world, name);
      if (n.ownerId === identity) return null;
      if (known?.kind !== "ready") throw d.fail("invalid_argument", "the key cannot sign for a username");
      if (known.identity !== from) throw d.fail("invalid_argument", "the key is not of the identity shown");
      owned(n, from);
      record(world, n, event("transferred", 0, { from, to: identity }));
      update(world, n, { ownerId: identity, price: null, transferredAtMs: NOW_MS });
      return null;
    },
  };
}
