import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

// Every place that hands a payment over says whom it is to, where that is known. They are listed here with what each
// says: a new one has to be added.

const SRC = join(import.meta.dirname, "../..");
const files = (readdirSync(SRC, { recursive: true }) as string[])
  .map((f) => f.replaceAll("\\", "/"))
  .filter((f) => /\.tsx?$/.test(f) && !/\.test\.tsx?$/.test(f) && !/^(fixture|api)\//.test(f));

/** The argument lists of the calls of `name` in `text`, each on one line. */
function callsOf(name: string, text: string): string[] {
  const found: string[] = [];
  for (const m of text.matchAll(new RegExp(`(?<!function )\\b${name}\\(`, "g"))) {
    let depth = 1;
    let at = m.index + m[0].length;
    for (; depth > 0 && at < text.length; at++) depth += "([{".includes(text[at]) ? 1 : ")]}".includes(text[at]) ? -1 : 0;
    found.push(text.slice(m.index + m[0].length, at - 1).replace(/\s+/g, " ").trim());
  }
  return found;
}
const where = (name: string) => files.flatMap((f) => callsOf(name, readFileSync(join(SRC, f), "utf8")).map((args) => ({ file: f, args })));

/** The engine calls that pay somebody else, where each is made, and the argument that says whom. */
const HANDS_OVER: Record<string, { file: string; says: string }[]> = {
  draftSetRecipients: [{ file: "screens/pay/useDraft.ts", says: "spec.payee, accept" }],
  draftSetContactRecipient: [{ file: "screens/pay/useDraft.ts", says: "spec.payee ?? knownContact(r.contact), accept" }],
  contactPay: [{ file: "screens/pay/fromBalance.ts", says: "payee: knownContact(this.contact), acceptEarlier }" }],
  platformSend: [{ file: "platform/send.ts", says: "payee, acceptEarlier" }],
  shieldPayment: [{ file: "screens/pay/sendRouteFlow.ts", says: "tip ? { identity: tip.identity, username: tip.username } : null, acceptEarlier" }],
  shieldedSend: [{ file: "shielded/flow.ts", says: "r.tip ? { identity: r.tip.identity, username: r.tip.username } : null, r.acceptEarlier ?? []" }],
  // The flow refuses one to a username before it asks for an approval.
  sendRouteStart: [{ file: "screens/pay/sendRouteFlow.ts", says: "quote.recipient" }],
};

/** Who a draft pays, by the page that makes it. */
const DRAFTS: Record<string, string> = {
  "screens/pay/Pay.tsx": "knownPayee",
  "screens/pay/PaymentRequestPay.tsx": "null",
  "screens/giftCards/Checkout.tsx": "null",
  "screens/giftCards/CtxCheckout.tsx": "null",
  "screens/giftCards/BitrefillCheckout.tsx": "null",
  "screens/dex/DexPage.tsx": "null",
};

describe("whom a payment is to", () => {
  it.each(Object.entries(HANDS_OVER))("%s is told by each of its callers", (name, callers) => {
    const calls = where(`\\w+\\.${name}`);
    expect(calls.map((c) => c.file)).toEqual(callers.map((c) => c.file));
    for (const [i, c] of calls.entries()) expect(c.args).toContain(callers[i].says);
  });

  it("is an address alone for a two-step payment", () => {
    const flow = readFileSync(join(SRC, "screens/pay/sendRouteFlow.ts"), "utf8");
    expect(flow.indexOf('if (tip && quote.source !== "core") throw new TipChanged();')).toBeGreaterThan(0);
  });

  it("is said by every page that makes a draft", () => {
    const calls = where("draftSpec");
    const payee = (args: string) => args.split(/, (?=\w+(?:, (?:DEFAULT_ADVANCED|spends)))/)[1]?.split(", ")[0];
    expect(Object.fromEntries(calls.map((c) => [c.file, payee(c.args)]))).toEqual(DRAFTS);
    expect(calls).toHaveLength(Object.keys(DRAFTS).length);
  });
});
