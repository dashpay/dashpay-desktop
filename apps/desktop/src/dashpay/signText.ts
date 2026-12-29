// The signing sheet's sentences in the app's language. The engine describes a request in English; the catalog
// (catalog/signing.ts) holds each sentence word for word, its placeholders where the engine puts names and amounts, so
// its English is the pattern the sentence is known by. The app that asks chooses names, notes and data: a placeholder
// takes only what the engine can put there, never the rest of a sentence, and a line of which any part is not known is
// shown whole as the engine wrote it. signText.test.ts holds the catalog to the engine's source.
import { currentLanguage, t, type Key } from "../i18n";
import { en } from "../i18n/en";
import { flatten, isolated } from "../i18n/core";

const escaped = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/** The engine's words where the app says it better. */
export const WORDED: Record<string, string> = {
  "summary.vote": "Cast masternode vote for {proTx}",
  "actions.deleteIndexOnly": "Delete {type} index-only document",
  "keys.addTransfer": "Adds a TRANSFER key that can transfer or withdraw credits from this identity, and send your tokens.",
  "labels.deposit": "Contest deposit",
  "values.poolIfAvailable": "IfAvailable",
  "actions.numberedDeposit": "#{position}: {action} with a {amount} contest deposit",
  "actions.deposit": "Pays a {amount} contest deposit from this identity's credits. It is not refunded.",
};

// app_sign_describe.rs: format_credits, format_token_amount, quoted, clean_doc_type.
const DASH = "\\d+(?:\\.\\d+)? DASH(?: \\(\\d+ credits\\))?";
const NAMED = "\\d+(?:\\.\\d+)? “[^“”]*”";
const TOKENS = `(?:${NAMED} \\(\\d+ base units\\)|\\d+ base units)`;
const ID = "[0-9A-Za-z]+";
const FIGURE = "\\d+";
/** What each placeholder can hold; by the whole key where it is not the same everywhere. */
const HOLDS: Record<string, string> = {
  amount: `(?:${DASH}|${TOKENS})`,
  price: `${DASH}(?: each| per base unit)?`,
  address: `(?:${ID}|script:${ID}|Registered payout address)`,
  recipient: ID,
  proTx: ID,
  id: ID,
  type: "(?:[\\w-]+|\\(invalid\\))",
  name: "[0-9A-Za-z-]+",
  number: FIGURE,
  position: FIGURE,
  added: FIGURE,
  disabled: FIGURE,
  version: FIGURE,
  shown: FIGURE,
  total: FIGURE,
  action: ".+",
  first: ".+?",
  second: ".+",
  "values.units.amount": NAMED,
  "values.each.price": DASH,
  "values.perUnit.price": DASH,
};
const holds = (key: string, name: string) => HOLDS[`${key}.${name}`] ?? (key.startsWith("tokens.") && name === "name" ? "[^“”]*" : HOLDS[name]);

/** Every sentence but labels: `key` in `signing.*`, and what the engine writes for it. */
export const PATTERNS = [...flatten(en.signing)].map(([key, english]) => {
  const parts = (WORDED[key] ?? (english as string)).split(/\{(\w+)\}/);
  return { key, pattern: new RegExp(`^${parts.map((part, i) => (i % 2 ? `(?<${part}>${holds(key, part)})` : escaped(part))).join("")}$`, "s") };
});
const byKey = new Map(PATTERNS.map(({ key, pattern }) => [key, pattern]));
const LABELS = PATTERNS.filter(({ key }) => key.startsWith("labels."));
/** Texts around other texts come last: what they hold must be known too. */
const AROUND = ["actions.numberedDeposit", "actions.numbered", "joined"];
const SENTENCES = [...PATTERNS.filter(({ key }) => !/^(labels|values)\./.test(key) && !AROUND.includes(key)), ...AROUND.map((key) => ({ key, pattern: byKey.get(key)! }))];
const isOwnChange = ({ key }: { key: string }) => key.startsWith("own.") || key === "joined";

/** The placeholders that hold sentences of the language itself. Set apart as a name is in a right-to-left language
 * (i18n/core.ts), one made of such parts alone would be laid out from the left, its addresses out of place. */
const SENTENCE = new Set(["action", "first", "second"]);

