import { readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { isValidElement, type ReactNode } from "react";
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { asEnglish, faults, FIX, LOCALES, localeFaults, nativeFiles, PERMISSIONS, pluralForms, readState, sourceHash, staleKeys, type State } from "../../scripts/i18n-lib.mjs";
import { DEFAULT_PREFS, ui } from "../app/ui";
import { byTag, LANGUAGES, loadLanguage, systemLanguage, t, type Language } from "./index";
import { flatten, type Message } from "./core";
import { en } from "./en";
import { SHIPPED_LOCALES } from "./locales";
import { TRANSLATED } from "./testing";

// Whole languages are compared: under a second alone, several on a busy machine.
vi.setConfig({ testTimeout: 30_000 });

const state = readState(SHIPPED_LOCALES.map((l) => l.tag));
/** The languages held to everything English says. */
const COMPLETE = TRANSLATED.filter((l) => l.complete);

function renderNodes(node: ReactNode): string {
  if (node == null || typeof node === "boolean") return "";
  if (typeof node === "string" || typeof node === "number") return String(node);
  if (Array.isArray(node)) return node.map(renderNodes).join("");
  if (isValidElement<{ children?: ReactNode; dir?: string }>(node)) {
    const inner = renderNodes(node.props.children);
    if (typeof node.type === "string") {
      const dir = node.props.dir ? ` dir=${node.props.dir}` : "";
      return `[${node.type}${dir}:${inner}]`;
    }
    return inner;
  }
  return "";
}

afterEach(() => ui.set({ prefs: DEFAULT_PREFS }));

/** A locale's own word for a transfer: what its Transfer in and Transfer out share at their start or end. */
function transferNoun(into: string, out: string): string {
  let start = 0;
  while (start < into.length && into[start] === out[start]) start++;
  let end = 0;
  while (end < into.length && into.at(-1 - end) === out.at(-1 - end)) end++;
  const words = (start >= end ? into.slice(0, start) : into.slice(into.length - end)).trim().split(/\s+/);
  return (start >= end ? words[0] : words.at(-1)!).replace(/[.\s]/g, "");
}

/** Whether a locale's Internal names a transfer in its own words. */
function namesTransfer(overrides: Record<string, unknown>): boolean {
  const noun = transferNoun(String(overrides["activity.tax.transferIn"]), String(overrides["activity.tax.transferOut"]));
  return String(overrides["activity.tax.internal"]).toLocaleLowerCase().includes(noun.toLocaleLowerCase());
}

describe("every shipped language", () => {
  it("is measured against the English the app shows", () => {
    expect([...state.english]).toEqual([...state.catalog.map((m) => [m.key, m.en])]);
    expect(new Map(state.english)).toEqual(flatten(en));
  });

  it("has a file, and every file a language", () => {
    const files = readdirSync(LOCALES).filter((f) => f.endsWith(".json") && f !== "sources.json" && f !== "same.json");
    expect(files.sort()).toEqual(SHIPPED_LOCALES.map((l) => `${l.tag}.json`).sort());
  });

  // The checks here and in the tool read the files from disk; the app loads each by its own import.
  it.each(SHIPPED_LOCALES)("loads $tag from its own file, as it is checked here", async ({ tag }) => {
    const own = state.locales.get(tag)!.entries;
    const loaded: Record<string, Message> = await byTag(tag)!.file!.load();
    expect(Object.keys(own).length).toBeGreaterThan(0);
    const differ = Object.keys({ ...own, ...loaded }).filter((key) => JSON.stringify(loaded[key]) !== JSON.stringify(own[key]));
    expect(differ.slice(0, 3), `${differ.length} texts are not ${tag}.json's`).toEqual([]);
  });

  // English that changed takes its translations with it, and a new text needs one in every language: the same
  // command writes both out for translation (docs/design/LOCALIZATION.md, "Translations").
  it.each(SHIPPED_LOCALES)("says in $tag everything English says, as it says it now", ({ tag, complete }) => {
    const found = localeFaults(state, tag, complete);
    expect(found, `${tag}: ${found.length} translations are missing, stale or broken. Run: ${FIX}\nand follow what it prints.`).toEqual([]);
  });

  // A new language may ship unfinished: it stays a choice in Settings, and is named here until it is whole. Never put a
  // finished one back.
  const UNFINISHED: string[] = [];
  it("is whole, unless it is named here", () => {
    expect(SHIPPED_LOCALES.filter((l) => !l.complete).map((l) => l.tag)).toEqual(UNFINISHED);
  });

  it("follows the system by itself only where it is wholly translated", () => {
    for (const l of SHIPPED_LOCALES) {
      expect(systemLanguage([l.tag]).tag).toBe(l.complete ? l.tag : "en");
    }
  });
});

describe("the native files", () => {
  it("say what the catalogs say", () => {
    for (const [file, content] of nativeFiles(state)) expect(readFileSync(file, "utf8") === content, `${file} is out of date. Run: ${FIX}`).toBe(true);
  });

  it("cover every sentence iOS asks a permission with, its English the plist's", () => {
    for (const plist of ["Info.ios.plist", "gen/apple/dw-app_iOS/Info.plist"]) {
      const text = readFileSync(resolve(import.meta.dirname, "../../../../rust/crates/dw-app", plist), "utf8");
      const asked = [...text.matchAll(/<key>(\w+UsageDescription|StoresNearby)<\/key>\s*<string>([^<]*)<\/string>/g)];
      expect(Object.fromEntries(asked.map(([, key, sentence]) => [key, sentence])), plist).toEqual(Object.fromEntries(Object.entries(PERMISSIONS).map(([name, key]) => [name, state.english.get(key)])));
    }
  });

  it("name nothing but the app on Android, which no language translates", () => {
    const strings = readFileSync(resolve(import.meta.dirname, "../../../../rust/crates/dw-app/gen/android/app/src/main/res/values/strings.xml"), "utf8");
    expect([...strings.matchAll(/<string[^>]*>([^<]*)</g)].map((m) => m[1])).toEqual(['"DashPay"', '"DashPay"']);
  });
});

describe("the check", () => {
  // A few texts are enough here: the whole catalog is measured above.
  const few = new Map([...state.english].filter(([key]) => key.startsWith("common.")));
  const small: State = { ...state, english: few, same: {}, locales: new Map([...state.locales].map(([tag, l]) => [tag, { ...l, entries: Object.fromEntries(Object.entries(l.entries).filter(([key]) => few.has(key))) }])) };
  for (const tag of small.locales.keys()) small.same[tag] = (state.same[tag] ?? []).filter((key) => few.has(key));
  const withEnglish = (key: string, text: Message): State => ({ ...small, english: new Map(few).set(key, text) });

  it("fails every language whose translation belongs to an older English text", () => {
    const changed = withEnglish("common.cancel", "Stop");
    expect(staleKeys(changed)).toEqual(["common.cancel"]);
    for (const l of SHIPPED_LOCALES.filter((l) => l.complete)) expect(localeFaults(changed, l.tag, true)).toEqual(["common.cancel belongs to an older English text"]);
    expect(sourceHash("Cancel")).not.toBe(sourceHash("Cancel."));
  });

  it("fails a complete language that lacks a new text, and one that keeps a removed one", () => {
    for (const l of SHIPPED_LOCALES.filter((l) => l.complete)) {
      expect(localeFaults(withEnglish("common.brandNew", "New"), l.tag, true)).toEqual(["common.brandNew is not translated"]);
      const english = new Map(few);
      english.delete("common.cancel");
      expect(localeFaults({ ...small, english }, l.tag, true)).toEqual(["common.cancel is no English key"]);
    }
  });

  it("finds a lost or invented placeholder, tag, number, name, line or space", () => {
    const wrong: [string, string][] = [
      ["Pay {amount} to {name}", "Zahle {amount}"],
      ["Pay {amount}", "Zahle {amount} an {name}"],
      ["Pay {amount}", "Zahle {amount"],
      ["Read the <link>guide</link>", "Lies die Anleitung"],
      ["Read the <link>guide</link>", "Lies </link>die Anleitung<link>"],
      ["Holds 1,000 DASH", "Enthält 100 DASH"],
      ["It takes a while.", "Es dauert 5 Minuten."],
      ["The fee is 1.5 DASH.", "Die Gebühr ist 15 DASH."],
      ["You need 1,000 DASH.", "Du brauchst 1.000 mDASH."],
      ["Send Dash with DashPay.", "Mit DashPay senden."],
      ["Your money is lost.", "Your money is lost!"],
      ["Your money is lost. This can't be undone.", "Dein Geld."],
      ["Sent with InstantSend", "Mit Sofortversand gesendet"],
      ["One\ntwo", "Eins zwei"],
      ["Total: ", "Gesamt:"],
      ["Help at https://dash.org", "Hilfe unter https://dash.example"],
      ["Total", " "],
      ["Total", "\u202dGesamt"],
      ["Not sent", "Not sent"],
      ["Your money is lost", "Your money is Lost"],
      ["This coin can't be recovered.", "This coin can't be recovered now."],
      ["Delete the wallet? This can't be undone.", "Wallet löschen?"],
    ];
    for (const [text, to] of wrong) expect(faults("de", text, to), to).not.toEqual([]);
    const right: [string, string][] = [
      ["Pay {amount} to {name}", "Zahle an {name} {amount}"],
      ["Holds 1,000 DASH", "Enthält 1.000 DASH"],
      ["The fee is 1.5 DASH.", "Die Gebühr ist 1,5 DASH."],
      ["It takes about a minute.", "Es dauert etwa 1 Minute."],
      ["{count} / {total} DASH", "{count} / {total} DASH"],
    ];
    for (const [text, to] of right) expect(faults("de", text, to), to).toEqual([]);
    // One sentence of several left as it was, in any script.
    for (const [tag, to] of [["de", "Deine Zahlung wurde vielleicht gesendet. Don't pay again."], ["fr", "Votre paiement a peut-être été envoyé. Don’t pay again."], ["ru", "Платёж мог быть отправлен. Don't pay again."]] as const) {
      const english = tag === "fr" ? "Your payment may have been sent. Don’t pay again." : "Your payment may have been sent. Don't pay again.";
      expect(faults(tag, english, to), to).toEqual([expect.stringContaining("pay again")]);
    }
    expect(faults("de", "Status", "Status")).toHaveLength(1);
    expect(faults("de", "Status", "Status", true)).toEqual([]);
    expect(faults("de", "Status", "Zustand", true)).toHaveLength(1);
    const minutes = { one: "{count} min", other: "{count} min" };
    expect(asEnglish("pl", minutes)).toEqual({ one: "{count} min", few: "{count} min", many: "{count} min", other: "{count} min" });
    expect(faults("pl", minutes, asEnglish("pl", minutes), true)).toEqual([]);
    expect(faults("ru", "Not sent", "Ne otpravleno")).toHaveLength(1);
    expect(faults("ru", "Your money is lost. This can't be undone.", "Ваши Your money is lost. This can't be undone.")).toHaveLength(1);
    expect(faults("ko", "Send Dash", "Dash를 보내기")).toEqual([]);
    // Only a legal text stays English as a whole.
    expect(faults("de", "Your money is lost forever.", "Your money is lost forever.", true)).toHaveLength(1);
    expect(faults("de", "Your balance is {balance}.", "Your balance is {balance}.", true)).toHaveLength(1);
    expect(faults("de", "I understand that I need this phrase", "I understand that I need this phrase", true)).toHaveLength(1);
    // The phone's shorter name takes the desktop's place in a text: an ending written onto it would stay.
    expect(faults("tr", "Restart DashPay Desktop", "DashPay Desktop'ı yeniden başlat")).toHaveLength(1);
  });

  it("asks for each language's plural forms, with the count in every form that stands for several numbers", () => {
    const peers = { one: "1 peer", other: "{count} peers" };
    expect(pluralForms("de").needed).toEqual(["other", "one"]);
    expect(pluralForms("ja").needed).toEqual(["other"]);
    expect([...pluralForms("ru").needed].sort()).toEqual(["few", "many", "one", "other"]);
    expect([...pluralForms("ar").needed].sort()).toEqual(["few", "many", "one", "other", "two", "zero"]);
    expect(faults("de", peers, { one: "1 Peer", other: "{count} Peers" })).toEqual([]);
    expect(faults("de", peers, { one: "1 Peer", other: "Peers" })).toEqual(["other: lacks {count}"]);
    expect(faults("de", peers, "{count} Peers")).toHaveLength(1);
    const hours = { one: "Wait 24 hours for {count} payment", other: "Wait 24 hours for {count} payments" };
    expect(faults("de", hours, { one: "Warte 24 Stunden auf {count} Zahlung", other: "Warte 48 Stunden auf {count} Zahlungen" })).toHaveLength(1);
    expect(faults("de", hours, { one: "Warte 24 Stunden auf 1 Zahlung", other: "Warte 24 Stunden auf {count} Zahlungen" })).toEqual([]);
    expect(faults("ru", peers, { one: "{count} пир", other: "{count} пира" })).toEqual(["lacks the plural forms many, few"]);
    // 21 takes `one` in Russian, 1 alone does in Polish.
    expect(faults("ru", peers, { one: "1 пир", few: "{count} пира", many: "{count} пиров", other: "{count} пира" })).toEqual(["one: lacks {count}"]);
    expect(faults("pl", peers, { one: "1 węzeł", few: "{count} węzły", many: "{count} węzłów", other: "{count} węzła" })).toEqual([]);
    expect(faults("ja", peers, { one: "1", other: "ピア {count}" })).toEqual(["has plural forms ja does not use: one"]);
  });
});

describe("the words", () => {
  it.each(COMPLETE)("translates the tax category labels in $tag, Internal as its own word", ({ overrides }) => {
    const required = [...[...flatten(en).keys()].filter((key) => key.startsWith("activity.tax.")), "activity.list.taxCategory", "activity.list.allCategories"];
    expect(required.length).toBe(10);
    expect(required.filter((key) => !overrides[key])).toEqual([]);
    expect(overrides["activity.tax.automatic"]).toContain("{category}");
    expect(transferNoun(String(overrides["activity.tax.transferIn"]), String(overrides["activity.tax.transferOut"])).length).toBeGreaterThan(0);
    expect(namesTransfer(overrides)).toBe(false);
  });

  it("knows Internal from a transfer: a locale whose Internal reads as an internal transfer fails", () => {
    const de = TRANSLATED.find((l) => l.tag === "de")!.overrides;
    expect(namesTransfer({ ...de, "activity.tax.internal": "Interne Übertragung" })).toBe(true);
    const es = TRANSLATED.find((l) => l.tag === "es")!.overrides;
    expect(namesTransfer({ ...es, "activity.tax.internal": "Transferencia interna" })).toBe(true);
  });

  // The payment screens a phone draws: the review (the merchant's request among them), the Shielded route's review, an
  // unfinished payment and a payment's result.
  const PAYMENT_SCREENS = ["screens/pay/ConfirmSheet.tsx", "screens/pay/PaymentRequestPay.tsx", "screens/pay/SendRoute.tsx", "screens/RoutePending.tsx", "screens/pay/ResultSheet.tsx"];
  /** Every key a `label={…}` expression (or a `<dt>`) can draw: each `t("…")` / `tr("…")` in it, both sides of a ternary. */
  const rowLabelKeys = (source: string) => {
    const keys: string[] = [];
    for (const start of source.matchAll(/(?:\blabel=|<dt[^>]*>)\{/g)) {
      let depth = 0;
      let end = start.index! + start[0].length - 1;
      for (; end < source.length; end++) {
        if (source[end] === "{") depth++;
        else if (source[end] === "}" && --depth === 0) break;
      }
      for (const m of source.slice(start.index!, end).matchAll(/\btr?\(\s*"([^"]+)"/g)) keys.push(m[1]);
    }
    return keys;
  };
  // A sentence that names another screen's element names it as each locale draws it: the element's own translation,
  // or its English while it has none. The day that element is translated, the sentence fails here and follows it.
  const NAMES: Record<string, string[]> = {
    "pay.result.unknownText": ["routes.activity"],
    "pay.result.show": ["routes.activity"],
    "pay.route.pendingNote": ["onboarding.unfinished.sheet.pendingTitle", "routes.home"],
  };
  const text = (m: unknown) => (typeof m === "string" ? m : undefined);
  /** Whether `sentence` names `name`: each of its words, whatever case ending the sentence needs. */
  const says = (sentence: string, name: string) =>
    name.toLocaleLowerCase().split(/\s+/).every((word) => sentence.toLocaleLowerCase().includes([...word].slice(0, Math.max(Math.min([...word].length, 3), Math.floor([...word].length * 0.6))).join("")));
  it("names in English each screen element a payment sentence names", () => {
    for (const [key, names] of Object.entries(NAMES)) for (const name of names) expect(text(flatten(en).get(key)), `${key} names ${name}`).toContain(text(flatten(en).get(name)));
  });
  it.each(COMPLETE)("names each screen element a payment sentence names as $tag draws it", ({ overrides }) => {
    for (const [key, names] of Object.entries(NAMES))
      for (const name of names) expect(says(text(overrides[key])!, text(overrides[name])!), `${text(overrides[key])} names ${text(overrides[name])}`).toBe(true);
  });

  // The review that accepts a contact request says it is a contact that is accepted: its question or its row label
  // holds the word the Contacts tab draws (or its stem), and neither reads as a merchant's request for payment.
  const contactStems = (tab: string) =>
    tab.toLocaleLowerCase().split(/\s+/).flatMap((word) => [...word].map((_, i) => [...word].slice(0, i + 1).join("")).filter((p) => [...p].length >= Math.max(Math.min([...word].length, 3), [...word].length - 3)));
  it.each(COMPLETE)("says contact, never a payment request, on the review that accepts a contact request in $tag", ({ overrides }) => {
    const drawn = (key: string) => text(overrides[key]) ?? text(flatten(en).get(key))!;
    const question = drawn("pay.confirm.acceptQuestion").toLocaleLowerCase();
    const label = drawn("pay.confirm.contactRequest").toLocaleLowerCase();
    const stems = contactStems(drawn("routes.contacts"));
    expect(stems.length).toBeGreaterThan(0);
    expect(stems.some((stem) => question.includes(stem) || label.includes(stem)), `${question} / ${label} / ${stems.join(",")}`).toBe(true);
    // The question says it on its own: it is read without the row beside it.
    expect(stems.some((stem) => question.includes(stem)), `${question} / ${stems.join(",")}`).toBe(true);
    const request = drawn("pay.request.title").toLocaleLowerCase();
    for (const said of [question, label]) expect(said === request || said.includes(request), said).toBe(false);
  });

  // A result's "To {name}" names a contact, one of your own wallets, an address or "{count} recipients": no form for
  // a person alone (an honorific, or a particle only a person takes).
  it.each(COMPLETE)("says who a result went to in words that fit an address, a wallet or a count as well as a person in $tag", ({ overrides }) => {
    const to = text(overrides["pay.result.to"]) ?? "";
    expect(to).toContain("{name}");
    for (const personal of ["さん", "様", "殿", "님", "씨", "에게", "adlı kişi"]) expect(to, personal).not.toContain(personal);
  });

  it.each(COMPLETE)("draws no two row labels of one payment screen's list alike in $tag", ({ overrides }) => {
    const said = (key: string) => {
      const m = overrides[key];
      return typeof m === "string" ? m : m && typeof m === "object" && "other" in m ? String(m.other) : undefined;
    };
    for (const file of PAYMENT_SCREENS) {
      const keys = [...new Set(rowLabelKeys(readFileSync(resolve(import.meta.dirname, "..", file), "utf8")))];
      const byText = new Map<string, string[]>();
      for (const key of keys) {
        const text = said(key);
        if (text) byText.set(text, [...(byText.get(text) ?? []), key]);
      }
      // A contact's or a wallet's note and a merchant's memo are never in one review.
      const apart = (same: string[]) => same.length === 2 && same.includes("pay.confirm.note") && same.includes("pay.request.memo");
      expect([...byText.values()].filter((same) => same.length > 1 && !apart(same)), file).toEqual([]);
    }
  });

});

describe("a language in use", () => {
  /** A language of the test's own: some texts translated, the rest English's. */
  const partial = (tag: string, dir: "ltr" | "rtl", messages: Record<string, Message>): Language => ({ tag, name: tag, dir, messages: new Map(Object.entries(messages)) });
  const some = [
    partial("ja-x-dwtest", "ltr", {}),
    partial("ar-x-dwtest", "rtl", { "settings.general.language": "اللغة" }),
  ];
  beforeAll(() => void LANGUAGES.push(...some));
  afterAll(() => void LANGUAGES.splice(-some.length));
  const use = (language: string) => ui.set({ prefs: { ...DEFAULT_PREFS, language } });

  it("reads in English until its file is loaded, then in its own words", async () => {
    use("de");
    expect(byTag("de")!.messages.size).toBe(0);
    expect(t("common.cancel")).toBe("Cancel");
    await loadLanguage();
    expect(t("common.cancel")).toBe("Abbrechen");
    expect(t("routes.home")).toBe(state.locales.get("de")!.entries["routes.home"]);
  });

  it("counts an English fallback by English's rules", () => {
    use("ja-x-dwtest");
    expect(t("lock.attemptsRemaining", { count: 1 })).toBe("1 attempt remaining");
    expect(t("lock.attemptsRemaining", { count: 2 })).toBe("2 attempts remaining");
  });

  it("isolates an English fallback in a right-to-left language with LRI/PDI and rich bdi dir=ltr", () => {
    use("ar-x-dwtest");
    expect(t("app.loadingWallet")).toBe("\u2066Loading wallet…\u2069");
    expect(renderNodes(t.rich("network.confirmTitle", { network: "Testnet" }))).toBe("\u2066[bdi dir=ltr:Switch to \u2068Testnet\u2069?]\u2069");
    expect(t("settings.general.language")).toBe("اللغة");
  });
});
