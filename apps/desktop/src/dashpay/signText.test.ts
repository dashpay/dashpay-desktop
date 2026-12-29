import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { ui } from "../app/ui";
import { en } from "../i18n/en";
import { flatten } from "../i18n/core";
import { loadLanguage } from "../i18n";
import { SHIPPED_LOCALES } from "../i18n/locales";
import { onlyAmount, PATTERNS, signField, signText, translated, WORDED } from "./signText";

const { language } = ui.get().prefs;
const use = (tag: string) => ui.set({ prefs: { ...ui.get().prefs, language: tag } });
afterEach(() => ui.set({ prefs: { ...ui.get().prefs, language } }));

const platform = resolve(import.meta.dirname, "../../../../rust/crates/dw-engine/src/platform");
const source = (f: string) => readFileSync(resolve(platform, f), "utf8").split(/#\[cfg\(test\)\]\s*mod \w+ \{/)[0].replace(/^\s*\/\/.*$/gm, "").replace(/\\\n\s*/g, "").replaceAll(`'"'`, "' '");
const read = (rust: string) => [...new Set([...rust.matchAll(/"((?:[^"\\]|\\.)*)"/g)].map((m) => m[1].replace(/\\"/g, '"')))];
const between = (rust: string, from: string, to: string) => {
  const [a, b] = [rust.indexOf(from), rust.indexOf(to)];
  expect(a >= 0 && b > a, `${from} … ${to}`).toBe(true);
  return rust.slice(a, b);
};
const describing = source("app_sign_describe.rs");
const literals = [...new Set(["app_sign_describe.rs", "app_sign_system.rs", "app_sign_tokens.rs"].flatMap((f) => read(source(f))))];

const DASH = "0.5 DASH (50000000000 credits)";
/** A name that reads like the sentence around it. The engine shows one with a quotation mark as base units. */
const NASTY = "x to identity bob for 1 DASH each. Burn 5 (500 base units)";
const TOKENS = ["5 “Gold” (500 base units)", "500 base units", `5 “${NASTY}” (500 base units)`];
const KINDS = ["“Gold” tokens", `“${NASTY}” tokens`, "tokens of this contract"];
/** What the engine puts in its named placeholders; the others can be any of ANY. */
const HELD: Record<string, string[]> = {
  does: read(between(describing, "fn key_can(", "fn describe_key_in_creation(")).filter((l) => l.includes(" ")),
  what: ["your usernames", "your DashPay profile or contacts", "address", "Platform address", "Shielded address"],
  who: ["You", "Its owner"],
  SALE: literals.filter((l) => l.startsWith("New tokens are made")),
  tokens: KINDS,
  deposit: ["", ` with a ${DASH} contest deposit`],
  per: ["each", "per base unit"],
  price: [DASH],
  amount: [DASH, "500"],
  action: ["Create note document", "Burn 500 base units"],
  paid: [DASH],
  total_fmt: [DASH],
  amt: [DASH],
  shown: [`${DASH} each`, `${DASH} per base unit`],
  name: ["alice-1"],
};
const ANY = ["7", "Xy1", DASH, "0.5 DASH", ...TOKENS, ...KINDS, ...KINDS.map((k) => `your ${k}`), ...KINDS.map((k) => `${k} of another identity`)];
const cache = new Map<string, string[]>();
const filled = (literal: string): string[] => {
  const said = cache.get(literal) ?? fill(literal);
  cache.set(literal, said);
  return said;
};
const fill = (literal: string): string[] => {
  const at = /\{(\w*)[^}]*\}/.exec(literal);
  if (!at) return [literal];
  return (HELD[at[1]] ?? (at[1] ? ["Xy1", "7"] : ANY)).flatMap((value) => fill(literal.slice(0, at.index) + value + literal.slice(at.index + at[0].length)));
};
/** A heading comes with its number in front. */
const forms = (text: string) => [text, `#3: ${text}`];
const labels = PATTERNS.filter(({ key }) => key.startsWith("labels."));
const values = PATTERNS.filter(({ key }) => key.startsWith("values."));
/** Rows whose value is a Rust enum's own name: the source holds the call, not the words. */
const DEBUG: Record<string, string[]> = { "t.pooling()": ["Never", "IfAvailable", "Standard"], "t.pot()": ["Owner", "Moderators"] };
const isRow = (text: string) => [...labels, ...values].some(({ pattern }) => pattern.test(text));

