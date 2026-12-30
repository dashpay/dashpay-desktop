import { readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { expect, it } from "vitest";

// The engine's words are English for the log: a screen says an error with `errorMessage` (api/errorText.ts). Reading
// them to tell one refusal from another is fine, and named here with how many times the file does it.
const READS: Record<string, [number, string]> = {
  "api/backend.ts": [1, "tells an AppError by its shape"],
  "api/errorText.ts": [5, "the lookup itself"],
  "app/selftest.ts": [1, "the self-test's report"],
  "contacts/add.ts": [1, "Refused is the app's own (Said)"],
  "dashpay/connectEntry.ts": [1, "TooLarge is the app's own (Said)"],
  "dashpay/editProfile.ts": [1, "which picture refusal it is"],
  "dashpay/status.ts": [1, "the card's own text of that name"],
  "dashpay/tokens.ts": [1, "which token refusal it is"],
  "masternodes/registration.ts": [1, "whose collateral it is"],
  "onboarding/model.ts": [1, "a close while a wallet opens"],
  "platform/move.ts": [1, "looks the detail up (detailText)"],
  "screens/giftCards/PurchasePane.tsx": [4, "whether an account was signed out, a price changed, or fewer cards are left"],
  "screens/pay/model.ts": [1, "an internal error's detail, under a payment's Details"],
  "screens/pay/scan.ts": [1, "TooLarge is the app's own (Said)"],
};

it("no screen shows an engine error's own message", () => {
  const src = resolve(import.meta.dirname, "..");
  const raw: Record<string, number> = {};
  for (const f of readdirSync(src, { recursive: true, encoding: "utf8" })) {
    if (!/\.tsx?$/.test(f) || /\.test\.|^(fixture|api\/generated)\//.test(f)) continue;
    const code = readFileSync(join(src, f), "utf8").replace(/^\s*(\/\/|\*|\/\*).*$/gm, "").replace(/console\.\w+\([^;]*;/g, "");
    const reads = code.match(/\b(e|ex|err|error|cause|failure|why|\w+\.error)\??\.message\b|\bas \w*Error\w*\)\??\.message\b|\bmessage\??: unknown \}[^;]*\)\??\.message\b|\bString\((e|ex|err|error|cause)\)|\{[^{}]*\bmessage\b[^{}]*\} = (e|ex|err|error|cause)\b|catch \(\{/g);
    if (reads) raw[f] = reads.length;
  }
  const known = Object.fromEntries(Object.entries(READS).map(([f, [n]]) => [f, n]));
  expect(raw, "Use errorMessage(e) from api/errorText.ts; if the message is only compared, say so in READS.").toEqual(known);
});
