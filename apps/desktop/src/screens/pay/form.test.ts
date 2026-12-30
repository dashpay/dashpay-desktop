import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { acknowledge, amountFieldError, amountFieldLine, amountLineOf, beginPayment, beginRetry, dismissNotice, draftClosed, keptPayment, outliving, payAttempt, payFormKey, resetKeptPayments, usePaySheets } from "./form";
import type { Outcome, PayNotice } from "./model";
import { ENTRY_TEXT } from "../../fiat/entry";
import { forgetUnsent, unsentOf, unsentRead } from "./unsent";
import type { DraftApi } from "./useDraft";

const KEY = payFormKey("w");
const SENDING = { amount: 5, fee: 1 };
const unknown: Outcome = { kind: "unknown", text: "No answer.", retry: true, txid: "ab".repeat(32), draft: 1, prepared: 2, amount: 5, fee: 1 };
const sent: Outcome = { kind: "sent", txid: "cd".repeat(32), amount: 5, fee: 1 };

afterEach(() => {
  resetKeptPayments();
  forgetUnsent();
});

describe("the amount field's error", () => {
  it("says a zero or negative amount must be larger than 0, and that unparsed text is not an amount", () => {
    expect(amountFieldError(0, "not an amount")).toBe("The amount to pay must be larger than 0.");
    expect(amountFieldError(-100_000_000, "not an amount")).toBe("The amount to pay must be larger than 0.");
    expect(amountFieldError(null, "not an amount")).toBe("not an amount");
    expect(amountFieldError(1, "not an amount")).toBeNull();
    expect(amountFieldError(undefined, "not an amount")).toBeNull();
  });

  it("does not refuse a zero still being typed on its way to 0.01", () => {
    for (const text of ["0", "0.", "0.0", ",0", "00.000"]) expect(amountFieldError(0, "not an amount", text), text).toBeNull();
    expect(amountFieldError(0, "not an amount", "-0")).toBe("The amount to pay must be larger than 0.");
    expect(amountFieldError(-100_000_000, "not an amount", "-1")).toBe("The amount to pay must be larger than 0.");
  });
});

describe("a payment that outlives its form", () => {
  it("keeps each form's payment apart", () => {
    expect(new Set([payFormKey("w"), payFormKey("w", "c"), payFormKey("w", "d"), payFormKey("v")]).size).toBe(4);
  });

  it("offers no retry once its draft closed with the page, and keeps everything else", () => {
    expect(outliving(unknown)).toEqual({ ...unknown, retry: false });
    expect(outliving(sent)).toBe(sent);
  });

  it("is kept from Send on, before anything was signed", () => {
    const a = beginPayment(KEY, SENDING);
    expect(keptPayment(KEY)).toEqual({ kind: "preparing", attempt: a, sending: SENDING, dismissed: false });
    payAttempt(KEY, a, () => true).release();
    expect(keptPayment(KEY)).toBeNull();
  });

  it("an older payment's late refusal leaves a newer payment's result alone", () => {
    const a = payAttempt(KEY, beginPayment(KEY, SENDING), () => false);
    const bId = beginPayment(KEY, SENDING);
    const b = payAttempt(KEY, bId, () => true);
    b.broadcasting(SENDING);
    b.outcome(sent);
    a.outcome({ kind: "failed", text: "The payment form was closed." });
    a.broadcasting(SENDING);
    a.release();
    expect(keptPayment(KEY)).toEqual({ kind: "result", attempt: bId, outcome: sent, retrying: false, dismissed: false });
    expect(acknowledge(KEY, bId - 1)).toBeNull();
    expect(acknowledge(KEY, bId)).toEqual(sent);
    expect(keptPayment(KEY)).toBeNull();
  });

  it("an unknown result kept just before its page went loses its retry, and a retry under way keeps it busy until it answers", () => {
    const id = beginPayment(KEY, SENDING);
    payAttempt(KEY, id, () => true).outcome(unknown);
    expect(beginRetry(KEY)).toBe(id);
    expect(beginRetry(KEY)).toBeNull();
    draftClosed(KEY);
    expect(keptPayment(KEY)).toMatchObject({ kind: "result", retrying: true, outcome: { kind: "unknown", retry: false } });
    expect(acknowledge(KEY, id)).toBeNull();
    payAttempt(KEY, id, () => false).outcome(unknown);
    expect(keptPayment(KEY)).toMatchObject({ kind: "result", retrying: false, outcome: { kind: "unknown", retry: false } });
    expect(beginRetry(KEY)).toBeNull();
    expect(acknowledge(KEY, id)).toMatchObject({ kind: "unknown", retry: false });
  });

  it("keeps a refusal said as a notice for a form mounted again, until it is dismissed or another payment starts", () => {
    const notice: PayNotice = { kind: "updating", text: "Still checking." };
    const settled: (Outcome | null)[] = [];
    const id = beginPayment(KEY, SENDING);
    payAttempt(KEY, id, () => false, (o) => settled.push(o)).notice(notice);
    expect(settled).toEqual([null]);
    expect(keptPayment(KEY)).toEqual({ kind: "notice", attempt: id, notice });
    // Nothing to acknowledge or retry: it is no result.
    expect(acknowledge(KEY, id)).toBeNull();
    expect(beginRetry(KEY)).toBeNull();
    dismissNotice(KEY);
    expect(keptPayment(KEY)).toBeNull();
    payAttempt(KEY, beginPayment(KEY, SENDING), () => true).notice(notice);
    const next = beginPayment(KEY, SENDING);
    expect(keptPayment(KEY)).toEqual({ kind: "preparing", attempt: next, sending: SENDING, dismissed: false });
  });

  it("ignores an older payment's late notice, and a notice once the payment went to the broadcast", () => {
    const notice: PayNotice = { kind: "updating", text: "Still checking." };
    const old = payAttempt(KEY, beginPayment(KEY, SENDING), () => true);
    const id = beginPayment(KEY, SENDING);
    old.notice(notice);
    expect(keptPayment(KEY)).toEqual({ kind: "preparing", attempt: id, sending: SENDING, dismissed: false });
    const current = payAttempt(KEY, id, () => true);
    current.broadcasting(SENDING);
    current.notice(notice);
    expect(keptPayment(KEY)).toEqual({ kind: "sending", attempt: id, sending: SENDING, dismissed: false });
    dismissNotice(KEY);
    expect(keptPayment(KEY)).toEqual({ kind: "sending", attempt: id, sending: SENDING, dismissed: false });
  });
});

