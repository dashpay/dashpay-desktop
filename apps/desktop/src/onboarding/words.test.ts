import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, test } from "vitest";
import type { Backend } from "../api/backend";
import { BackendContext } from "../api/queries";
import { PhraseInput } from "../components/phrase";
import { PhraseEntry } from "./phraseEntry";
import { deadEndWord, suggestionsForPhrase } from "./words";

describe("deadEndWord", () => {
  test("a word still being typed that can become an English word is not judged", () => {
    expect(deadEndWord("address army metal bo")).toBe(false);
    expect(deadEndWord("address army zoo")).toBe(false);
    expect(deadEndWord("ABAN")).toBe(false);
    expect(deadEndWord("address army ")).toBe(false);
    expect(deadEndWord("")).toBe(false);
  });

  test("a last word no English word starts with, after English words, is wrong already", () => {
    expect(deadEndWord("address army metal zzzz")).toBe(true);
    expect(deadEndWord("address xq")).toBe(true);
  });

  test("the first word is never judged while it is typed: the phrase's language is not known yet", () => {
    expect(deadEndWord("xq")).toBe(false);
    expect(deadEndWord("ábaco")).toBe(false);
  });

  test("another language's phrase is never judged while a word is typed", () => {
    expect(deadEndWord("ábaco abdomen ab")).toBe(false);
    expect(deadEndWord("ábaco abdomen zz")).toBe(false);
  });
});

describe("suggestionsForPhrase (#2449)", () => {
  test("suggests words from the phrase's BIP39 language for non-English phrases", () => {
    expect(suggestionsForPhrase("ábaco abdomen ab")).toContain("abeja");
    expect(suggestionsForPhrase("ábaco abdomen ab")).not.toContain("abandon");
    expect(suggestionsForPhrase("ábaco abdomen favor")).toEqual([]);
    expect(suggestionsForPhrase("abaco abbaglio ab")).toContain("abbaglio");
    expect(suggestionsForPhrase("abaco abbaglio ab")).not.toContain("abandon");
    expect(suggestionsForPhrase("abaisser abandon ab")).toContain("abaisser");
    expect(suggestionsForPhrase("abaisser abandon ab")).not.toContain("able");
  });

  test("does not suggest English replacements for a valid word in another list while language is unknown", () => {
    expect(suggestionsForPhrase("favor")).toEqual([]);
    expect(suggestionsForPhrase("abandon favori")).toEqual([]);
  });

  test("an earlier typo does not stop suggestions for later words", () => {
    expect(suggestionsForPhrase("abandn abil")).toEqual(["ability"]);
    expect(suggestionsForPhrase("abandon ability abandn ac")).toEqual(["access", "accident", "account", "accuse", "achieve"]);
    expect(suggestionsForPhrase("abandn abil", "english")).toEqual(["ability"]);
    expect(suggestionsForPhrase("ábaco abdomn ab")).toContain("abeja");
    expect(suggestionsForPhrase("abandn favor")).toEqual([]);
    expect(suggestionsForPhrase("abandon ábaco ac")).toEqual(["access", "accident", "account", "accuse", "achieve"]);
    expect(suggestionsForPhrase("abandon ábaco favor")).toEqual([]);
  });

  test("keeps English suggestions unaffected, including exact English words that prefix longer ones", () => {
    expect(suggestionsForPhrase("act")[0]).toBe("act");
    expect(suggestionsForPhrase("abandon ability ac")).toEqual(["access", "accident", "account", "accuse", "achieve"]);
  });

  test("PhraseInput draws no suggestion chips under a complete valid phrase in wide layout", async () => {
    const entry = new PhraseEntry(async () => ({
      wordCount: 12,
      unknownWordIndices: [],
      language: "english",
      checksum: "valid",
    }));
    const phrase = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon act";
    await entry.update(phrase, () => {});
    expect(entry.valid).toBe(true);
    expect(entry.suggestions.length).toBeGreaterThan(0);
    const stubBackend = { locale: "en-US" } as unknown as Backend;
    const html = renderToStaticMarkup(
      createElement(
        BackendContext.Provider,
        { value: stubBackend },
        createElement(PhraseInput, {
          testId: "restore",
          entry,
          text: phrase,
          onChange: () => {},
        }),
      ),
    );
    expect(html).not.toContain('data-testid="restore-suggestion"');
  });
});