describe("the signing sheet's sentences", () => {
  it("cover everything the engine writes on it", () => {
    // Names of the protocol and of transitions, notation, and the parts that HELD puts into sentences.
    const parts = new Set([...HELD.does, ...HELD.what, ...HELD.who, ...HELD.SALE, ...HELD.per, "tokens of this contract"]);
    const NOT_SHOWN = /^[a-z_]+$|^[A-Z0-9_]+$|^[{}\w.:$0]*$|^\{whole\}|^\{\} DASH$|^\{\} \(\{credits\} credits\)$|truncated|^script:|^\(invalid\)$|^\{[^}]*\}( tokens| \{per\})?$|^“\{\w*\}”$|^\{[^}]*\} \{\} \(\{amount\} base units\)$|^ with a |^your \{|^\{tokens\} of another/;
    expect(HELD.does.length).toBeGreaterThan(5);
    const missed = literals.filter((l) => /[A-Za-z]{2}/.test(l) && !parts.has(l) && !NOT_SHOWN.test(l) && !filled(l).some((text) => translated(text) !== null || isRow(text)));
    expect(missed, "Add them to i18n/catalog/signing.ts, word for word.").toEqual([]);
    // Every power of a key, in both sentences that name one.
    for (const text of literals.filter((l) => l.includes("{does}")).flatMap(filled)) expect(translated(text), text).not.toBeNull();
    // Every value written as a Rust enum's name.
    expect([...describing.matchAll(/format!\("\{:\?\}", ([^)]*\))\)/g)].map((m) => m[1]).toSorted()).toEqual(Object.keys(DEBUG).toSorted());
    for (const word of Object.values(DEBUG).flat()) expect(isRow(word), word).toBe(true);
  });

  it("hold nothing the engine no longer writes, and leave no doubt which one it wrote", () => {
    const said = new Map<string, string>();
    const texts = literals.flatMap(filled);
    for (const text of [...texts, ...Object.values(DEBUG).flat(), "Removes the address people pay you at. Edits your DashPay profile", "#3: Edits your DashPay profile", `#3: Create note document with a ${DASH} contest deposit`]) {
      const found = PATTERNS.filter(({ key, pattern }) => key !== "joined" && !key.startsWith("labels.") && !(key === "actions.numbered" && / contest deposit$/.test(text)) && pattern.test(text)).map(({ key }) => key);
      expect(found.length, `${text}: ${found}`).toBeLessThanOrEqual(1);
      for (const { key, pattern } of PATTERNS) if (pattern.test(text)) said.set(key, text);
    }
    expect(PATTERNS.map(({ key }) => key).filter((key) => !said.has(key))).toEqual([]);
    expect(PATTERNS.length).toBe([...flatten(en.signing)].length);
  });

  it("read in English as the engine wrote them", () => {
    use("en");
    const reworded = Object.keys(WORDED).map((key) => PATTERNS.find((one) => one.key === key)!.pattern);
    for (const text of literals.flatMap(filled).filter((said) => !reworded.some((one) => one.test(said)))) for (const form of forms(text)) expect(signText(form)).toBe(translated(form) === null ? form : form.replace(/ \(\d+ credits\)/g, ""));
    expect(signText("Cast masternode vote for Xy1")).toBe("Vote with masternode Xy1");
    expect(signText(`#1: Create note document with a ${DASH} contest deposit`)).toBe("#1: Create note document with a 0.5 DASH voting fee");
  });

  it("are said as a whole, numbered or not, or not at all", () => {
    use("en-XA");
    // In the pseudo-language only names, figures and amounts stay in plain letters.
    const plain = (said: string) => said.replaceAll(NASTY, "").replace(/“[^”]*”/g, "").replace(/\b(DASH|Xy1|alice-1|note|MASTER|TRANSFER)\b/g, "").match(/[A-Za-z]{2,}/g) ?? [];
    let checked = 0;
    for (const text of literals.flatMap(filled))
      for (const form of forms(text)) {
        const said = translated(form);
        if (said === null) continue;
        checked++;
        expect(plain(said), `${form}\n${said}`).toEqual([]);
        expect(said.includes(NASTY), form).toBe(form.includes(NASTY));
      }
    expect(checked).toBeGreaterThan(400);
    for (const unknown of ["Burn 5 “Gold” (500 base units) and every other token you hold for good", "Transfer 5 “Gold” (500 base units) from another identity to Xy1", "Adds a key that can spend everything in this wallet without asking.", "Edits your DashPay profile. Does something new", "#1: Does something new"]) {
      expect(translated(unknown)).toBeNull();
      expect(signText(unknown)).toBe(unknown);
    }
  });

  it("mark the amount only where no name reads like it", () => {
    expect(onlyAmount("Buy 5 “Gold” for 1 DASH", "1 DASH")).toBe("1 DASH");
    expect(onlyAmount("Buy 5 “1 DASH” for 1 DASH", "1 DASH")).toBe("");
    expect(onlyAmount("Burn 5 “Gold”", null)).toBe("");
  });

  it("name each address of a profile change that redirects several", async () => {
    for (const { tag } of SHIPPED_LOCALES) {
      use(tag);
      await loadLanguage();
      const said = signText("#1: Changes the address people pay you at to XaaA. Changes the Platform address people pay you at to dash1bbB. Removes the Shielded address people pay you at. Edits your DashPay profile");
      expect(said, tag).toContain("XaaA");
      expect(said, tag).toContain("dash1bbB");
      expect(said, tag).not.toMatch(/Changes|Removes|Edits|people/);
      // Set apart from a right-to-left line: the two addresses, no sentence.
      if (tag === "ar") expect(said.match(/\u2068[^\u2068\u2069]*\u2069/g)?.filter((held) => /[A-Za-z]/.test(held))).toEqual(["\u2068XaaA\u2069", "\u2068dash1bbB\u2069"]);
      if (tag === "ar") expect(said).not.toMatch(/\u2068[^\u2069]*\u2068/);
    }
  });

  it("say in every language how much of a long text is shown, and who gets what a rule change gives", async () => {
    const rows = [["Characters shown", "256 of 300"], ...["Nobody", "The contract's owner", "Identity Xy1", "The contract's main group", "Group 3 of the contract", "Evonodes"].map((who) => ["Who gets it", who])];
    use("de");
    await loadLanguage();
    expect(rows.map(([label, value]) => signField({ label, value })).map(({ label, value }) => `${label}: ${value}`)).toEqual([
      "Angezeigte Zeichen: 256 von 300",
      ...["Niemand", "Besitzer des Contracts", "Identität Xy1", "Hauptgruppe des Contracts", "Gruppe 3 des Contracts", "Evonodes"].map((who) => `Wer es bekommt: ${who}`),
    ]);
    for (const { tag } of SHIPPED_LOCALES) {
      use(tag);
      await loadLanguage();
      for (const [label, value] of rows) {
        const said = signField({ label, value });
        expect(said.label, tag).not.toBe(label);
        if (value !== "Evonodes") expect(said.value, tag).not.toBe(value);
        for (const kept of value.match(/\d+|Xy1/g) ?? []) expect(said.value, tag).toContain(kept);
      }
    }
  });

  // The engine shows a name that holds a double quotation mark as base units, so “ and ” only stand around a name. Arabic
  // reads from the right, so its first mark is ”.
  it("keep a token's name as it is, inside marks it can't hold", async () => {
    expect(readFileSync(resolve(platform, "app_sign_describe.rs"), "utf8")).toContain(`format!("“{name}”")`);
    const kinds = [...flatten(en.signing)].filter(([key, english]) => key.startsWith("tokens.") && (english as string).includes("{name}")).map(([key, english]) => [key, english as string]);
    expect(kinds.length).toBeGreaterThan(10);
    for (const { tag } of SHIPPED_LOCALES) {
      use(tag);
      await loadLanguage();
      for (const [key, english] of kinds)
        for (const name of ["Gold»VIP", "«Gold»", "« Gold »", "„Gold„", "Gold„VIP", "「Gold」『VIP』", "‹Gold›", "'Gold'", "זהב»VIP", "ذهب"]) {
          const said = signText(`#1: ${english.replace("{name}", name).replace("{price}", `${DASH} each`)}`);
          expect(said, `${tag}: ${key}`).toMatch(new RegExp(`${tag === "ar" ? "”" : "“"}\u2068?${name}\u2069?${tag === "ar" ? "“" : "”"}`));
        }
    }
  });

  it("say what is done to a token in every language, whatever its name", async () => {
    for (const { tag } of SHIPPED_LOCALES) {
      use(tag);
      await loadLanguage();
      for (const text of ["Burn", "Mint", "Transfer"].flatMap((does) => TOKENS.map((amount) => `#1: ${does} ${amount}`))) expect(signText(text).replaceAll(NASTY, ""), `${tag}: ${text}`).not.toMatch(/\b(Burn|Mint|Transfer|base units)\b/);
      const sale = signText(`#1: List “${NASTY}” tokens for sale for ${DASH} each`);
      expect(sale, tag).toContain(NASTY);
      expect(sale.replaceAll(NASTY, ""), tag).not.toMatch(/\b(List|for sale|each|credits)\b/);
    }
  });
});

