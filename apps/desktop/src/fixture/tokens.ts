// dw-fixture-module: never in a production build (vite.config.ts, noFixtureModules).
// The fixture's Platform tokens (tokens.rs): the wallet's token list (this build's shortlist, then
// the user's), each token as its contract configures it, the identity's balances and the token's
// transfers. Platform here knows the tokens in `known`; adding another is the engine's
// `invalid_argument`, and a listed token it does not know is an unreadable row (`token: null`,
// `unreadable: "notFound"`); one in `unverified` is a row whose answer did not verify.
// Balances are per identity; a missing one is a proved absence (0), and a token in `unproved` is
// one Platform gave no proved answer for.

import type { AppError } from "../api/generated/commands";
import type { TokenBalance, TokenInfo, TokenTransfer, TokenTransferOutcome, TokenUnreadableName } from "../api/generated/types";
import { IDENTITY } from "./dashpay";
import { checkGrant, requireAsked, useGrant, type Handlers } from "./handlers";
import type { World } from "./scenarios";
import { FIXTURE_NOW } from "./wallet";

const DAY_MS = 86_400_000;
const NOW_MS = FIXTURE_NOW.getTime();
/** How long the engine waits for a token's check (bounded_read.rs `READ_BUDGET`). */
export const TOKEN_READ_BUDGET_MS = 30_000;

/** Fixture token ids: base58, the length of a 32-byte identifier. */
export const TOKEN = {
  gem: "GEMtokenFixture1111111111111111111111111111",
  ticket: "TiCKETtokenFixture11111111111111111111111111",
  loyalty: "LoYALtyTokenFixture1111111111111111111111111",
  unnamed: "UNNaMEDtokenFixture111111111111111111111111",
  /** On no network: an added token Platform has no record of. */
  gone: "GoNEtokenFixture111111111111111111111111111",
  /** An added token whose proof does not verify. */
  forged: "FoRGEDtokenFixture11111111111111111111111111",
} as const;

type Known = Omit<TokenInfo, "source">;

export interface TokenWorld {
  known: Record<string, Known>;
  /** This build's shortlist, in order. */
  defaults: string[];
  /** The user's tokens per wallet, oldest first. */
  added: Record<string, string[]>;
  /** identity → token → balance in the smallest unit. */
  shielded: Record<string, Record<string, string>>;
  reserved: Record<string, Record<string, string>>;
  balances: Record<string, Record<string, string>>;
  /** Tokens Platform gives no proved balance for. */
  unproved: string[];
  /** Tokens whose answer does not verify (`proof_invalid`): unreadable rows. */
  unverified: string[];
  /** `${identity} ${token}` → transfers, newest first. */
  history: Record<string, TokenTransfer[]>;
  /** The next balance or history read fails as Platform being unavailable. */
  failBalances?: boolean;
  /** Shielded transfers end with their result unknown (`platform.broadcast_unknown`) once the grant
   * is redeemed: the notes stay held, as the library holds them. */
  sendUnknown?: boolean;
  failHistory?: boolean;
  /** How long Platform takes to answer an add's check, in ms; `null` never. Past
   * `TOKEN_READ_BUDGET_MS` the add fails with `platform.timeout`; a cancel while it checks drops it
   * at once (`platform.cancelled`), and it adds nothing (tokens.rs `cancel_add_token`). Unset: at once. */
  checkMs?: number | null;
}

interface Deps {
  fail: (code: AppError["code"], message: string, data?: AppError["data"]) => AppError;
  wallet: (w: World, walletId: string) => unknown;
  /** Throws `identity.not_found` unless `identity` is one of the wallet's. */
  identityOf: (w: World, walletId: string, identity: string) => unknown;
}

const known = (tokenId: string, name: string, plural: string, decimals: number, kept: boolean, position = 0): Known => ({
  tokenId,
  contractId: `C${tokenId.slice(1)}`,
  position,
  name,
  pluralName: plural,
  decimals,
  keepsTransferHistory: kept,
  hasShieldedPool: tokenId === TOKEN.gem,
  transferable: true,
});

