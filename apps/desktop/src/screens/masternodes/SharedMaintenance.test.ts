// Shared-masternode maintenance sheets: Dissolve Alone actor selection (#1002),
// standby export facts & alert variants, and multi-share Create standby (#998).

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { Backend } from "../../api/backend";
import type { NetworkInfo, SharedSession, SharedShares, Standby, WalletSummary } from "../../api/generated/types";
import { BackendContext } from "../../api/queries";
import { confirmedCoordinator, sharedShares, SH_MN, standbyPair } from "../../fixture/shared";
import { mnKeys } from "../../masternodes/queries";
import { DISSOLVE_FEE, shareLegend } from "../../masternodes/shared";
import { MaintenanceSheets, type MaintenanceCtx } from "./SharedMaintenance";

vi.mock("../../app/ui", async (original) => ({
  ...(await original<typeof import("../../app/ui")>()),
  useUi: (select: (state: unknown) => unknown) => select({ discreet: false, prefs: { unit: "dash", decimalDigits: 2, language: null } }),
}));

const TESTNET: NetworkInfo = { kind: "testnet", dirName: "testnet", unitName: "tDASH" };
const W = "fixture";
const wallet = { walletId: W, watchOnly: false } as WalletSummary;
const COIN = 100_000_000;

function render(el: ReactElement, seed: (q: QueryClient) => void = () => {}) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  seed(client);
  return renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: {} as Backend }, el)));
}

function twoShareCtx(): { c: MaintenanceCtx; session: SharedSession; shares: SharedShares } {
  const base = sharedShares({});
  // Wallet holds two share keys (share 0 and share 1), while the confirmed
  // registration session records share 1 (Bob) as the session's share.
  const shares: SharedShares = {
    ...base,
    shares: base.shares.map((f) => ({ ...f, mine: f.index === 0 || f.index === 1 })),
  };
  const coord = confirmedCoordinator();
  const session: SharedSession = {
    ...coord,
    rows: coord.rows.map((r) => ({ ...r, mine: r.index === 1 })),
  };
  const c: MaintenanceCtx = {
    wallet,
    network: TESTNET,
    hash: SH_MN,
    shares,
    legend: shareLegend(shares, session),
    session,
    standbys: [standbyPair()],
    onOpenSession: () => {},
  };
  return { c, session, shares };
}

describe("Dissolve Alone (#1002)", () => {
  it("takes the actor from the registration session's rows[].mine, not keychain-wide ownership, and labels another held share", () => {
    const { c } = twoShareCtx();
    // Seed preview ONLY for share 1 (the session's recorded share), with
    // engine's exact returns[].mine (true for actor share 1 ONLY).
    const html = render(createElement(MaintenanceSheets, { c, sheet: { kind: "dissolve", segment: "alone" }, onSheet: () => {} }), (q) => {
      q.setQueryData([...mnKeys.detail(W, c.hash), "previewDissolve", 1, DISSOLVE_FEE], {
        early: true,
        penalty: 20 * COIN,
        fee: DISSOLVE_FEE,
        validFromHeight: c.shares.fullValidFrom,
        returns: [
          { shareIndex: 0, amount: 41_142_857_142, refundAddress: "yAlice", mine: false },
          { shareIndex: 1, amount: 27_999_999_000, refundAddress: "yBob", mine: true },
          { shareIndex: 2, amount: 30_857_142_858, refundAddress: "yCarol", mine: false },
        ],
        warnings: [],
        totalDebit: 20 * COIN + DISSOLVE_FEE,
      });
    });
    // Must not render a radio picker offering share 0.
    expect(html).not.toContain('type="radio"');
    // Must render share 1's preview figures, not "Working out the figures…".
    expect(html).toContain('data-testid="sh-dissolve-figures"');
    expect(html).toContain("279.99999");
    // Must label the other held share (Alice, share 0) as yours, not lump it under plain "The others".
    expect(html).toContain("You get back (Bob)");
    expect(html).toContain("Remaining shares");
    expect(html).toContain("Alice · 411.42857142 tDASH · yours");
    expect(html).toContain("Carol · 308.57142858 tDASH");
  });
});

describe("Standby export and Create sheets (#998)", () => {
  const baseCtx = (standbys: Standby[]): MaintenanceCtx => {
    const shares = sharedShares({});
    const session = confirmedCoordinator();
    return { wallet, network: TESTNET, hash: SH_MN, shares, legend: shareLegend(shares, session), session, standbys, onOpenSession: () => {} };
  };

  it("names the share, the fee, and the variants in the file on the export sheet", () => {
    const s = standbyPair(1_319_400, { fee: 2_500 });
    const html = render(createElement(MaintenanceSheets, { c: baseCtx([s]), sheet: { kind: "export", standby: s }, onSheet: () => {} }));
    expect(html).toContain('data-testid="sh-export-facts"');
    expect(html).toContain("Alice");
    expect(html).toContain("0.000025 tDASH");
    expect(html).toContain("1,319,400");
  });

  it("shows an unknown-penalty alert when immediate is stored with penalty: null (own and other)", () => {
    const ownUnknown = standbyPair(1_319_400, { shareIndex: 0, penalty: null, immediate: true, source: "imported" });
    const ownHtml = render(createElement(MaintenanceSheets, { c: baseCtx([ownUnknown]), sheet: { kind: "export", standby: ownUnknown }, onSheet: () => {} }));
    expect(ownHtml).toContain("early-exit penalty");
    expect(ownHtml).toContain("your share");

    const otherUnknown = standbyPair(1_319_400, { shareIndex: 1, penalty: null, immediate: true, source: "imported" });
    const otherHtml = render(createElement(MaintenanceSheets, { c: baseCtx([otherUnknown]), sheet: { kind: "export", standby: otherUnknown }, onSheet: () => {} }));
    expect(otherHtml).toContain("early-exit penalty");
    expect(otherHtml).toContain("Bob");
  });

  it("for an immature full-only file, names fullValidFrom, does not say 'at any time', and points to Create", () => {
    const fullEarly = standbyPair(1_319_400, { shareIndex: 0, full: true, immediate: false, source: "imported" });
    const html = render(createElement(MaintenanceSheets, { c: baseCtx([fullEarly]), sheet: { kind: "export", standby: fullEarly }, onSheet: () => {} }));
    expect(html).not.toContain("at any time");
    expect(html).toContain("1,319,400");
    expect(html).toContain("Create");
  });

  it("Create standby says 'each of your shares (2)' and lists each share with penalty and fee before the passphrase", () => {
    const { c } = twoShareCtx();
    const html = render(createElement(MaintenanceSheets, { c, sheet: { kind: "create" }, onSheet: () => {} }));
    expect(html).toContain("each of your shares (2)");
    expect(html).toContain('data-testid="sh-standby-create-shares"');
    const sharesPos = html.indexOf('data-testid="sh-standby-create-shares"');
    const credPos = html.indexOf('data-testid="sh-standby-create-credential');
    expect(sharesPos).toBeGreaterThan(-1);
    expect(credPos).toBeGreaterThan(sharesPos);
    expect(html).toContain("Alice");
    expect(html).toContain("Bob");
    expect(html).toContain("20.00 tDASH");
    expect(html).toContain("0.00001 tDASH");
  });
});
