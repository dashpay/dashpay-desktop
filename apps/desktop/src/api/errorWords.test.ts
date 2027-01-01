import { readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { ui } from "../app/ui";
import { nameFailureText } from "../dashpay/registration";
import { failureText } from "../dashpay/status";
import { topUpErrorText } from "../dashpay/topup";
import { withdrawErrorText } from "../dashpay/withdraw";
import { t } from "../i18n";
import { moveErrorText } from "../platform/move";
import { shieldedErrorText, type ShieldedKind } from "../shielded/flow";
import { alreadyPaid, companyMessage, DETAILS, detailText, errorKey, errorMessage, Said, SAME_AS } from "./errorText";
import { ERROR_CODES } from "./generated/commands";
import type { AppError, ErrorCode, RegistrationFailure } from "./generated/types";
import { stoppedText } from "./stoppedText";

const refused = (code: ErrorCode, message = "raw engine text"): AppError => ({ code, message, data: null });
const { language } = ui.get().prefs;
afterEach(() => ui.set({ prefs: { ...ui.get().prefs, language } }));

describe("what an error says", () => {
  it("is decided for every code: a text of its own, another's, or the general one on purpose", () => {
    const undecided = ERROR_CODES.filter((code) => errorKey(code as ErrorCode) === null && SAME_AS[code as ErrorCode] === undefined);
    expect(undecided, "Give each a sentence in i18n/catalog/errors.ts, or say in api/errorText.ts whose it shares.").toEqual([]);
  });

  it("keeps provider outages separate from an unquotable amount", () => {
    for (const provider of ["Maya Protocol", "NEAR Intents"]) {
      expect(detailText(`${provider} is unavailable right now. Try again later.`)).toBe(t("errors.provider.unavailable", { provider }));
    }
    expect(detailText("NEAR Intents can't quote this swap right now. Try another amount or coin.")).toBe(t("errors.swap.noQuote"));
    expect(detailText("NEAR Intents could not quote this amount. Try a larger amount.")).toBeNull();
  });

  it("is never the engine's own words, in any language", () => {
    for (const tag of ["en", "en-XA"]) {
      ui.set({ prefs: { ...ui.get().prefs, language: tag } });
      for (const code of ERROR_CODES) {
        const said = errorMessage(refused(code as ErrorCode));
        expect(said, code).not.toContain("raw engine text");
        expect(said.trim(), code).not.toBe("");
      }
      for (const e of [new Error("fetch failed"), "boom", { code: "no.such_code", message: "raw" }, undefined]) expect(errorMessage(e)).toBe(t("errors.unknown"));
    }
  });

  it("names a code only where it can say nothing else", () => {
    expect(errorMessage(refused("internal"))).toBe("Something went wrong (internal).");
    expect(errorMessage(refused("send.no_peers"))).not.toContain("send.");
  });

  it("never says to try again where the payment may have gone", () => {
    for (const code of ["platform.broadcast_unknown", "send.broadcast_unknown", "psbt.broadcast_unknown", "sign.outcome_unknown"] as const) expect(errorMessage(refused(code))).toBe(t("errors.mayBeSent"));
    for (const text of [t("errors.unknown"), t("errors.general", { code: "sdk" }), t("errors.platform.timeout"), t("errors.platform.unavailable")]) expect(text).not.toMatch(/again/);
  });

  it("shows the app's own words as they are", () => {
    expect(errorMessage(new Said("Schon übersetzt."))).toBe("Schon übersetzt.");
    const src = resolve(import.meta.dirname, "..");
    const files = readdirSync(src, { recursive: true, encoding: "utf8" }).filter((f) => /\.tsx?$/.test(f) && !/\.test\.tsx?$/.test(f));
    expect(files.filter((f) => /new Error\(\s*t\(/.test(readFileSync(join(src, f), "utf8"))), "throw `Said`: an Error's own message is never shown").toEqual([]);
  });
});

describe("a refusal its flow has no words for", () => {
  const says: Record<string, (code: ErrorCode) => string> = {
    transfer: (code) => moveErrorText({ code, message: "", data: null }, String),
    withdraw: (code) => withdrawErrorText({ code, message: "", data: null }, String),
    topUp: (code) => topUpErrorText({ code, message: "", data: null }, String),
    registration: (code) => failureText({ code, message: "", retryable: true } as Partial<RegistrationFailure> as RegistrationFailure, String),
    name: (code) => nameFailureText(code),
    steps: (code) => stoppedText("transfer.shielded.progress.errorCode", code),
  };
  for (const [flow, text] of Object.entries(says))
    it(`says that the approval ran out, and names any other code: ${flow}`, () => {
      for (const code of ["platform.grant_invalid", "send.grant_invalid", "vault.grant_invalid", "vault.grant_purpose_mismatch"] as const) expect(text(code), code).toBe("The authorization expired. Try again.");
      expect(text("platform.lease_expired")).toBe("It stopped with platform.lease_expired.");
      expect(text("internal")).toBe("It stopped with internal.");
    });
});

it("a payment to a Shielded address whose approval ran out says to send it again, a move to try again", () => {
  const says = (kind: ShieldedKind) => shieldedErrorText({ code: "platform.grant_invalid", message: "", data: null }, String, String, kind);
  expect(says("send")).toBe("The authorization expired. Send again.");
  for (const kind of ["add", "out", "toPlatform", "resume"] as const) expect(says(kind), kind).toBe("The authorization expired. Try again.");
});

describe("the details of a refused argument", () => {
  it("are said where a person can mend them, and generally otherwise", () => {
    expect(errorMessage(refused("invalid_argument", "invalid argument: not a username"))).toBe(t("errors.detail.notUsername"));
    expect(errorMessage(refused("invalid_argument", "invalid argument: wallet id must be 32 bytes"))).toBe(t("errors.notAccepted"));
    expect(detailText("wallet id must be 32 bytes")).toBeNull();
  });

  it("quote a gift card company beside the app's own sentence", () => {
    const declined = (reason: string | null): AppError => ({ code: "invalid_argument", message: "Bitrefill declined the request. Check the details and try again.", data: reason === null ? null : { kind: "reason", reason } });
    const says = (e: AppError) => companyMessage(e, "—");
    // Not on an order that may be paid already: "pay again" would read as the app's.
    expect(errorMessage(declined("Please pay again"))).toBe(t("errors.provider.declined", { provider: "Bitrefill" }));
    expect(says(declined("Out of stock"))).toBe("Bitrefill declined the request. The company says: “Out of stock”");
    expect(says(declined(null))).toBe(t("errors.provider.declined", { provider: "Bitrefill" }));
    // Its words are quoted, never read as the engine's.
    expect(says(declined("This swap was already sent. Its deposit address must not be paid again."))).toMatch(/^Bitrefill declined the request\. The company says: “This swap/);
    expect(says({ ...declined("Out of stock"), message: "Could not reach Bitrefill." })).toBe(t("errors.provider.unreachable", { provider: "Bitrefill" }));
  });

  it("quote a gift card company in the same marks in every language", () => {
    const dir = join(import.meta.dirname, "../i18n/locales");
    const files = readdirSync(dir).filter((f) => f.endsWith(".json") && f !== "sources.json" && f !== "same.json");
    expect(files).toHaveLength(13);
    for (const f of files) {
      const said = (JSON.parse(readFileSync(join(dir, f), "utf8")) as Record<string, string>)["errors.provider.declinedSaying"];
      expect(said, f).toContain(f === "ar.json" ? "”{said}“" : "“{said}”");
      expect(said.match(/["“”„«»「」『』]/g), f).toHaveLength(2);
    }
  });

  it("know how many coins a payment needs, counted or not", () => {
    for (const needs of ["72", "more than 50"]) expect(detailText(`this payment would use ${needs} coins and at most 50 can be used: send Dash to your own wallet first to combine them, then try again`)).toBe(t("errors.detail.combineFirst"));
  });

  // Raised once the money has left: reviewing or sending again would pay twice.
  it("never invite a second payment of what was already sent or started", () => {
    for (const said of ["This swap was already sent. Its deposit address must not be paid again."]) expect(detailText(said)).toBe(t("pay.error.swapSent"));
    // The first payment may have gone: check, before a new order.
    for (const said of ["The gift card quote expired. Get a new quote before paying.", "The CTX invoice changed. Get a new quote before paying.", "The Bitrefill invoice changed. Create a new order before paying."]) expect(detailText(said)).toMatch(/If you may have paid already, check Activity first\./);
    expect(detailText("This draft is not a swap deposit.")).toBe(t("errors.mayBeSent"));
    for (const who of ["CTX", "Bitrefill", "CardsRelay", "gift card"]) expect(detailText(`A payment was already started for this ${who} order.`)).toBe(t("pay.error.orderStarted"));
  });

  it("know a payment that went, or may have, from one that did not", () => {
    for (const said of ["A payment was already started for this CTX order.", "This swap was already sent. Its deposit address must not be paid again.", "This draft is not a swap deposit."]) expect(alreadyPaid(refused("invalid_argument", said)), said).toBe(true);
    for (const said of ["Bitrefill asks for far more DASH than this card is worth. Get a new price.", "not a username"]) expect(alreadyPaid(refused("invalid_argument", said)), said).toBe(false);
    expect(errorMessage(refused("invalid_argument", "Bitrefill asks for far more DASH than this card is worth. Get a new price."))).toBe("This price is far more than the card is worth. Get a new price.");
  });

  const crates = resolve(import.meta.dirname, "../../../../rust/crates");
  const rustFile = (file: string) => readFileSync(join(crates, file), "utf8").split(/#\[cfg\(test\)\]\s*mod \w+ \{/)[0].replace(/^\s*\/\/.*$/gm, "").replace(/\\\n\s*/g, "").replaceAll(`'"'`, "' '");
  const rust = (dir: string) =>
    readdirSync(join(crates, dir), { recursive: true, encoding: "utf8" })
      .filter((f) => f.endsWith(".rs") && !/test/.test(f))
      .map((f) => rustFile(join(dir, f)))
      .join("\n");
  const literals = (source: string) => [...source.matchAll(/"((?:[^"\\]|\\.)*)"/g)].map((m) => m[1]);
  /** A Rust format string as it could read. */
  const filled = (text: string, role = "refund") => text.replace(/\\"/g, '"').replaceAll("{role}", role).replaceAll("{seller}", "CTX").replace(/\{[^}\n]*\}/g, "12");

  it("are words the engine still says", () => {
    const lines = (rust("dw-engine/src") + rust("dw-app/src") + rust("dw-explore/src")).split("\n").filter((line) => line.includes('"')).join("\n");
    const said = `${filled(lines)}\n${filled(lines.replaceAll("{role}", "destination"))}`;
    expect(DETAILS.map(([phrase]) => phrase).filter((phrase) => !phrase.test(said)).map(String)).toEqual([]);
  });

  // A company, a swap service, a site, a payment page or a node could write any of them: only the start of the wallet's own
  // message counts, and what came from outside travels in `data`, which is never searched.
  it("are never found in what comes from outside", () => {
    const said = readFileSync(join(import.meta.dirname, "errorText.sentences.txt"), "utf8").split("\n").filter((line) => /^[A-Z{]/.test(line)).map((line) => filled(line)).filter((line) => detailText(line) !== null);
    expect(said.length).toBeGreaterThan(100);
    for (const text of said) {
      for (const own of ["address: ", "could not list the wallets: ", "invalid argument: data: ", "txid ", "\n", " "]) expect(detailText(own + text), own + text).toBeNull();
      const outside = { kind: "reason", reason: text } as const;
      for (const [code, message] of [["invalid_argument", "WalletConnect protocol error"], ["invalid_argument", "NEAR Intents declined the request. Check the details and try again."], ["send.broadcast_rejected", `rejected: ${text}`], ["psbt.broadcast_rejected", text], ["uri.payment_request_changed", text], ["internal", text]] as const) {
        const e: AppError = { code, message, data: outside };
        expect(alreadyPaid(e), text).toBe(false);
        expect(errorMessage(e), text).toBe(errorMessage({ ...e, message: code === "invalid_argument" ? message : "x", data: null }));
      }
    }
  });

  // The arguments of the engine's refusals that don't start with words written in the source. For each new one: no text from
  // outside the wallet may come first in it, nor come alone (put it into `ErrorData::Reason`), or it could speak for the wallet.
  it("follow words of the engine in every message it puts together", async () => {
    const found: string[] = [];
    for (const dir of ["dw-app/src", "dw-engine/src"])
      for (const f of readdirSync(join(crates, dir), { recursive: true, encoding: "utf8" }).sort()) {
        const file = `${dir}/${f}`.replaceAll("\\", "/");
        if (!file.endsWith(".rs") || /test/.test(file)) continue;
        for (const [, argument] of rustFile(file).matchAll(/(?:(?:invalid_argument|InvalidArgument|InvalidParameter)\(|(?:InvalidArgument|InvalidParameter) \{\s*detail:?)\s*((?:format!\(\s*)?(?:"[^"\n]*"?|[^\s")]+\)?))/g)) {
          const text = argument.replace(/\s+/g, "");
          if (!/^(format!\()?"[A-Za-z]/.test(text) && !/^(_|s\(|message:|String|[}),])/.test(text)) found.push(`${file}: ${argument.replace(/\s+/g, " ")}`);
        }
      }
    await expect(`${found.join("\n")}\n`).toMatchFileSnapshot("./errorText.messages.txt");
  });

  // Every finished sentence in the engine, beside what the app says for it ("—": the general sentence, or no error at all).
  // A new or changed one fails here: read the two together, above all where money may have left, give it words in
  // errors.ts and DETAILS if a person can act on it, then `npx vitest run src/api/errorWords.test.ts -u` and commit the file.
  it("read right beside the engine's sentences", async () => {
    const NOT_ERRORS = /^dw-app\/src\/(shell|instance|selftest)|\/console|\/copy\.rs$|app_sign_|log_line|test/;
    const found = new Map<string, string>();
    for (const dir of ["dw-app/src", "dw-engine/src", "dw-explore/src", "dw-walletconnect/src"])
      for (const f of readdirSync(join(crates, dir), { recursive: true, encoding: "utf8" }).sort()) {
        const file = `${dir}/${f}`.replaceAll("\\", "/");
        if (!file.endsWith(".rs") || NOT_ERRORS.test(file)) continue;
        for (const text of literals(rustFile(file))) if (/^[A-Z][^\n]*[a-z]+ [^\n]*\.$/.test(text) && text.length > 14 && !found.has(text)) found.set(text, file);
      }
    expect(found.size).toBeGreaterThan(200);
    const words = (text: string) => ["refund", "destination"].map((role) => detailText(filled(text, role))).filter((said, i, all) => said !== null && all.indexOf(said) === i);
    const files = [...new Set(found.values())];
    const table = files.map((file) => `# ${file}\n${[...found].filter(([, f]) => f === file).map(([text]) => `${text}\n    ${words(text).join(" / ") || "—"}`).join("\n")}`).join("\n\n");
    await expect(`${table}\n`).toMatchFileSnapshot("./errorText.sentences.txt");
  });
});