it("releases the sheets of three interrupted Sell Reviews with identical terms", async () => {
  const noop = () => {};
  vi.stubGlobal("window", { HTMLIFrameElement: class {} });
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  const doc = { addEventListener: noop, removeEventListener: noop };
  const root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: doc, addEventListener: noop, removeEventListener: noop } as unknown as Element);
  const client = new QueryClient();
  const draft = {} as DraftApi;
  let sheets!: ReturnType<typeof usePaySheets>;
  function Review({ paymentKey }: { paymentKey: string }) {
    sheets = usePaySheets(paymentKey, "w", draft, noop, null, "visit");
    return null;
  }

  const keys = [1, 2, 3].map((visit) => `dexSell:w:same-quote:${visit}:1`);
  const lateReplies: (() => void)[] = [];
  const failed: Outcome = { kind: "failed", text: "The authorization expired." };
  try {
    for (const paymentKey of keys) {
      await act(async () => root.render(createElement(QueryClientProvider, { client }, createElement(Review, { paymentKey }))));
      const review = sheets;
      await act(async () => {
        const attempt = review.begin(SENDING);
        if (!attempt) throw new Error("The new visit must start a payment");
        lateReplies.push(() => {
          attempt.outcome(failed);
          review.outcome(failed);
        });
      });
    }
    await act(async () => root.render(null));
    lateReplies.forEach((reply) => reply());
    expect(keys.filter((key) => keptPayment(key))).toHaveLength(0);
  } finally {
    await act(async () => root.unmount());
    vi.unstubAllGlobals();
  }
});

describe("a phone's line for the amount the renderer refuses (funds ruling)", () => {
  it("says an amount of 0 or less needs more, and text that is no amount needs the unit", () => {
    expect(amountFieldLine(-100_000_000, "tDASH", "-1")).toBe("Enter more than 0");
    expect(amountFieldLine(0, "tDASH", "00")).toBeNull();
    expect(amountFieldLine(null, "tDASH", "1.2.3")).toBe("Enter an amount in tDASH");
    expect(amountFieldLine(25_000_000, "tDASH", "0.25")).toBeNull();
    expect(amountFieldLine(undefined, "tDASH", "")).toBeNull();
  });

  it("says the fiat entry's refusals in a line, and the estimate's or Max's after the field's", () => {
    const shown = { name: "tDASH" } as Parameters<typeof amountLineOf>[0];
    const amount = (fiat: string | null, error: string | null = null, duffs: number | null | undefined = undefined) =>
      ({ fiat: { error: fiat, currency: "USD" }, error, duffs, text: "" }) as unknown as Parameters<typeof amountLineOf>[1];
    const noMax = { error: null, line: null };
    expect(amountLineOf(shown, amount(ENTRY_TEXT.invalid("USD")), null, noMax)).toEqual({ line: "Enter an amount in USD" });
    expect(amountLineOf(shown, amount(ENTRY_TEXT.tooLarge), null, noMax)).toEqual({ line: "Too large to convert" });
    expect(amountLineOf(shown, amount(null, "x", null), null, noMax)).toEqual({ line: "Enter an amount in tDASH" });
    expect(amountLineOf(shown, amount(null), { line: "Too small to send" }, { error: "No spendable Dash is available.", line: { line: "No Dash to send" } })).toEqual({ line: "Too small to send" });
    expect(amountLineOf(shown, amount(null), null, { error: "No spendable Dash is available.", line: { line: "No Dash to send" } })).toEqual({ line: "No Dash to send" });
    expect(amountLineOf(shown, amount(null), null, noMax)).toBeNull();
  });
});

