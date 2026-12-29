// Settings ▸ Security says when the passphrase is set but the vault's old key is still in the OS
// secret store (`osKeyRetirementPending`): until it goes, that key opens the vault without the
// passphrase, so the card does not read as plainly "Encrypted".

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { Backend } from "../../api/backend";
import type { LockStatus, NetworkInfo } from "../../api/generated/types";
import { BackendContext, keys } from "../../api/queries";
import { SecurityText } from "../../settings/security";
import { SecurityTab } from "./Security";

vi.mock("react", async (importOriginal) => {
  const real = await importOriginal<typeof import("react")>();
  const useSyncExternalStore: typeof real.useSyncExternalStore = (subscribe, get, server) => real.useSyncExternalStore(subscribe, get, server ?? get);
  return { ...real, default: { ...real, useSyncExternalStore }, useSyncExternalStore };
});

const UNLOCKED: LockStatus = { state: "unlocked", encrypted: true, quickUnlockEnrolled: false, failedAttempts: 0, retryAfterSecs: null, walletsWithSecrets: [] };

const MAINNET: NetworkInfo = { kind: "mainnet", dirName: "mainnet", unitName: "DASH" };
const TESTNET: NetworkInfo = { kind: "testnet", dirName: "testnet", unitName: "tDASH" };

function render(status: LockStatus, network = MAINNET): string {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } });
  client.setQueryData(keys.lockStatus, status);
  const backend = { kind: "fixture", locale: "en-US" } as unknown as Backend;
  return renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: backend }, createElement(SecurityTab, { network }))));
}

const WARNING = 'data-testid="settings-old-key-not-removed"';

describe("the OS-store key left after encrypting", () => {
  it("shows a warning beside Encrypted while it is pending", () => {
    const html = render({ ...UNLOCKED, osKeyRetirementPending: true });
    expect(html).toContain(WARNING);
    expect(html).toContain(SecurityText.oldKeyNotRemoved.replace(/'/g, "&#x27;"));
  });

  it("shows none once it is gone", () => {
    expect(render(UNLOCKED)).not.toContain(WARNING);
    expect(render({ ...UNLOCKED, osKeyRetirementPending: false })).not.toContain(WARNING);
  });
});

describe("spending limit unit", () => {
  it("renders tDASH options on testnet and DASH options on mainnet", () => {
    const testHtml = render(UNLOCKED, TESTNET);
    expect(testHtml).toContain("0.5 tDASH");
    expect(testHtml).not.toContain("0.5 DASH");
    const mainHtml = render(UNLOCKED, MAINNET);
    expect(mainHtml).toContain("0.5 DASH");
    expect(mainHtml).not.toContain("0.5 tDASH");
  });
});