const transfer = (n: number, direction: TokenTransfer["direction"], counterparty: string, amount: string, daysAgo: number, publicNote: string | null = null): TokenTransfer => ({
  id: `TR${String(n).padStart(3, "0")}`.padEnd(43, "1"),
  direction,
  counterparty,
  amount,
  createdAtMs: NOW_MS - daysAgo * DAY_MS,
  publicNote,
});

/** Platform's tokens with an empty list: what this build ships, no shortlist yet. */
export function tokenWorld(): TokenWorld {
  return {
    known: {
      [TOKEN.gem]: known(TOKEN.gem, "Gem", "Gems", 8, true),
      [TOKEN.ticket]: known(TOKEN.ticket, "Ticket", "Tickets", 0, false, 1),
      [TOKEN.loyalty]: known(TOKEN.loyalty, "Loyalty point", "Loyalty points", 2, true),
      [TOKEN.unnamed]: known(TOKEN.unnamed, "", "", 4, true),
    },
    defaults: [],
    added: {},
    shielded: {},
    reserved: {},
    balances: {},
    unproved: [],
    unverified: [],
    history: {},
  };
}

/** A shortlist of two, a token the user added, balances for `identity` and Gem's transfers. */
export function heldTokens(identity: string, walletId: string): TokenWorld {
  const w = tokenWorld();
  w.defaults = [TOKEN.gem, TOKEN.ticket];
  w.added = { [walletId]: [TOKEN.loyalty] };
  w.shielded = { [walletId]: { [TOKEN.gem]: "76525000000" } };
  w.balances = { [identity]: { [TOKEN.gem]: "1250000000000", [TOKEN.loyalty]: "4250" } };
  w.history = {
    [`${identity} ${TOKEN.gem}`]: [
      transfer(1, "sent", IDENTITY.bob, "25000000000", 1, "Lunch"),
      transfer(2, "received", IDENTITY.alice === identity ? IDENTITY.carol : IDENTITY.alice, "1000000000000", 6),
      transfer(3, "received", IDENTITY.dave, "275000000000", 21),
    ],
  };
  return w;
}

function tokens(w: World): TokenWorld {
  return (w.tokens ??= tokenWorld());
}

interface Listed {
  tokenId: string;
  source: TokenInfo["source"];
  /** `null` when the token is unreadable. */
  info: TokenInfo | null;
  unreadable: TokenUnreadableName | null;
}

function list(w: World, walletId: string): Listed[] {
  const t = tokens(w);
  const out: Listed[] = [];
  const push = (tokenId: string, source: TokenInfo["source"]) => {
    if (out.some((x) => x.tokenId === tokenId)) return;
    const known = t.unverified.includes(tokenId) ? undefined : t.known[tokenId];
    const unreadable = known ? null : t.unverified.includes(tokenId) ? "unverified" : "notFound";
    out.push({ tokenId, source, info: known ? { ...known, source } : null, unreadable });
  };
  for (const id of t.defaults) push(id, "default");
  for (const id of t.added[walletId] ?? []) push(id, "added");
  return out;
}

const BASE58 = /^[1-9A-HJ-NP-Za-km-z]{32,44}$/;

