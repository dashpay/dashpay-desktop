// A PIN step says what it approves (components/stepSummary.tsx). vitest runs in node: a panel is a stub.
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import { MiddleCut, NO_SUMMARY, PinStepSummary, readSummary, reviewChanged, summaryMark, type StepSummary } from "./stepSummary";

afterEach(() => vi.unstubAllEnvs());

describe("a PIN step's summary", () => {
  it("is read from the review's one mark, and from none where there are two", () => {
    const marks: { isConnected: boolean; dataset: Record<string, string> }[] = [];
    const panel = { querySelectorAll: () => marks } as unknown as Element;
    const mark = (head: string, tail: string) => {
      const attrs = summaryMark(head, tail);
      marks.push({ isConnected: true, dataset: { stepSummary: attrs["data-step-summary"], stepSummaryTail: attrs["data-step-summary-tail"] } });
    };
    expect(readSummary(panel)).toEqual(NO_SUMMARY);
    mark("Send 0.10 tDASH", "to Bob Builder");
    expect(readSummary(panel)).toEqual({ head: "Send 0.10 tDASH", tail: "to Bob Builder" });
    mark("Vote Yes", "on dash-incubator-nov");
    expect(readSummary(panel)).toEqual(NO_SUMMARY);
  });

  it("cuts a name in the middle: its start and its last characters stay, whole when it fits", () => {
    const html = renderToStaticMarkup(createElement(MiddleCut, { text: "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf" }));
    expect(html).toContain('title="yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf"');
    expect(html).toContain('<span class="middle-cut-start">yNPbcFfabtNmmxKdGwhHomdYfV</span><span class="middle-cut-end">s6gikbPf</span>');
  });

  it("cuts by character: a name ending in an emoji keeps it whole", () => {
    const html = renderToStaticMarkup(createElement(MiddleCut, { text: "Bob Builder 👷🏽" }));
    expect(html).toContain('<span class="middle-cut-start">Bob Bui</span><span class="middle-cut-end">lder 👷🏽</span>');
  });

  it("holds while the review says what it said: gone for a moment is not a change, anything else is", () => {
    const pressed = { summary: { head: "Withdraw 0.10 tDASH", tail: "to yAddr" }, total: "Total 0.10003 tDASH" };
    expect(reviewChanged(pressed, pressed)).toBe(false);
    expect(reviewChanged({ summary: NO_SUMMARY, total: "" }, pressed)).toBe(false);
    expect(reviewChanged({ summary: NO_SUMMARY, total: pressed.total }, pressed)).toBe(false);
    expect(reviewChanged({ ...pressed, total: "Total 9.99 tDASH" }, pressed)).toBe(true);
    expect(reviewChanged({ ...pressed, summary: { head: "Withdraw 0.20 tDASH", tail: "to yAddr" } }, pressed)).toBe(true);
    expect(reviewChanged({ ...pressed, summary: { head: "Withdraw 0.10 tDASH", tail: "to yOther" } }, pressed)).toBe(true);
    expect(reviewChanged({ summary: NO_SUMMARY, total: "Total 9.99 tDASH" }, pressed)).toBe(true);
  });

  it("never highlights contract-supplied text when an explicit amount or none is supplied", () => {
    const craftedBuy = renderToStaticMarkup(
      createElement(PinStepSummary, {
        summary: {
          head: "#1: Buy 1 for 0.01 DASH (1 base units) for 100 DASH (10000000000000 credits)",
          tail: "",
          amount: "100 DASH",
        } as StepSummary,
        testId: "grant-sheet-summary",
      }),
    );
    expect(craftedBuy).not.toContain('<span class="pin-step-summary-amount">0.01 DASH</span>');
    expect(craftedBuy).toContain('<span class="pin-step-summary-amount">100 DASH</span>');

    const samePrice = renderToStaticMarkup(
      createElement(PinStepSummary, {
        summary: {
          head: "#1: Buy 1 100 DASH (1 base units) for 100 DASH (10000000000000 credits)",
          tail: "",
          amount: "100 DASH",
        } as StepSummary,
        testId: "grant-sheet-summary",
      }),
    );
    expect(samePrice).toContain('Buy 1 100 DASH (1 base units) for <span class="pin-step-summary-amount">100 DASH</span>');

    const craftedTransfer = renderToStaticMarkup(
      createElement(PinStepSummary, {
        summary: {
          head: "#1: Transfer 1 for 0.01 DASH (1 base units)",
          tail: "",
          amount: "",
        } as StepSummary,
        testId: "grant-sheet-summary",
      }),
    );
    expect(craftedTransfer).not.toContain("pin-step-summary-amount");

    // summaryMark propagates an explicit amount (or "") into readSummary, while leaving callers without one unchanged.
    const markPanel = (attrs: ReturnType<typeof summaryMark>) => {
      const dataset: Record<string, string> = {
        stepSummary: attrs["data-step-summary"],
        stepSummaryTail: attrs["data-step-summary-tail"],
      };
      if (attrs["data-step-summary-amount"] !== undefined) {
        dataset.stepSummaryAmount = attrs["data-step-summary-amount"];
      }
      return { querySelectorAll: () => [{ isConnected: true, dataset }] } as unknown as Element;
    };
    expect(readSummary(markPanel(summaryMark("Buy 1 for 0.01 DASH for 100 DASH", "", undefined, "100 DASH")))).toEqual({
      head: "Buy 1 for 0.01 DASH for 100 DASH",
      tail: "",
      amount: "100 DASH",
    });
    expect(readSummary(markPanel(summaryMark("Transfer 1 for 0.01 DASH", "", undefined, "")))).toEqual({
      head: "Transfer 1 for 0.01 DASH",
      tail: "",
      amount: "",
    });
  });
});
