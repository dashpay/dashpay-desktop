import { describe, expect, it } from "vitest";
import { shieldResultText } from "../coinjoin/move";
import { FUND_COPY, fundRowView } from "../platform/fund";
import { SHIELDED_COPY } from "../shielded/flow";
import { flatten } from "./core";
import { en } from "./en";

describe("the Checking lines", () => {
  it("never exposes the internal Platform unit name in rendered copy", () => {
    const strings = [...flatten(en).values()].flatMap((message) =>
      typeof message === "string" ? [message] : Object.values(message),
    );
    expect(strings.filter((text) => /credit/i.test(text))).toEqual([]);
  });

  it("never tell the user to wait: no catalog string says we can't confirm it yet", () => {
    const texts = [...flatten(en).values()].flatMap((m) => (typeof m === "string" ? [m] : Object.values(m)));
    expect(texts.filter((m) => /can't confirm it yet/i.test(m))).toEqual([]);
  });

  it("never promise that Check again adds the amount: it tries to", () => {
    const texts = [...flatten(en).values()].flatMap((m) => (typeof m === "string" ? [m] : Object.values(m)));
    expect(texts.filter((m) => m.includes("Check again adds it"))).toEqual([]);
  });

  it("on a result with no button, name Home and its Check again button", () => {
    for (const copy of [FUND_COPY, SHIELDED_COPY]) {
      expect(copy.done.checking.text).toContain(`Home offers ${copy.card.checkAgain}.`);
    }
  });

  it("go to the right screens: a move's result names Home, Home's line has the button", () => {
    const result = shieldResultText({ txid: "aa".repeat(32), state: { kind: "consumptionUnknown" } });
    expect([result.title, result.text]).toEqual([SHIELDED_COPY.done.checking.title, SHIELDED_COPY.done.checking.text]);
    const row = fundRowView({ duffs: 50_000_000, state: "checking", consumptionUnknown: true }, String);
    expect(row).toEqual({ kind: "checking", text: "", action: "checkAgain" });
  });

  it("never call a transfer on its way unfinished, locked or not applied", () => {
    const texts = [...flatten(en).entries()].filter(([k]) => k.startsWith("transfer.") || k.startsWith("onboarding.unfinished.") || k.startsWith("network.")).flatMap(([, m]) => (typeof m === "string" ? [m] : Object.values(m)));
    expect(texts.filter((m) => /unfinished transfers|is not applied yet|locked, not applied/i.test(m))).toEqual([]);
  });
});

describe("the close-this lines", () => {
  it("say one thing in one way: every running step that lets the user close it reads the same sentence", () => {
    const all = flatten(en);
    const keys = ["transfer.move.running.text", "transfer.fund.running.text", "transfer.shielded.running.prove", "transfer.shielded.running.lock", "pay.platform.running.text"];
    expect(keys.filter((k) => !String(all.get(k)).endsWith("You can close this: Activity shows it."))).toEqual([]);
    const texts = [...all.values()].flatMap((m) => (typeof m === "string" ? [m] : Object.values(m)));
    expect(texts.filter((m) => /close this\W+Activity/i.test(m) && !m.endsWith("You can close this: Activity shows it."))).toEqual([]);
  });
});