type Patterns = typeof PATTERNS;
function known(english: string, among: Patterns): string | null {
  for (const { key, pattern } of among) {
    const found = pattern.exec(english);
    if (!found) continue;
    const values: Record<string, string> = {};
    for (const [name, value] of Object.entries(found.groups ?? {})) {
      const said = part(name, value);
      if (said === null) return null;
      values[name] = said;
    }
    const whole = t(`signing.${key}` as Key as "signing.tokens.transfer", values as never);
    return Object.keys(values).filter((name) => SENTENCE.has(name)).reduce((text, name) => text.replace(`\u2068${values[name]}\u2069`, () => values[name]), whole);
  }
  return null;
}

/** What a placeholder holds, in the app's language: a text of its own, or a name or a figure as it is. */
function part(name: string, value: string): string | null {
  // The lines of one profile change, one after the other.
  if (name === "first" || name === "second") return known(value, SENTENCES.filter(isOwnChange));
  if (name === "action") return known(value, SENTENCES.filter(({ key }) => !AROUND.includes(key) || key === "joined"));
  if (name === "amount" || name === "price") return amount(value);
  return name === "address" ? (among(value, ["payoutAddress"]) ?? value) : value;
}

const among = (value: string, keys: readonly string[]) => known(value, keys.map((key) => ({ key: `values.${key}`, pattern: byKey.get(`values.${key}`)! })));
/** An amount comes with the same amount in Platform's own unit, which the app never shows. */
const amount = (value: string) => among(value, ["units", "unitsOnly", "each", "perUnit"]) ?? (new RegExp(`^${DASH}$`).test(value) ? value.replace(/ \(\d+ credits\)$/, "") : value);

/** `english`, as the engine wrote it, in the app's language; `null` unless all of it is known. */
export const translated = (english: string): string | null => known(english, SENTENCES);

/** `translated`, or the engine's own words: what a request does is never left out. Set apart, so that English keeps its
 * order in a right-to-left language. */
export const signText = (english: string): string => translated(english) ?? (currentLanguage().dir === "rtl" ? isolated(english) : english);

/** The summary's amount, to be marked as such, or "" where a name the app chose reads like it: languages order the two
 * differently, so which one it is can't be told. */
export const onlyAmount = (summary: string, amount: string | null): string => (amount && summary.indexOf(amount) === summary.lastIndexOf(amount) ? amount : "");

/** The rows whose values the engine words, beside amounts. In every other row the value is a name, an ID, a figure or
 * the app's own text (a public note), and stays as it is. */
const WORDS: Record<string, readonly string[]> = {
  bounds: ["unbounded", "contract", "documentIn", "group"],
  budget: ["noLimit"],
  newBudget: ["unchanged"],
  expiresMs: ["noExpiry"],
  newExpiry: ["unchanged"],
  readOnly: ["yes", "no"],
  proof: ["included"],
  encryptedNote: ["included"],
  status: ["notFound"],
  destination: ["payoutAddress"],
  shown: ["shownOf"],
  taker: ["nobody", "contractOwner", "identity", "mainGroup", "numberedGroup", "evonodes"],
  shieldedRecipient: ["opaque"],
  payout: ["scheduled", "regular", "once"],
  pooling: ["poolNever", "poolIfAvailable", "poolStandard"],
  feePot: ["potOwner", "potModerators"],
};
const AMOUNTS = ["budget", "newBudget", "amount", "totalAmount", "deposit", "price", "shieldAmount", "tokenAmount", "agreedPrice", "unitPrice", "from"];

type Row = { label: string; value: string };
type Item = { heading: string; fields: readonly Row[] };

/** Whether the asking app named this row: a property of the document it writes. Those names hold no space
 * (Platform's rule for contracts), the engine's own rows of a document do, but for the price of a sale, and of a username's the engine can't tell more of. */
const isAppData = ({ label }: Row, item?: Item) =>
  item?.fields[1]?.label === "Document type" && !label.includes(" ") && !(label === "Price" && /^#\d+: (Lists?|Purchase|Buys|Changes your usernames) /.test(item.heading));

/** A row of the sheet; `item` is the action it belongs to. */
export function signField<R extends Row>(row: R, item?: Item): Row {
  const { label, value } = row;
  if (isAppData(row, item)) return { label, value };
  const found = LABELS.find(({ pattern }) => pattern.test(label));
  if (!found) return { label, value };
  const key = found.key.slice("labels.".length);
  return { label: known(label, [found]) ?? label, value: among(value, WORDS[key] ?? []) ?? (AMOUNTS.includes(key) ? amount(value) : value) };
}
