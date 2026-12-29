import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, it } from "vitest";
import { DETAILS, errorMessage, saysWhy } from "./errorText";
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

it("shows a sentence the app raises itself, which no plain Error carries", () => {
  const src = fileURLToPath(new URL("..", import.meta.url));
  const files = (readdirSync(src, { recursive: true }) as string[]).filter((f) => /\.tsx?$/.test(f) && !/\.test\.tsx?$/.test(f));
  expect(files.filter((f) => /new Error\(\s*t\(/.test(readFileSync(join(src, f), "utf8"))), "throw `Said`: an Error's own message is never shown").toEqual([]);
});