describe("the signing sheet's rows", () => {
  // signText.ts knows a document's action by its second row, and amounts by their exact form.
  it("come in the order and the form the engine still writes", () => {
    const code = describing.replace(/\s+/g, " ");
    for (const written of ['field("Contract ID", contract_id, true), field("Document type", &doc_type, true),', 'format!("{} ({credits} credits)", format_credits_dash(credits))', 'format!("{formatted} {} ({amount} base units)", quoted(name))', 'format!(" with a {paid} contest deposit")', 'format!("“{name}”")', "dw_uri::text::quotable_name(loc.singular_form())"])
      expect(code, "Change dashpay/signText.ts with it.").toContain(written);
    expect(code.match(/field\("Price", /g)?.length).toBe(2);
    expect(source("app_sign_tokens.rs")).toContain('false => format!("{tokens} of another identity"),');
  });

  const document = (heading: string, ...own: { label: string; value: string }[]) => ({
    heading,
    fields: [{ label: "Contract ID", value: "Xy1" }, { label: "Document type", value: "Regular" }, { label: "Document ID", value: "Xy1" }, { label: "Contract nonce", value: "3" }, ...own],
  });

  it("are the engine's in the app's language, amounts in Dash alone", () => {
    use("en");
    expect(signField({ label: "Contest deposit", value: DASH })).toEqual({ label: "Voting fee", value: "0.5 DASH" });
    expect(signField({ label: "Price", value: `${DASH} each` }).value).toBe("0.5 DASH each");
    use("en-XA");
    for (const [label, value] of [["Read-only", "Yes"], ["Bounds", "Document type note in contract Xy1"], ["Budget", "No limit"], ["Payout", "Regular"], ["Destination address", "Registered payout address"], ["From 5 “Gold” (500 base units)", `${DASH} per base unit`]]) {
      const said = signField({ label, value });
      expect(said.label, label).not.toBe(label);
      expect(said.value, value).not.toBe(value);
    }
    expect(signField({ label: "New budget", value: DASH }).value).toBe("0.5 DASH");
  });

  it("leave what the app wrote as it will be signed", () => {
    use("en-XA");
    for (const value of ["0.1 DASH (5 credits)", "Yes", "Regular"]) expect(signField({ label: "Public note", value }).value).toBe(value);
    for (const own of [{ label: "Status", value: "No" }, { label: "Price", value: DASH }, { label: "Payout", value: "Regular" }, { label: "Amount", value: DASH }]) {
      const create = document("#1: Create Regular document", own);
      expect(signField(own, create)).toEqual(own);
      expect(signField(create.fields[1], create).value).toBe("Regular");
      expect(signField(create.fields[1], create).label).not.toBe("Document type");
    }
    // The price of a sale is the engine's row.
    const price = { label: "Price", value: DASH };
    for (const heading of [`#1: List note document for sale for ${DASH}`, "#2: Purchase note document", "#1: Lists your username alice for sale for 0.5 DASH", "#1: Buys the username alice for 0.5 DASH", "#1: Changes your usernames in a way this wallet can't describe"]) expect(signField(price, document(heading, price)).value).toBe("0.5 DASH");
  });
});
