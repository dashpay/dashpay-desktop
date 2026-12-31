import { expect, it } from "vitest";
import { coreMaxRefusal, creditsToDuffs, type RefusalMasks } from "../api/pending";
import { connectErrorText } from "../dashpay/connect";
import { disconnectErrorText } from "../dashpay/connectedApps";
import { signErrorText } from "../dashpay/sign";
import { display } from "../format/display";
import { sharedErrorText } from "../masternodes/shared";
import { appError } from "../onboarding/testWorld";
import { fundErrorText } from "../platform/fund";
import { platformShieldErrorText } from "../platform/shield";
import { shieldedErrorText, ShieldedMoveStopped } from "../shielded/flow";

const shown = display({ unit: "dash", decimalDigits: 2 }, { kind: "testnet", dirName: "testnet", unitName: "tDASH" });
const dash = shown.withUnit;
const credits = (c: string) => dash(creditsToDuffs(c));
const short = { kind: "credits", needed: "125175191000", available: "125000000000" } as const;
const duffs = { kind: "duffs", needed: 125175191, available: 125000000 } as const;
const credit = appError("connect.credits", short);
const shield = (error: unknown, masks?: RefusalMasks) => shieldedErrorText(error, credits, dash, "out", false, false, false, false, masks);

it.each([
  ["sign in", () => connectErrorText(credit, "testnet", dash), "You need 0.00175191 tDASH more in your DashPay balance. Top up, then try again."],
  ["sign", () => signErrorText(appError("sign.credits", short), "testnet", dash), "You need 0.00175191 tDASH more in your DashPay balance. Top up, then try again."],
  ["disconnect", () => disconnectErrorText(credit, dash), "You need 0.00175191 tDASH more in your DashPay balance to disable these keys. Top up, then try again."],
  ["shared", () => sharedErrorText(appError("send.amount_exceeds_balance", duffs), { network: "testnet", dash }), "This wallet doesn't have enough coins for this: 1.25 tDASH available."],
  ["fund", () => fundErrorText(appError("credits.funding_insufficient", duffs), credits, dash), "Not enough Dash in your wallet: 1.25175191 tDASH needed with the fee, 1.25 tDASH available."],
  ["Platform", () => platformShieldErrorText(appError("platform.insufficient_credits", short), credits), "Not enough on Platform: 1.25175191 tDASH needed with the fee, 1.25 tDASH available."],
  ["Shielded", () => shield(appError("shielded.insufficient_funds", short)), "Not enough in Shielded: 1.25175191 tDASH needed with the fee, 1.25 tDASH available."],
  ["notes", () => shield(appError("shielded.too_many_notes", { kind: "spendNotes", notes: 51, max: 50, most: short.available })), "That's too many Shielded amounts for one move. Move up to 1.25 tDASH first, then the rest."],
  ["minimum", () => shield(appError("shielded.below_minimum", { kind: "number", value: 1190000 })), "Too small: the smallest amount is 0.0000119 tDASH."],
] as const)("keeps the exact refusal with balances shown for %s", (_, read, original) => {
  expect(read()).toBe(original);
});

it("distinguishes a balance-derived ceiling from a minimum and a completed amount", () => {
  const masks = { balance: shown.masked() };
  const range = appError("shielded.below_minimum", { kind: "creditRange", min: "1190000", max: short.available });
  expect(shield(range, masks)).toBe(`Move up to ${shown.masked()}.`);
  expect(shield(range)).toBe("Move up to 1.25 tDASH.");
  const stopped = new ShieldedMoveStopped(short.needed, short.available, null);
  expect(shield(stopped, masks)).toBe(shield(stopped).replace("1.25 tDASH", shown.masked()));
  expect(shield(stopped, masks)).toContain("1.25175191 tDASH");
});

it.each([
  ["Dash in your wallet", (masks: RefusalMasks) => fundErrorText(appError("credits.funding_insufficient", duffs), credits, dash, undefined, masks)],
  ["on Platform", (masks: RefusalMasks) => platformShieldErrorText(appError("platform.insufficient_credits", short), credits, undefined, masks)],
  ["in Shielded", (masks: RefusalMasks) => shield(appError("shielded.insufficient_funds", short), masks)],
] as const)("keeps a typed cost but hides a Max cost %s", (where, read) => {
  const balance = shown.masked();
  const words = (needed: string) => `Not enough ${where}: ${needed} needed with the fee, ${balance} available.`;
  expect(read({ balance })).toBe(words("1.25175191 tDASH"));
  expect(read({ balance, needed: balance })).toBe(words(balance));
});

it("keeps the network minimum when Max cannot move enough", () => {
  const error = appError("credits.below_minimum", { kind: "maxMinimum", min: 56001, duffs: 3852, leftDuffs: 0, arrivingDuffs: 0, arrivingClears: false, arrivingBlock: null, heldDuffs: 0, otherArrivingDuffs: 0 });
  expect(coreMaxRefusal(error, true, dash, shown.masked())).toBe(`Max can move only ${shown.masked()}, which is less than the smallest amount, 0.00056001 tDASH.`);
});

it("sends the person to Repair for an earlier move that may have been sent, for Max as for an amount", () => {
  const error = appError("platform.broadcast_unknown", { kind: "artifact", artifact: "x" });
  const platform = (all: boolean) => fundErrorText(error, credits, dash, { request: { kind: "add", duffs: 0, all } });
  const shielded = (max: boolean) => shieldedErrorText(error, credits, dash, "add", null, max);
  for (const said of [platform, shielded]) {
    expect(said(true)).toBe(said(false));
    expect(said(true)).toContain("Open Tools ▸ Repair to settle it");
  }
});
