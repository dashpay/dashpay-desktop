// A wallet name with bidi controls (an older build stored them) sits in the Remove and Recovery
// phrase dialogs inside an isolated element, so it cannot reorder the sentence around it.

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { Backend } from "../api/backend";
import { BackendContext } from "../api/queries";
import { RecoveryPhraseSheet } from "./RecoveryPhrase";
import { RemoveSheet } from "./settings/Wallets";

const SPOOF = "\u202Eelbat";

vi.mock("react", async (importOriginal) => {
  const real = await importOriginal<typeof import("react")>();
  const useSyncExternalStore: typeof real.useSyncExternalStore = (subscribe, get, server) => real.useSyncExternalStore(subscribe, get, server ?? get);
  return { ...real, default: { ...real, useSyncExternalStore }, useSyncExternalStore };
});

vi.mock("../app/ui", async (importOriginal) => ({ ...(await importOriginal<typeof import("../app/ui")>()), useSecretScreen: () => "on" }));

vi.mock("../onboarding/recovery", async (importOriginal) => {
  const real = await importOriginal<typeof import("../onboarding/recovery")>();
  class RecoveryPhraseModel extends real.RecoveryPhraseModel {
    constructor(api: ConstructorParameters<typeof real.RecoveryPhraseModel>[0]) {
      super(api);
      this.step = "confirm";
      this.encrypted = false;
      this.wallets = [
        { walletId: "a".repeat(64), name: "\u202Eelbat" },
        { walletId: "b".repeat(64), name: "Savings" },
      ];
      this.walletId = "a".repeat(64);
    }
  }
  return { ...real, RecoveryPhraseModel };
});

function render(element: ReactElement): string {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } });
  const backend = { kind: "fixture", locale: "en-US" } as unknown as Backend;
  return renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: backend }, element)));
}

const row = { walletId: "a".repeat(64), name: SPOOF, customName: SPOOF, dpnsUsername: null, loaded: true, loadOnStartup: true, watchOnly: false, trezor: false, trezorPath: null, hasMnemonic: true, account: null, restored: false, canHaveAccounts: true, legacyIssued: false };

describe("a wallet name with bidi controls", () => {
  it("sits in an isolated element in the Remove wallet question", () => {
    const html = render(createElement(RemoveSheet, { row, displayName: SPOOF, network: { kind: "testnet", dirName: "testnet", unitName: "tDASH" }, onClose: () => {} }));
    const question = html.match(/<p class="sheet-warning"[^>]*>(.*?)<\/p>/s)?.[1] ?? "";
    expect(question).toMatch(/^Remove <bdi>/);
    expect(question).toContain(`<bdi>${SPOOF}</bdi>`);
    expect(question.replace(/<bdi>.*<\/bdi>/s, "")).not.toContain(SPOOF);
  });

  it("sits in an isolated element in the Recovery phrase dialog", () => {
    const html = render(createElement(RecoveryPhraseSheet, { walletId: null, onClose: () => {} }));
    expect(html).toContain(`<p class="recovery-of" data-testid="recovery-of"><bdi>${SPOOF}</bdi></p>`);
  });
});
