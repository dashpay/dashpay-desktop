// Regression tests for #1779: WCAG 2.5.3 label-content-name-mismatch across all 6 flagged controls.

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { Backend } from "../api/backend";
import type { WalletSummary } from "../api/generated/types";
import { BackendContext } from "../api/queries";
import { Toolbar, WalletSwitcher } from "../components/shell";
import { WelcomeSteps } from "./dashpay/Welcome";
import { ConsoleTab } from "./tools/Console";
import { ConsoleModel } from "../tools/console";
import { GrantModel } from "../tools/grant";

const stubBackend = {
  locale: "en-US",
  consoleCommands: async () => [],
  consoleRedact: async (s: string) => s,
  consoleExecute: async () => ({ text: "", isJson: false }),
} as unknown as Backend;

const WALLET: WalletSummary = {
  walletId: "w1",
  name: "Default",
  customName: null,
  dpnsUsername: null,
  watchOnly: false,
  trezor: false,
  hasMnemonic: true,
  account: null,
  restored: false,
  canHaveAccounts: true,
  legacyIssued: false,
  raisedLookahead: false,
  hd: true,
  birthHeight: 0,
  createdAt: null,
  balances: null,
};

const CHIP = null;

function wrap(node: ReturnType<typeof createElement>) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return renderToStaticMarkup(
    createElement(BackendContext.Provider, { value: stubBackend }, createElement(QueryClientProvider, { client }, node)),
  );
}

describe("WCAG 2.5.3 label-content-name-mismatch (#1779)", () => {
  it("identity-chip renders chip initials via CSS data-letters so visible text matches aria-label", () => {
    const html = wrap(
      createElement(WalletSwitcher, {
        wallets: [WALLET],
        current: WALLET,
        chip: CHIP,
      }),
    );
    expect(html).toContain('aria-label="Wallet, Default"');
    expect(html).toContain('data-letters="D"');
    // No DOM text node inside .identity-chip-avatar before the wallet name.
    expect(html).toMatch(/<span class="identity-chip-avatar" aria-hidden="true" data-letters="D"><\/span><bdi class="toolbar-wallet-name">Default<\/bdi>/);
  });

  it("toolbar-bell places the unread badge outside the button so the button has no conflicting visible text", () => {
    const html = wrap(
      createElement(Toolbar, {
        wallets: [WALLET],
        wallet: WALLET,
        chip: CHIP,
        unread: 120,
        canLock: true,
        onLock: () => {},
      }),
    );
    expect(html).toContain('data-testid="toolbar-bell"');
    expect(html).toContain('data-testid="toolbar-bell-badge"');
    // Badge is rendered after </button>, not inside it.
    expect(html).toMatch(/data-testid="toolbar-bell"[\s\S]*?<\/button><span class="toolbar-badge" data-testid="toolbar-bell-badge" aria-hidden="true">99\+<\/span>/);
  });

  it("WelcomeSteps buttons use visible text without aria-labelledby overriding the step number", () => {
    const html = wrap(
      createElement(WelcomeSteps, {
        onStep: () => {},
        disabled: false,
        canEdit: true,
        canShare: true,
      }),
    );
    expect(html).toContain('id="welcome-share"');
    expect(html).not.toContain('aria-labelledby="welcome-share-title"');
    expect(html).not.toContain('aria-labelledby="welcome-findFriends-title"');
    expect(html).not.toContain('aria-labelledby="welcome-editProfile-title"');
  });

  it("Console font buttons render A−/A+ glyphs via CSS data-glyph so aria-label matches WCAG 2.5.3", () => {
    const grants = new GrantModel(stubBackend);
    const model = new ConsoleModel(stubBackend, grants, false);
    const html = wrap(createElement(ConsoleTab, { model, wallets: [WALLET] }));
    expect(html).toMatch(/data-testid="console-font-smaller"[^>]*aria-label="Decrease font size"[^>]*><span class="console-font-glyph" aria-hidden="true" data-glyph="[^"]+"><\/span><\/button>/);
    expect(html).toMatch(/data-testid="console-font-larger"[^>]*aria-label="Increase font size"[^>]*><span class="console-font-glyph" aria-hidden="true" data-glyph="[^"]+"><\/span><\/button>/);
  });
});
