// dw-fixture-module: never in a production build (vite.config.ts, noFixtureModules).
// dw-app's payment requests (api/bip70.rs) for the fixture: no network, no certificates. The
// request URL's host picks the answer, so tests and screenshots reach every state:
//
// - `shop.example`: verified ("Example Shop Ltd"), one output, a memo, 15 minutes left;
// - `split.example`: verified, three outputs;
// - `unsigned.example`: not signed;
// - `paid.example`: verified, already paid by this wallet;
// - `wordy.example`: verified, the merchant answers the payment at length;
// - `nack.example`: verified, the merchant does not acknowledge the payment;
// - `expired.example`, `badsig.example`, `untrusted.example`, `mainnet.example`, `big.example`:
//   the matching verification failure;
// - anything else (`offline.example`): the fetch fails, with the link's own address as a fallback.

import type { AppError, Bip70Failure, Bip70Open, Bip70Output, Bip70Request } from "../api/generated/types";
import type { Handlers } from "./handlers";
import type { World } from "./scenarios";

const err = (code: string, message: string): AppError => ({ code, message, data: null }) as AppError;

/** Testnet outputs of the fixture's requests. */
const SHOP = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const SPLIT = ["yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV", "yeRZBWYfeNE4yVUHV4ZLs83Ppn9aMRH57A", SHOP];

interface Template {
  name: string | null;
  memo: string | null;
  outputs: Bip70Output[];
  ack: "acknowledged" | "notAcknowledged";
  /** The merchant's words with its answer; absent: a short thanks. */
  ackMemo?: string;
}

const TEMPLATES: Record<string, Template> = {
  "shop.example": { name: "Example Shop Ltd", memo: "Order #A-1042: 1 × Dash T-shirt", outputs: [{ address: SHOP, amount: 15_000_000 }], ack: "acknowledged" },
  "split.example": {
    name: "Example Market",
    memo: "Basket 77: three sellers",
    outputs: [
      { address: SPLIT[0], amount: 10_000_000 },
      { address: SPLIT[1], amount: 2_500_000 },
      { address: SPLIT[2], amount: 500_000 },
    ],
    ack: "acknowledged",
  },
  "unsigned.example": { name: null, memo: "Invoice 19", outputs: [{ address: SHOP, amount: 4_200_000 }], ack: "acknowledged" },
  "paid.example": { name: "Example Shop Ltd", memo: "Order #A-1001", outputs: [{ address: SHOP, amount: 15_000_000 }], ack: "acknowledged" },
  "wordy.example": {
    name: "Example Shop Ltd",
    memo: "Order #A-1044",
    outputs: [{ address: SHOP, amount: 7_500_000 }],
    ack: "acknowledged",
    ackMemo: Array.from({ length: 12 }, (_, i) => `Item ${i + 1} of your order is packed and leaves our warehouse this week.`).join(" "),
  },
  "nack.example": { name: "Example Shop Ltd", memo: "Order #A-1043", outputs: [{ address: SHOP, amount: 7_500_000 }], ack: "notAcknowledged" },
};

const FAILURES: Record<string, Bip70Failure> = {
  "expired.example": { kind: "expired" },
  "badsig.example": { kind: "badSignature" },
  "untrusted.example": { kind: "untrustedCertificate", expired: false },
  "mainnet.example": { kind: "wrongNetwork", requested: "main" },
  "big.example": { kind: "tooLarge" },
};

interface Open {
  id: string;
  host: string;
  template: Template;
  expiresAt: number;
  /** The host shown, when `host` is a provider order's key. */
  shownHost?: string;
}

interface State {
  seq: number;
  open: Map<string, Open>;
  drafts: Map<number, string>;
  /** Order (host) → txid. */
  paid: Map<string, string>;
}

const states = new WeakMap<World, State>();

function stateOf(world: World): State {
  let s = states.get(world);
  if (!s) {
    s = { seq: 0, open: new Map(), drafts: new Map(), paid: new Map([["paid.example", "ab".repeat(32)]]) };
    states.set(world, s);
  }
  return s;
}

/** dash-qt's `req-` keys (dw-uri `REQUIRED_KEYS`); any other is no request. */
const REQUIRED_KEYS = ["label", "IS", "message", "amount"];

/**
 * The `r=` URL and the address of a `dash:`/`pay:` link. Stricter than dw-app: a link with
 * another `req-` key, an `&` before the `?`, or a `#` is no request.
 */
