import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, it } from "vitest";
import { DETAILS, errorMessage, fundingSetAside, heldFundingText, heldText, saysWhy } from "./errorText";
import { CARDSRELAY_CURRENCY_CHANGED, CARDSRELAY_PRICE_CHANGED } from "../screens/giftCards/model";
import type { AppError } from "./generated/types";

const rust = (f: string) => readFileSync(fileURLToPath(new URL(`../../../../rust/crates/${f}`, import.meta.url)), "utf8");
const refused = (message: string) => ({ code: "invalid_argument", message: `invalid argument: ${message}`, data: null }) as AppError;

it("knows the refusals that only the engine's words tell apart, as the engine writes them", () => {
  const sellers = ["mod", "ctx_commands", "bitrefill_commands", "cardsrelay_commands"].map((f) => rust(`dw-app/src/api/gift_cards/${f}.rs`));
  for (const source of sellers) expect(source).toMatch(DETAILS[0][0]);
  expect(rust("dw-app/src/api/dex/mod.rs")).toMatch(DETAILS[1][0]);
  expect(rust("dw-engine/src/send/mod.rs")).toMatch(DETAILS[3][0]);
  expect(sellers[0]).toMatch(DETAILS[2][0]);
  expect(sellers[3]).toContain(CARDSRELAY_PRICE_CHANGED);
  expect(rust("dw-app/src/api/gift_cards/cardsrelay.rs")).toContain(CARDSRELAY_CURRENCY_CHANGED);
  expect(errorMessage(refused("A payment was already started for this CTX order."))).toBe("A payment for this order was already started. Check Activity before you pay again.");
  expect(errorMessage(refused("This swap was already sent. Its deposit address must not be paid again."))).toBe("This swap was already sent. Don't pay its deposit address again.");
  expect(errorMessage(refused("Bitrefill asks for far more DASH than this card is worth. Get a new price."))).toBe("This price is far more than the card is worth. Get a new price.");
  expect(saysWhy(refused("the prepared transaction belongs to another draft"))).toBe(false);
});

it("explains the held amount and its primary reason without leaking it in discreet mode", () => {
  const e = { code: "credits.funding_insufficient", message: "", data: { kind: "duffs", needed: 200_000, available: 100_000, held: 50_000, heldReason: "userLocked" } } as AppError;
  expect(heldFundingText(e, (d) => `${d} duffs`)).toBe("Another 50000 duffs is locked or held. You can unlock coins in Coin selection.");
  expect(heldFundingText(e, String, "••••")).toBe("Another •••• is locked or held. You can unlock coins in Coin selection.");
  for (const reason of ["userLocked", "dust", "masternode", "reserved", "denomination", "unavailable"]) {
    const sentence = heldText(123, reason, String);
    expect(sentence).toContain("Another 123 ");
    expect(heldText(123, reason, String, "#.##")).toBe(sentence?.replace("123", "#.##"));
  }
  // Spending such coins together with others links the wallet's addresses.
  expect(heldText(123, "dust", String)).toMatch(/stay locked to protect your privacy\. To go on, add more Dash/);
  expect(heldText(123, "dust", String)).not.toMatch(/unlock/i);
  expect(heldText(123, "unknown", String)).toBeNull();
  expect(heldText(0, "dust", String)).toBeNull();
});

it("names collateral amounts in whole coins on the active network", () => {
  expect(fundingSetAside("main")).toBe("A coin of 1,000 or 4,000 DASH is set aside for a payment or a masternode. Try again once that is finished.");
  expect(fundingSetAside("test")).toBe(fundingSetAside("main").replace("DASH", "tDASH"));
});

it("shows a sentence the app raises itself, which no plain Error carries", () => {
  const src = fileURLToPath(new URL("..", import.meta.url));
  const files = (readdirSync(src, { recursive: true }) as string[]).filter((f) => /\.tsx?$/.test(f) && !/\.test\.tsx?$/.test(f));
  expect(files.filter((f) => /new Error\(\s*t\(/.test(readFileSync(join(src, f), "utf8"))), "throw `Said`: an Error's own message is never shown").toEqual([]);
});
