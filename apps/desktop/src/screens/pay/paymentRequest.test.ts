import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { Backend } from "../../api/backend";
import type { Bip70Open, Bip70Request, NetworkInfo } from "../../api/generated/types";
import { BackendContext, keys } from "../../api/queries";
import { useDisplay } from "../../format/display";
import { flatten } from "../../i18n/core";
import { en } from "../../i18n/en";
import { ConfirmSheet } from "./ConfirmSheet";
import { confirmedOf, failureText as sendFailureText, type Sending } from "./model";
import { ackNote, countdown, expiryText, failureText, paymentRequestRefused, requestErrorText, requestLive, secondsLeft, type RequestFacts } from "./paymentRequest";
import { RequestPanel, requestSpec, type RequestView } from "./PaymentRequestPay";
import type { DraftApi } from "./useDraft";

// Details drawn open: what the review keeps there is in its markup too.
vi.mock("../../components/DetailsSheet", () => ({ DetailsSheet: ({ children }: { children: ReactNode }) => children }));

const NETWORK: NetworkInfo = { kind: "testnet", dirName: "testnet", unitName: "tDASH" };
const NOW = Date.UTC(2026, 11, 6, 12, 0, 0);
const NOW_SECS = NOW / 1000;
const A = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const B = "yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV";
const C = "yeRZBWYfeNE4yVUHV4ZLs83Ppn9aMRH57A";

const request = (patch: Partial<Bip70Request> = {}): Bip70Request => ({
  id: "r1",
  merchant: { kind: "verified", name: "Example Shop Ltd" },
  requestHost: "shop.example",
  memo: "Order A-1042",
  outputs: [{ address: A, amount: 15_000_000 }],
  total: 15_000_000,
  expiresAt: NOW_SECS + 15 * 60,
  paidTxid: null,
  ...patch,
});

function render(node: ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } });
  client.setQueryData(keys.wallets, [{ walletId: "w1", label: "Main", watchOnly: false }]);
  client.setQueryData(keys.lockStatus, { locked: false, retryAfterSecs: 0 });
  client.setQueryData(keys.paymentAuth, false);
  return renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: {} as Backend }, node)));
}

const noop = () => undefined;

function Panel({ view, watchOnly = false, problem = null, sentBefore = false }: { view: RequestView; watchOnly?: boolean; problem?: string | null; sentBefore?: boolean | null }) {
  const shown = useDisplay(NETWORK);
  return createElement(RequestPanel, { view, shown, nowMs: NOW, problem, canReview: true, watchOnly, sentBefore, onReview: noop, onRetry: noop, onFallback: noop, onBack: noop });
}