describe("a payment not sent after Dash moved for it", () => {
  const moved: Outcome = { kind: "failed", text: "Nothing was swapped.", moved: true };
  const failed: Outcome = { kind: "failed", text: "The authorization expired." };
  const noop = () => {};

  async function page(retention: "remount" | "send" | "opened" | "visit", run: (sheets: () => ReturnType<typeof usePaySheets>, leave: () => Promise<void>) => Promise<void>) {
    vi.stubGlobal("window", { HTMLIFrameElement: class {} });
    vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
    const doc = { addEventListener: noop, removeEventListener: noop };
    const root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: doc, addEventListener: noop, removeEventListener: noop } as unknown as Element);
    const client = new QueryClient();
    let sheets!: ReturnType<typeof usePaySheets>;
    function Review() {
      sheets = usePaySheets("k", "w", {} as DraftApi, noop, null, retention);
      return null;
    }
    try {
      await act(async () => root.render(createElement(QueryClientProvider, { client }, createElement(Review))));
      await run(() => sheets, () => act(async () => root.render(null)));
    } finally {
      await act(async () => root.unmount());
      vi.unstubAllGlobals();
    }
  }

  for (const retention of ["send", "opened", "visit"] as const) {
    it(`is kept for its wallet once its page is gone (${retention})`, () =>
      page(retention, async (sheets, leave) => {
        const attempt = sheets().begin(SENDING)!;
        await leave();
        attempt.outcome(moved);
        expect(unsentOf("w")).toEqual(moved);
        expect(unsentOf("v")).toBeNull();
        expect(keptPayment("k")).toBeNull();
        unsentRead("w", unsentOf("w")!);
        expect(unsentOf("w")).toBeNull();
      }));

    it(`is kept where its page went with the result unread, not where it was read (${retention})`, async () => {
      await page(retention, async (sheets, leave) => {
        await act(async () => sheets().begin(SENDING)!.outcome(moved));
        expect(sheets().phase).toMatchObject({ kind: "result", outcome: moved });
        expect(unsentOf("w")).toBeNull();
        await leave();
        expect(unsentOf("w")).toEqual(moved);
      });
      forgetUnsent();
      await page(retention, async (sheets, leave) => {
        await act(async () => sheets().begin(SENDING)!.outcome(moved));
        await act(async () => sheets().done(false));
        await leave();
        expect(unsentOf("w")).toBeNull();
      });
    });

    it(`is dropped with its wallet, before and after it ends (${retention})`, () =>
      page(retention, async (sheets, leave) => {
        const attempt = sheets().begin(SENDING)!;
        await leave();
        forgetUnsent("w");
        attempt.outcome(moved);
        expect(unsentOf("w")).toBeNull();
      }));

    it(`says nothing of one for which no Dash moved (${retention})`, () =>
      page(retention, async (sheets, leave) => {
        const attempt = sheets().begin(SENDING)!;
        await leave();
        attempt.outcome(failed);
        expect(unsentOf("w")).toBeNull();
      }));
  }

  it("stays with a form that shows it when it comes back", () =>
    page("remount", async (sheets, leave) => {
      const attempt = sheets().begin(SENDING)!;
      await leave();
      attempt.outcome(moved);
      expect(unsentOf("w")).toBeNull();
      expect(keptPayment("k")).toMatchObject({ kind: "result", outcome: moved });
    }));

  it("each is read in turn", () =>
    page("visit", async (sheets, leave) => {
      const attempt = sheets().begin(SENDING)!;
      await leave();
      attempt.outcome(moved);
      const second: Outcome = { ...moved, text: "Second." };
      attempt.outcome(second);
      unsentRead("w", unsentOf("w")!);
      expect(unsentOf("w")).toEqual(second);
      forgetUnsent("w");
      expect(unsentOf("w")).toBeNull();
    }));
});
