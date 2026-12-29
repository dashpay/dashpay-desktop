import { describe, expect, it } from "vitest";
import { exact, formatWithUnit, unitName, type Chain, type Unit } from "../format/amount";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { grantCapDuffs, lineDuffs, lineForGrant, NO_STEP_LINE, PinStepLine } from "./sheet";

describe("a PIN step's line against its grant", () => {
  it("reads a figure exactly as the app draws it, to the duff", () => {
    expect(lineDuffs("0.20162852 tDASH")).toBe(20_162_852n);
    expect(lineDuffs("1.845 tDASH")).toBe(184_500_000n);
    expect(lineDuffs("12 345.5 mDASH")).toBe(1_234_550_000n);
    expect(lineDuffs("1.25 μtDASH")).toBe(125n);
    expect(lineDuffs("4 200 duffs")).toBe(4_200n);
    expect(lineDuffs("1845 DASH")).toBe(184_500_000_000n);
  });

  it("reads nothing it does not draw: another separator, a sign, a comma, a second number, too many decimals, no unit", () => {
    for (const figure of [
      "1 845 tDASH",
      "1 845 tDASH",
      "1 845 tDASH",
      "1,845 tDASH",
      "−1.845 tDASH",
      "-1.845 tDASH",
      "+1.845 tDASH",
      "2 1.5 tDASH",
      "1.5 tDASH 2",
      "0.123456789 tDASH",
      "1.845  tDASH",
      "1.845",
      "••••",
      "12.00 USD",
      "1 8450 tDASH",
    ])
      expect(lineDuffs(figure), JSON.stringify(figure)).toBeNull();
  });

  it("reads back every unit's own drawing on both chains", () => {
    const amounts = [0, 1, 99, 100_000, 20_162_852, 184_500_000, 123_456_789_012];
    for (const unit of ["DASH", "mDASH", "uDASH", "duffs"] as Unit[])
      for (const chain of ["main", "test"] as Chain[])
        for (const duffs of amounts) {
          expect(lineDuffs(formatWithUnit(unit, duffs, false, "standard", chain)), `${unit} ${chain} ${duffs}`).toBe(BigInt(duffs));
          expect(lineDuffs(`${exact(duffs, false, unit)} ${unitName(unit, chain)}`), `exact ${unit} ${chain} ${duffs}`).toBe(BigInt(duffs));
        }
  });

  it("takes a grant's duffs and its credits rounded up to the duff; a grant without an amount has no cap", () => {
    expect(grantCapDuffs([{ kind: "spend", maxDuffs: 150_000_226 }])).toBe(150_000_226n);
    expect(grantCapDuffs([{ kind: "platformOp", maxDuffs: 1_000, maxCredits: "20161851001" }])).toBe(20_162_852n);
    expect(grantCapDuffs([{ kind: "governance" }])).toBeNull();
    expect(grantCapDuffs([])).toBeNull();
  });

  it("shows the review's total only when its figure is the grant's cap", () => {
    const spend = [{ kind: "spend" as const, maxDuffs: 184_500_000 }];
    const line = (figure: string) => ({ label: "Total, up to", figure, text: `Total, up to ${figure}` });
    expect(lineForGrant(line("1.845 tDASH"), spend)).toEqual(line("1.845 tDASH"));
    expect(lineForGrant(line("1.844 tDASH"), spend)).toBe(NO_STEP_LINE);
    expect(lineForGrant(line("1.845 tDASH"), [{ kind: "governance" }])).toBe(NO_STEP_LINE);
    // A label ending in a digit never joins the figure.
    expect(lineForGrant({ label: "You pay 2", figure: "2 1.845 tDASH", text: "You pay 2 1.845 tDASH" }, spend)).toBe(NO_STEP_LINE);
    expect(lineForGrant(NO_STEP_LINE, spend)).toBe(NO_STEP_LINE);
  });

  it("draws the figure isolated left to right after the review's words, so right to left it keeps the review's order", () => {
    const html = renderToStaticMarkup(createElement(PinStepLine, { line: { label: "الإجمالي", figure: "12\u2009345.5 mDASH", text: "الإجمالي 12 345.5 mDASH" }, testId: "line" }));
    expect(html).toBe('<p class="pin-step-line" data-testid="line">الإجمالي <bdi dir="ltr">12\u2009345.5 mDASH</bdi></p>');
    expect(renderToStaticMarkup(createElement(PinStepLine, { line: NO_STEP_LINE, testId: "line" }))).toBe('<p class="pin-step-line" data-testid="line"></p>');
  });
});