const panel = (view: RequestView, extra: { watchOnly?: boolean; problem?: string | null; sentBefore?: boolean | null } = {}) => render(createElement(Panel, { view, ...extra }));
const text = (html: string) => html.replace(/<[^>]+>/g, " ").replace(/&#x27;/g, "'").replace(/&quot;/g, '"').replace(/&amp;/g, "&").replace(/\s+/g, " ");

describe("payment request copy", () => {
  it("says every failure in words, never a code", () => {
    const reasons: Extract<Bip70Open, { kind: "failed" }>["reason"][] = [
      { kind: "invalidLink" },
      { kind: "insecureUrl" },
      { kind: "fetchFailed" },
      { kind: "tooLarge" },
      { kind: "malformed" },
      { kind: "unsupportedSignature" },
      { kind: "badSignature" },
      { kind: "untrustedCertificate", expired: false },
      { kind: "untrustedCertificate", expired: true },
      { kind: "expired" },
      { kind: "wrongNetwork", requested: "main" },
      { kind: "unsupportedOutput" },
      { kind: "invalidAmount" },
      { kind: "noPaymentUrl" },
    ];
    const texts = reasons.map(failureText);
    expect(new Set(texts).size).toBe(texts.length);
    for (const t of texts) expect(t).not.toMatch(/pay\.request|\{|credits|#\d/i);
    expect(failureText({ kind: "wrongNetwork", requested: "main" })).toContain("(main)");
    expect(failureText({ kind: "badSignature" })).toMatch(/signature/);
    expect(failureText({ kind: "untrustedCertificate", expired: true })).toMatch(/expired/);
  });

  it("keeps the catalog free of credits", () => {
    const strings = [...flatten({ pay: { request: en.pay.request } }).values()].flatMap((m) => (typeof m === "string" ? [m] : Object.values(m)));
    expect(strings.length).toBeGreaterThan(30);
    for (const s of strings) expect(s).not.toMatch(/credits|#\d/i);
  });

  it("says the merchant's answer with the sent payment", () => {
    expect(ackNote({ kind: "acknowledged", memo: "Thanks" })).toEqual({ note: "The merchant confirmed the payment.", memo: "Thanks" });
    expect(ackNote({ kind: "acknowledged", memo: null })).toEqual({ note: "The merchant confirmed the payment." });
    expect(ackNote({ kind: "notAcknowledged" })?.note).toMatch(/Sent, but the merchant may not have been told/);
    expect(ackNote({ kind: "noPaymentUrl" })).toBeUndefined();
  });

  it("reads dw-app's payment request refusals", () => {
    const e = (code: string) => ({ code, message: code, data: null });
    expect(requestErrorText(e("uri.payment_request_expired"))).toMatch(/expired/);
    expect(requestErrorText(e("uri.payment_request_paid"))).toMatch(/Nothing was sent again/);
    expect(requestErrorText(e("uri.payment_request_changed"))).toMatch(/no longer open/);
    expect(requestErrorText(e("send.no_peers"))).toBeNull();
    expect(sendFailureText(e("uri.payment_request_paid"), "test")).toBe(requestErrorText(e("uri.payment_request_paid")));
  });
});

describe("payment request expiry", () => {
  it("counts down and refuses once it passed", () => {
    const at = NOW_SECS + 90;
    expect(secondsLeft(at, NOW)).toBe(90);
    expect(countdown(90)).toBe("1:30");
    expect(countdown(3_725)).toBe("1:02:05");
    expect(expiryText(at, NOW)).toBe("in 1:30");
    expect(expiryText(at, at * 1000)).toBe("Expired");
    expect(expiryText(null, NOW)).toBe("Does not expire");
    expect(requestLive(at, at * 1000 - 1)).toBe(true);
    expect(requestLive(at, at * 1000)).toBe(false);
    expect(requestLive(null, NOW)).toBe(true);
  });

  it("refuses Send for an expired request only", () => {
    const facts: RequestFacts = { merchant: { kind: "unverified" }, requestHost: "h", memo: null, expiresAt: NOW_SECS };
    expect(paymentRequestRefused({ paymentRequest: facts }, NOW)).toBe(true);
    expect(paymentRequestRefused({ paymentRequest: { ...facts, expiresAt: NOW_SECS + 1 } }, NOW)).toBe(false);
    expect(paymentRequestRefused({}, NOW)).toBe(false);
  });
});

describe("payment request panel", () => {
  it("shows the verified merchant, memo, every output, total and expiry", () => {
    const html = panel({
      kind: "ready",
      request: request({
        outputs: [
          { address: A, amount: 10_000_000 },
          { address: B, amount: 2_500_000 },
          { address: C, amount: 500_000 },
        ],
        total: 13_000_000,
      }),
    });
    const t = text(html);
    expect(t).toContain("Example Shop Ltd");
    expect(t).toContain("Verified");
    expect(t).toContain("shop.example");
    expect(t).toContain("Order A-1042");
    expect(t).toContain("Send to (3)");
    for (const a of [A, B, C]) expect(html).toContain(`<span class="address-full">${a}</span>`);
    expect(html).toContain('data-testid="pay-request-total"');
    expect(t).toContain("in 15:00");
    expect(html).toContain('data-testid="pay-request-review"');
    expect(html).not.toContain("pay-request-unverified-note");
  });

  it("says an unsigned request is not verified, naming only its host", () => {
    const html = panel({ kind: "ready", request: request({ merchant: { kind: "unverified" }, requestHost: "unsigned.example" }) });
    const t = text(html);
    expect(t).toContain("Not verified");
    expect(t).toContain("Send only if you trust unsigned.example");
    expect(t).not.toContain("Example Shop Ltd");
    expect(html).not.toContain('data-testid="pay-request-host"');
  });

  it("offers no payment for a paid, expired or watch-only request", () => {
    const paid = panel({ kind: "ready", request: request({ paidTxid: "ab".repeat(32) }) });
    expect(paid).toContain('data-testid="pay-request-paid"');
    expect(paid).toContain('data-testid="pay-request-paid-txid"');
    expect(paid).not.toContain('data-testid="pay-request-review"');
    const expired = panel({ kind: "ready", request: request({ expiresAt: NOW_SECS }) });
    expect(expired).toContain('data-testid="pay-request-expired"');
    expect(text(expired)).toContain("Expired");
    expect(expired).not.toContain('data-testid="pay-request-review"');
    const watch = panel({ kind: "ready", request: request() }, { watchOnly: true });
    expect(watch).toContain('data-testid="pay-request-watch-only"');
    expect(watch).not.toContain('data-testid="pay-request-review"');
  });

  it("offers the link's address only after a fetch failure", () => {
    const fallback = { address: A, amount: 15_000_000, label: null, message: null, memo: null };
    const fetchFailed = panel({ kind: "failed", open: { kind: "failed", reason: { kind: "fetchFailed" }, fallback } });
    expect(fetchFailed).toContain('data-testid="pay-request-fallback"');
    expect(fetchFailed).toContain('data-testid="pay-request-retry"');
    expect(text(fetchFailed)).toContain(failureText({ kind: "fetchFailed" }));
    expect(fetchFailed).not.toContain('data-testid="pay-request-fallback-sent"');
    const sent = panel({ kind: "failed", open: { kind: "failed", reason: { kind: "fetchFailed" }, fallback } }, { sentBefore: true });
    expect(text(sent)).toContain("already sent to this address");
    const checking = panel({ kind: "failed", open: { kind: "failed", reason: { kind: "fetchFailed" }, fallback } }, { sentBefore: null });
    expect(checking).toMatch(/<button[^>]*disabled=""[^>]*data-testid="pay-request-fallback"|<button[^>]*data-testid="pay-request-fallback"[^>]*disabled=""/);
    expect(checking).not.toContain("pay-request-fallback-sent");
    const badSig = panel({ kind: "failed", open: { kind: "failed", reason: { kind: "badSignature" }, fallback: null } });
    expect(badSig).not.toContain('data-testid="pay-request-fallback"');
    expect(panel({ kind: "failed", open: { kind: "failed", reason: { kind: "badSignature" }, fallback: null } }, { sentBefore: true })).not.toContain("pay-request-fallback-sent");
    expect(text(badSig)).toContain(failureText({ kind: "badSignature" }));
  });

  it("names the host while it loads", () => {
    expect(text(panel({ kind: "loading", host: "shop.example" }))).toContain("Getting the payment request from shop.example");
    expect(text(panel({ kind: "loading", host: null }))).toContain("Getting the payment request…");
  });
});

describe("payment request confirm sheet", () => {
  const confirm = (facts: RequestFacts, r: Bip70Request) => {
    const spec = requestSpec(r)!;
    const estimate = { fee: 226, sizeBytes: 226, inputCount: 1, change: 1_000_000, totalSent: r.total, leftOver: 0, earlier: [], waitsForIncoming: false, spendsFullyMixed: false };
    const draft: DraftApi = { paymentRequest: facts, estimate: vi.fn(), open: vi.fn(), prepare: vi.fn(), broadcast: vi.fn(), abandon: vi.fn(), createUnsigned: vi.fn(), close: vi.fn() };
    return render(
      createElement(ConfirmSheet, {
        confirmed: confirmedOf(spec.recipient, estimate, spec.change, spec.more),
        spec,
        coins: { coins: "any", selected: [], fee: { kind: "recommended", targetBlocks: 6 }, changeAddress: null },
        walletId: "w1",
        network: NETWORK,
        draft,
        returnFocus: () => null,
        onCancel: noop,
        onOutcome: noop,
        onSend: (_s: Sending) => ({ broadcasting: vi.fn(), outcome: vi.fn(), notice: vi.fn(), release: vi.fn() }),
      }),
    );
  };

  it("shows who asks, the memo, the expiry and every output, with no Create Unsigned", () => {
    vi.useFakeTimers({ now: NOW });
    try {
      const r = request({ outputs: [{ address: A, amount: 10_000_000 }, { address: B, amount: 5_000_000 }], total: 15_000_000 });
      const html = confirm({ merchant: r.merchant, requestHost: r.requestHost, memo: r.memo, expiresAt: r.expiresAt }, r);
      const t = text(html);
      expect(html).toContain('data-testid="pay-confirm-request-merchant"');
      expect(t).toContain("Example Shop Ltd");
      expect(t).toContain("Order A-1042");
      expect(t).toContain("in 15:00");
      expect(html).toContain(`<span class="address-full">${A}</span>`);
      expect(html).toContain(`<span class="address-full">${B}</span>`);
      expect(html).toContain('data-testid="pay-confirm-fee-mode"');
      expect(html).not.toContain('data-testid="pay-confirm-unsigned"');
      expect(html).not.toContain('data-testid="pay-confirm-request-expired"');
    } finally {
      vi.useRealTimers();
    }
  });

  it("shows an unsigned request a provider's order named as that provider's, with no warning", () => {
    vi.useFakeTimers({ now: NOW });
    try {
      const r = request({ merchant: { kind: "unverified" }, requestHost: "pay.ctx.com" });
      const html = confirm({ merchant: r.merchant, requestHost: r.requestHost, memo: r.memo, expiresAt: r.expiresAt, provider: "CTX" }, r);
      const t = text(html);
      expect(html).toContain('data-testid="pay-confirm-request-name"');
      expect(t).toContain("CTX");
      expect(html).toContain('data-testid="pay-confirm-request-host"');
      expect(t).toContain("pay.ctx.com");
      expect(t).not.toContain("Not verified");
      expect(html).not.toContain('data-testid="pay-confirm-request-unverified"');
    } finally {
      vi.useRealTimers();
    }
  });

  it("warns about an unsigned request and refuses Send once it expired", () => {
    vi.useFakeTimers({ now: NOW });
    try {
      const r = request({ merchant: { kind: "unverified" }, requestHost: "unsigned.example", expiresAt: NOW_SECS - 1 });
      const html = confirm({ merchant: r.merchant, requestHost: r.requestHost, memo: r.memo, expiresAt: r.expiresAt }, r);
      expect(html).toContain('data-testid="pay-confirm-request-unverified"');
      expect(html).toContain('data-testid="pay-confirm-request-expired"');
      expect(html).toMatch(/<button[^>]*data-testid="pay-confirm-send"[^>]*disabled=""|<button[^>]*disabled=""[^>]*data-testid="pay-confirm-send"/);
    } finally {
      vi.useRealTimers();
    }
  });
});