export function tokenHandlers(d: Deps): Handlers {
  const tokenArg = (token: string) => {
    if (!BASE58.test(token.trim())) throw d.fail("invalid_argument", "token is not a base58 identifier");
    return token.trim();
  };
  const quote = (world: World, walletId: string, token: string, amount: string, recipient: string) => {
    d.wallet(world, walletId);
    const info = list(world, walletId).find((x) => x.tokenId === token)?.info;
    if (!info?.hasShieldedPool || !info.transferable || !/^[1-9]\d*$/.test(amount)) throw d.fail("invalid_argument", "invalid shielded token transfer");
    const hrp = world.launch.network.kind === "mainnet" ? "dash1" : "tdash1";
    if (!recipient.toLowerCase().startsWith(hrp) || !/^t?dash1[a-z0-9]{70,}$/i.test(recipient)) throw d.fail("shielded.invalid_address", "invalid shielded address");
    if (BigInt(amount) > BigInt(tokens(world).shielded[walletId]?.[token] ?? "0")) throw d.fail("invalid_argument", "insufficient shielded tokens");
    const fee = "20000000";
    return { credits: "0", feeCredits: fee, totalCredits: fee, expectedDuffs: null, grant: { maxDuffs: 0, maxCredits: fee }, transitions: 1 };
  };
  const authorize = (world: World, walletId: string, grant: string, fee: string) => {
    const purpose = checkGrant(world, grant, walletId, ["platformOp"])?.grant.purpose;
    if (purpose?.kind !== "platformOp") throw d.fail("platform.grant_invalid", "invalid grant");
    if (BigInt(purpose.maxCredits) < BigInt(fee)) throw d.fail("platform.grant_exceeded", "fee exceeds grant");
    requireAsked(world, grant);
    useGrant(world, grant);
  };
  const unavailable = () => d.fail("platform.unavailable", "fixture: Platform can't read the tokens");
  /** `shielded.spend_pending` while an earlier Shielded token transfer of the wallet is held. */
  const settled = (world: World, walletId: string) => {
    if (Object.values(tokens(world).reserved[walletId] ?? {}).some((v) => v !== "0")) throw d.fail("shielded.spend_pending", "fixture: an earlier Shielded spend has not settled");
  };
  const checking = new Set<{ walletId: string; addId: string; drop: () => void }>();
  const added = (world: World, walletId: string, id: string): TokenInfo => {
    const t = tokens(world);
    if (t.unverified.includes(id)) throw d.fail("platform.proof_invalid", "fixture: the token's proof does not verify");
    const found = t.known[id];
    if (!found) throw d.fail("invalid_argument", "Platform has no token with this id");
    t.added[walletId] = [...(t.added[walletId] ?? []), id];
    return { ...found, source: "added" };
  };
  return {
    token_balances: ({ walletId, identity }, { world }) => {
      d.wallet(world, walletId);
      if (identity !== null) d.identityOf(world, walletId, identity);
      const t = tokens(world);
      if (t.failBalances) throw unavailable();
      return list(world, walletId).map(
        ({ tokenId, source, info, unreadable }): TokenBalance => ({
          tokenId,
          source,
          token: info,
          unreadable,
          shieldedBalance: info?.hasShieldedPool ? t.shielded[walletId]?.[tokenId] ?? "0" : null,
          shieldedReserved: t.reserved[walletId]?.[tokenId] ?? "0",
          balance: identity === null || info === null || t.unproved.includes(tokenId) ? null : (t.balances[identity]?.[tokenId] ?? "0"),
        }),
      );
    },
    token_history: ({ walletId, identity, token }, { world }) => {
      d.wallet(world, walletId);
      d.identityOf(world, walletId, identity);
      const id = tokenArg(token);
      const listed = list(world, walletId).find((x) => x.tokenId === id);
      if (!listed) throw d.fail("invalid_argument", "the token is not on this wallet's list");
      const info = listed.info;
      if (!info) throw d.fail("invalid_argument", "Platform has no token with this id");
      const t = tokens(world);
      if (t.failHistory) throw unavailable();
      if (!info.keepsTransferHistory) return { token: info, kept: false, transfers: [] };
      return { token: info, kept: true, transfers: t.history[`${identity} ${id}`] ?? [] };
    },
    token_add: ({ walletId, token, addId }, { world }) => {
      d.wallet(world, walletId);
      const id = tokenArg(token);
      const listed = list(world, walletId).find((x) => x.tokenId === id);
      if (listed?.info) return listed.info;
      if (listed) throw d.fail("invalid_argument", "Platform has no token with this id");
      const wait = tokens(world).checkMs;
      if (wait === undefined) return added(world, walletId, id);
      const answers = wait !== null && wait < TOKEN_READ_BUDGET_MS;
      return new Promise<TokenInfo>((resolve, reject) => {
        const timer = setTimeout(
          () => {
            checking.delete(add);
            if (!answers) reject(d.fail("platform.timeout", "fixture: Platform did not answer the token's check"));
            else {
              try {
                resolve(added(world, walletId, id));
              } catch (e) {
                reject(e);
              }
            }
          },
          answers ? wait : TOKEN_READ_BUDGET_MS,
        );
        const add = {
          walletId,
          addId,
          drop: () => {
            clearTimeout(timer);
            reject(d.fail("platform.cancelled", "fixture: the add was cancelled while it checked"));
          },
        };
        checking.add(add);
      }) as unknown as TokenInfo;
    },
    token_add_cancel: ({ walletId, token, addId }, { world }) => {
      d.wallet(world, walletId);
      tokenArg(token);
      for (const add of checking)
        if (add.walletId === walletId && add.addId === addId) {
          checking.delete(add);
          add.drop();
        }
      return null;
    },
    token_remove: ({ walletId, token }, { world }) => {
      d.wallet(world, walletId);
      const id = tokenArg(token);
      const t = tokens(world);
      if (t.defaults.includes(id)) throw d.fail("invalid_argument", "a default token cannot be removed");
      t.added[walletId] = (t.added[walletId] ?? []).filter((x) => x !== id);
      return null;
    },
    shielded_token_quote: (({ walletId, token, amount, recipient }: { walletId: string; token: string; amount: string; recipient: string }, { world }: { world: World }) => {
      const q = quote(world, walletId, token, amount, recipient);
      settled(world, walletId);
      return q;
    }) as never,
    token_transfer: ({ walletId, identity, token, amount, recipient, source, note, grant }, { world }) => {
      d.wallet(world, walletId);
      if (source === "shielded") {
        if (identity !== null || note !== null) throw d.fail("invalid_argument", "shielded transfers have no identity or public note");
        const t = tokens(world);
        const q = quote(world, walletId, token, amount, recipient);
        settled(world, walletId);
        authorize(world, walletId, grant, q.feeCredits);
        const held = (t.reserved[walletId] ??= {});
        held[token] = String(BigInt(held[token] ?? "0") + BigInt(amount));
        t.shielded[walletId][token] = String(BigInt(t.shielded[walletId][token]) - BigInt(amount));
        if (t.sendUnknown) throw d.fail("platform.broadcast_unknown", "fixture: the transfer's result is unknown", { kind: "artifact", artifact: "shielded token_transfer" });
        return { state: "pending", source, tokenId: token, recipient, amount, id: "" } satisfies TokenTransferOutcome;
      }
      if (!identity || identity === recipient || !BASE58.test(recipient)) throw d.fail("invalid_argument", "invalid identity");

      d.identityOf(world, walletId, identity);
      const id = tokenArg(token);
      const listed = list(world, walletId).find((x) => x.tokenId === id);
      if (!listed?.info) throw d.fail("invalid_argument", "the token is not readable on this wallet");
      if (!/^[1-9]\d*$/.test(amount) || BigInt(amount) >= 1n << 48n || !listed.info.transferable || (note !== null && (!listed.info.keepsTransferHistory || new TextEncoder().encode(note).length > 2048))) throw d.fail("invalid_argument", "amount must be a positive integer");
      if (recipient.trim() === "") throw d.fail("invalid_argument", "recipient is empty");
      const t = tokens(world);
      const current = BigInt(t.balances[identity]?.[id] ?? "0");
      const value = BigInt(amount);
      if (value > current) throw d.fail("platform.insufficient_credits", "insufficient token balance");
      authorize(world, walletId, grant, "300000000");
      t.balances[identity] = { ...(t.balances[identity] ?? {}), [id]: String(current - value) };
      const next = (t.history[`${identity} ${id}`] ?? []).length + 1;
      if (listed.info.keepsTransferHistory) {
        t.history[`${identity} ${id}`] = [
          transfer(next, "sent", recipient.trim(), amount, 0, note),
          ...(t.history[`${identity} ${id}`] ?? []),
        ];
      }
      const outcome: TokenTransferOutcome = {
        id: `TT${String(next).padStart(3, "0")}`.padEnd(43, "1"),
        tokenId: id,
        amount,
        source,
        recipient: recipient.trim(),
        state: "done",
      };
      return outcome;
    },
  };
}
