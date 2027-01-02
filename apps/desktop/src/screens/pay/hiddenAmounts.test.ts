import { expect, it } from "vitest";
import { creditsToDuffs, type RefusalMasks } from "../../api/pending";
import { ui } from "../../app/ui";
import { display } from "../../format/display";
import { appError } from "../../onboarding/testWorld";
import { sendErrorText as platform, sendRefusalText } from "../../platform/send";
import { fromErrorText } from "./fromBalance";
import { failureText, sendErrorText } from "./model";
import { routeErrorText } from "./sendRouteFlow";

const shown = display({ unit: "dash", decimalDigits: 2 }, { kind: "testnet", dirName: "testnet", unitName: "tDASH" });
const balance = shown.masked();
const credits = (c: string) => shown.withUnit(creditsToDuffs(c));
const short = { kind: "credits", needed: "125175191000", available: "125000000000" } as const;
const duffs = { kind: "duffs", needed: 125175191, available: 125000000 } as const;
const shielded = appError("shielded.insufficient_funds", short);
const insufficient = appError("platform.insufficient_credits", short);

it.each([
  ["Platform estimate", (m: RefusalMasks) => platform(insufficient, credits, null, null, m)],
  ["Platform refusal", (m: RefusalMasks) => sendRefusalText(insufficient, credits, null, null, m)],
  ["Platform contact", (m: RefusalMasks) => fromErrorText(insufficient, null, credits, null, m)],
  ["Shielded contact", (m: RefusalMasks) => fromErrorText(shielded, null, credits, null, m)],
  ["Shielded route", (m: RefusalMasks) => routeErrorText(shielded, "start", { ...shown, duffs: shown.withUnit, unit: shown.amountUnit, credits, ...m })],
  ["selected coins", (m: RefusalMasks) => routeErrorText(appError("shielded.funding_insufficient", duffs), "start", { ...shown, duffs: shown.withUnit, unit: shown.amountUnit, credits, ...m }, "core", true)],
] as const)("%s masks available and keeps needed only for a typed amount", (_, read) => {
  const clear = read({});
  expect(clear).toContain("1.25175191 tDASH");
  expect(clear).toContain("1.25 tDASH");
  const typed = clear.replace("1.25 tDASH", balance);
  expect(read({ balance })).toBe(typed);
  expect(read({ balance, needed: balance })).toBe(typed.replace("1.25175191 tDASH", balance));
});

it("masks both lengths of the normal and mixed refusals, including a failed payment", ({ onTestFinished }) => {
  const { discreet } = ui.get();
  onTestFinished(() => ui.set({ discreet }));
  const mix = { mixed: true, mixing: false, stalled: false };
  const over = appError("send.amount_exceeds_balance", duffs);
  const mixed = appError("send.insufficient_mixed_funds", duffs);
  for (const error of [over, mixed]) {
    ui.set({ discreet: false });
    const clear = sendErrorText(error, "test", "DASH", mix)!;
    const failure = failureText(error, "test");
    ui.set({ discreet: true });
    const hidden = sendErrorText(error, "test", "DASH", mix)!;
    expect(failureText(error, "test")).toBe(failure.replace("1.25 tDASH", balance));
    expect(clear.text).toContain("1.25 tDASH");
    expect(hidden.text).toBe(clear.text.replace("1.25 tDASH", balance));
    expect(hidden.line?.line).toBe(error === over ? "At most #.##" : "Only #.## mixed");
  }
});
