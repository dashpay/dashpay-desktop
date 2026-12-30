import { expect, it } from "vitest";
import { creditsToDuffs, type RefusalMasks } from "../api/pending";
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