function parseLink(uri: string): { r: URL | null; address: string } | null {
  const m = /^(dash|pay):([^?&#]*)(?:\?([^#]*))?$/i.exec(uri.trim());
  if (!m) return null;
  const params = new URLSearchParams(m[3] ?? "");
  if ([...params.keys()].some((k) => k.startsWith("req-") && !REQUIRED_KEYS.includes(k.slice(4)))) return null;
  const r = params.get("r");
  if (!r) return null;
  try {
    return { r: new URL(r), address: m[2] };
  } catch {
    return { r: null, address: m[2] };
  }
}

const nowSecs = () => Math.floor(Date.now() / 1000);

function requestOf(o: Open, paidTxid: string | null): Bip70Request {
  const { template: t } = o;
  return {
    id: o.id,
    merchant: t.name ? { kind: "verified", name: t.name } : { kind: "unverified" },
    requestHost: o.shownHost ?? o.host,
    memo: t.memo,
    outputs: t.outputs,
    total: t.outputs.reduce((n, x) => n + x.amount, 0),
    expiresAt: o.expiresAt,
    paidTxid,
  };
}

type SendHandlers = Required<Pick<Handlers, "new_tx_draft" | "draft_set_recipients" | "draft_broadcast">>;

/** Opens a provider order's payment request (a CTX gift card's), keyed by `order`: drafted with
 * `bip70_draft` and sent by the provider's broadcast (`ctx_gift_card_request_broadcast`). */
export function openProviderRequest(world: World, order: string, shownHost: string, name: string | null, outputs: Bip70Output[], ack: Template["ack"], validSecs = 15 * 60): Bip70Request {
  const state = stateOf(world);
  for (const [id, o] of state.open) if (o.host === order) state.open.delete(id);
  const o: Open = { id: `r${++state.seq}`, host: order, shownHost, template: { name, memo: null, outputs, ack }, expiresAt: nowSecs() + validSecs };
  state.open.set(o.id, o);
  return requestOf(o, state.paid.get(order) ?? null);
}

/** The provider order whose request the draft `draft` pays; none for any other draft. */
export function providerOrderOfDraft(world: World, draft: number): string | null {
  const state = stateOf(world);
  const id = state.drafts.get(draft);
  return id === undefined ? null : (state.open.get(id)?.host ?? null);
}

/** Whether the open request `requestId` is the provider order `order`'s. */
export function isProviderRequest(world: World, requestId: string, order: string): boolean {
  return stateOf(world).open.get(requestId)?.host === order;
}

export function paymentRequestHandlers(send: Handlers): Handlers {
  const s = send as SendHandlers;
  const openOf = (world: World, id: string) => {
    const o = stateOf(world).open.get(id);
    if (!o) throw err("uri.payment_request_changed", "the payment request is no longer open; open it again");
    return o;
  };
  return {
    bip70_open: ({ uri }, { world }): Bip70Open => {
      const link = parseLink(uri);
      if (!link) return { kind: "failed", reason: { kind: "invalidLink" }, fallback: null };
      if (!link.r || link.r.protocol !== "https:") return { kind: "failed", reason: { kind: "insecureUrl" }, fallback: null };
      const host = link.r.hostname;
      const failure = FAILURES[host];
      if (failure) return { kind: "failed", reason: failure, fallback: null };
      const template = TEMPLATES[host];
      if (!template) {
        const fallback = link.address ? { address: link.address, amount: null, label: null, message: null, memo: null } : null;
        return { kind: "failed", reason: { kind: "fetchFailed" }, fallback };
      }
      const state = stateOf(world);
      for (const [id, o] of state.open) if (o.host === host) state.open.delete(id);
      const o: Open = { id: `r${++state.seq}`, host, template, expiresAt: nowSecs() + 15 * 60 };
      state.open.set(o.id, o);
      return { kind: "ready", request: requestOf(o, state.paid.get(host) ?? null) };
    },
    bip70_draft: ({ walletId, requestId }, ctx) => {
      const state = stateOf(ctx.world);
      const o = openOf(ctx.world, requestId);
      if (nowSecs() >= o.expiresAt) throw err("uri.payment_request_expired", "payment request past its expiry");
      if (state.paid.has(o.host)) throw err("uri.payment_request_paid", "this payment request already has a payment");
      const handle = s.new_tx_draft({ walletId }, ctx);
      ctx.world.send.drafts[handle].instantSend = true;
      ctx.world.send.drafts[handle].smallChangeToFee = true;
      s.draft_set_recipients({ draft: handle, recipients: o.template.outputs.map((x) => ({ ...x, subtractFeeFromAmount: false, label: null, message: null })), payee: null, acceptEarlier: [] }, ctx);
      state.drafts.set(handle, requestId);
      return handle;
    },
    bip70_broadcast: ({ requestId, draft, prepared }, ctx) => {
      const state = stateOf(ctx.world);
      const o = openOf(ctx.world, requestId);
      const tx = ctx.world.send.prepared[prepared];
      if (state.drafts.get(draft) !== requestId || !tx || tx.draft !== draft) throw err("uri.payment_request_changed", "the payment request is no longer open; open it again");
      const paid = state.paid.get(o.host);
      if (paid && paid !== tx.summary.txid) throw err("uri.payment_request_paid", "this payment request already has a payment");
      state.paid.set(o.host, tx.summary.txid);
      let outcome;
      try {
        outcome = s.draft_broadcast({ draft, prepared }, ctx);
      } catch (e) {
        if (!tx.handedOver) state.paid.delete(o.host);
        throw e;
      }
      const ack = o.template.ack === "acknowledged" ? ({ kind: "acknowledged", memo: o.template.ackMemo ?? "Thank you! Your order is confirmed." } as const) : ({ kind: "notAcknowledged" } as const);
      return { outcome, ack };
    },
  };
}
