import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it } from "vitest";
import { BackendContext } from "../api/queries";
import type { Backend } from "../api/backend";
import { DEFAULT_PREFS, ui } from "../app/ui";
import { byTag, loadLanguage } from "../i18n";
import { FeeLine } from "./ReviewSummary";
import { TransferOutcome } from "./TransferOutcome";

const stubBackend = { openTxInExplorer: async () => undefined } as unknown as Backend;

const render = (identifiers: readonly { value: string; transaction?: boolean }[]) =>
  renderToStaticMarkup(
    createElement(
      BackendContext.Provider,
      { value: stubBackend },
      createElement(TransferOutcome, {
        title: "Done",
        success: true,
        kind: "testnet",
        prefix: "transfer",
        identifiers,
      }),
    ),
  );

describe("TransferOutcome explorer test ids", () => {
  it("keeps transfer-outcome-explorer for a single transaction identifier", () => {
    const html = render([{ value: "a".repeat(64), transaction: true }]);
    const ids = [...html.matchAll(/data-testid="(transfer-outcome-explorer[^"]*)"/g)].map((m) => m[1]);
    expect(ids).toEqual(["transfer-outcome-explorer"]);
  });

  it("gives each explorer link a unique data-testid when several transaction identifiers are shown", () => {
    const html = render([
      { value: "a".repeat(64), transaction: true },
      { value: "b".repeat(64), transaction: true },
    ]);
    const ids = [...html.matchAll(/data-testid="(transfer-outcome-explorer[^"]*)"/g)].map((m) => m[1]);
    expect(ids).toHaveLength(2);
    expect(new Set(ids).size).toBe(2);
  });
});

describe("result Details", () => {
  afterEach(() => ui.set({ prefs: DEFAULT_PREFS }));

  it("is a toggle that opens a region it names, closed and hidden at first", () => {
    const html = render([{ value: "a".repeat(64), transaction: true }]);
    const toggle = /<button[^>]*data-testid="transfer-details-toggle"[^>]*>/.exec(html)?.[0] ?? "";
    expect(toggle).toContain('aria-expanded="false"');
    const panelId = /aria-controls="([^"]+)"/.exec(toggle)?.[1];
    const toggleId = /id="([^"]+)"/.exec(toggle)?.[1];
    const panel = new RegExp(`<div id="${panelId}"[^>]*>`).exec(html)?.[0] ?? "";
    expect(panel).toContain('role="region"');
    expect(panel).toContain(`aria-labelledby="${toggleId}"`);
    expect(panel).toContain("inert");
    expect(panel).not.toContain("data-open");
  });

  it("names the fees line with the language's own separator", async () => {
    for (const tag of ["fr", "ja"]) await loadLanguage(byTag(tag));
    const line = { label: "Frais", total: 1000n, parts: [{ label: "A", duffs: 400n }, { label: "B", duffs: 600n }] };
    const name = (language: string) => {
      ui.set({ prefs: { ...DEFAULT_PREFS, language } });
      const html = renderToStaticMarkup(createElement(FeeLine, { line, duffs: (d: number) => `${d}`, testId: "x" }));
      return /data-testid="x-fees-toggle"[^>]*aria-label="([^"]+)"/.exec(html)?.[1] ?? /aria-label="([^"]+)"[^>]*data-testid="x-fees-toggle"/.exec(html)?.[1];
    };
    expect(name("fr")).toBe("Frais\u00a0: 1000");
    expect(name("ja")).toBe("Frais：1000");
    expect(name("en")).toBe("Frais: 1000");
  });
});
