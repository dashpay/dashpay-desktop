import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DashPayStatus, NetworkKind, RegistrationQuote, ShieldedCheckName, ShieldedReadiness } from "../../api/generated/types";
import type { usePoolBalances } from "../../api/queries";
import { DEFAULT_PREFS, ui } from "../../app/ui";
import type { PayWithInputs } from "../../dashpay/payWith";
import { JOIN_COPY, type StatusInputs } from "../../dashpay/status";
import { resetWizards } from "../../dashpay/wizard";
import { JoinDashPayPage } from "./JoinDashPay";

type PoolBalances = ReturnType<typeof usePoolBalances>;

const REFUSED = vi.hoisted(() => ({ error: { code: "platform.insufficient_credits", message: "", data: null } }));
const state = vi.hoisted(() => ({
  trezor: false,
  inputs: null as unknown as StatusInputs,
  quote: { totalDuffs: 3_002_260, availableDuffs: 1_000_000 } as { totalDuffs: number; availableDuffs: number } | undefined,
  readiness: null as ShieldedReadiness | null,
  pools: { platform: 0, shielded: 0, shieldedHold: null } as unknown as PoolBalances,
  platform: undefined as PayWithInputs["platform"],
  identity: { availableDuffs: 0, readiness: null as ShieldedReadiness | null, platform: undefined as PayWithInputs["platform"] },
  identityReads: 0,
  pending: 0,
}));

vi.mock("../../onboarding/model", async (original) => ({
  ...(await original<typeof import("../../onboarding/model")>()),
  useModel: (model: unknown) => model,
}));
vi.mock("../../api/queries", async (original) => ({
  ...(await original<typeof import("../../api/queries")>()),
  useBackend: () => ({ locale: "en-US" }),
  usePoolBalances: () => state.pools,
  useWallets: () => ({ data: [{ walletId: "w", trezor: state.trezor }] }),
}));
vi.mock("../../transfer/shieldArriving", () => ({ useShieldArriving: () => 0, useShieldToFinish: () => ({ duffs: null, finish: () => undefined }) }));
vi.mock("../../payments/coreGap", () => ({ useDashElsewhere: (_w: string, _n: unknown, offered: number | null) => (offered === null ? undefined : { arriving: state.pending, held: null }) }));
vi.mock("../../coinjoin/queries", async (original) => ({
  ...(await original<typeof import("../../coinjoin/queries")>()),
  useCoinJoinStatus: () => ({ isSuccess: false, data: undefined }),
}));
vi.mock("../../dashpay/queries", async (original) => ({
  ...(await original<typeof import("../../dashpay/queries")>()),
  useStatusInputs: () => ({ inputs: state.inputs, retry: () => undefined }),
  useUsernameQuoteRead: (_walletId: string, enabled: boolean, identityOnly = false) => {
    if (identityOnly && enabled) state.identityReads++;
    return { isFetched: enabled, data: !enabled ? undefined : identityOnly ? { totalDuffs: 3_002_260, availableDuffs: state.identity.availableDuffs } : state.quote };
  },
  useShieldedReadiness: (_walletId: string, enabled = true, identityOnly = false) => (!enabled ? null : identityOnly ? state.identity.readiness : state.readiness),
  usePlatformSource: (_walletId: string, enabled = true, identityOnly = false) => (!enabled ? undefined : identityOnly ? state.identity.platform : state.platform),
  useRegistrations: () => ({ data: [], isSuccess: true, isError: false, refetch: async () => ({ isSuccess: true, data: [] }) }),
  useNamesRead: () => undefined,
}));

function renderPage(opts: {
  network?: NetworkKind;
  trezor?: boolean;
  status?: DashPayStatus;
  availableDuffs?: number;
  discreet?: boolean;
  readiness?: ShieldedReadiness | null;
  held?: boolean;
  platform?: PayWithInputs["platform"];
  pending?: number;
  identity?: Partial<typeof state.identity>;
} = {}) {
  const kind = opts.network ?? "mainnet";
  const unitName = kind === "mainnet" ? "DASH" : "tDASH";
  state.trezor = !!opts.trezor;
  state.inputs = {
    status: opts.status ?? { kind: "noIdentity", reason: null },
    statusError: false,
    main: undefined,
    registration: undefined,
    lock: "unlocked",
    syncPercent: null,
    networkStopped: false,
    date: (secs) => `day ${secs}`,
    amount: (duffs) => `${duffs / 1e8} ${unitName}`,
    discreet: opts.discreet ?? false,
  };
  state.quote = { totalDuffs: 3_002_260, availableDuffs: opts.availableDuffs ?? 1_000_000 };
  state.readiness = opts.readiness ?? null;
  state.pools = { platform: 0, shielded: 0, shieldedHold: opts.held ? { credits: "3000000000" } : null } as unknown as PoolBalances;
  state.platform = "platform" in opts ? opts.platform : REFUSED;
  state.pending = opts.pending ?? 0;
  state.identity = { availableDuffs: state.quote.availableDuffs, readiness: state.readiness, platform: state.platform, ...opts.identity };
  state.identityReads = 0;
  return renderToStaticMarkup(
    createElement(JoinDashPayPage, {
      walletId: "w",
      network: { kind, dirName: kind, unitName },
    }),
  );
}

const shieldedOff = () => ui.set({ prefs: { ...DEFAULT_PREFS, experimentalOverrides: { mainnet: { shieldedRegistration: false } } } });

describe("JoinDashPayPage shortfall", () => {
  beforeEach(() => {
    resetWizards();
    ui.set({ route: "joinDashPay", invitation: null, prefs: DEFAULT_PREFS });
  });
  afterEach(() => ui.set({ prefs: DEFAULT_PREFS }));

  it("reserves the watch-only explanation for unpaired accounts", () => {
    const status = { kind: "noIdentity", reason: "watchOnly" } as const;
    expect(renderPage({ status })).toContain(JOIN_COPY.watchOnly);
    const paired = renderPage({ status, trezor: true });
    expect(paired).not.toContain(JOIN_COPY.watchOnly);
    expect(paired).toContain("Use a separate software wallet to join.");
  });

  it("shows the plain shortfall with Shielded turned off, its readiness unread and the balance short", () => {
    shieldedOff();
    const html = renderPage({ network: "mainnet", availableDuffs: 1_000_000, readiness: null });
    expect(html).toContain('data-testid="join-shortfall"');
    expect(html).toContain(JOIN_COPY.shortfallMore("0.021 DASH"));
    expect(html).not.toContain('data-testid="join-shielded-readiness"');
  });

  it("hides the shortfall while syncing and shows it once synced", () => {
    shieldedOff();
    const syncing = renderPage({ network: "mainnet", status: { kind: "noIdentity", reason: "waitingForSync" }, availableDuffs: 0 });
    expect(syncing).not.toContain('data-testid="join-shortfall"');

    const synced = renderPage({ network: "mainnet", status: { kind: "noIdentity", reason: null }, availableDuffs: 0 });
    expect(synced).toContain('data-testid="join-shortfall"');
    expect(synced).toContain(JOIN_COPY.shortfall("0.031 DASH"));
  });

  it("shows the plain shortfall in discreet mode without revealing balances", () => {
    shieldedOff();
    const html = renderPage({ network: "mainnet", availableDuffs: 1_000_000, discreet: true });
    expect(html).toContain('data-testid="join-shortfall"');
    expect(html).toContain(JOIN_COPY.shortfallDiscreet("0.031 DASH"));
    expect(html).not.toContain("0.01 DASH");
    expect(html).not.toContain("0.021 DASH");
  });

  it.each(["mainnet", "testnet"] as const)("keeps null meaning unread on %s while Shielded readiness has not loaded", (network) => {
    const html = renderPage({ network, availableDuffs: 1_000_000, readiness: null });
    expect(html).not.toContain('data-testid="join-shortfall"');
  });
});

describe("JoinDashPayPage with no Dash", () => {
  const readiness = (failed: ShieldedCheckName | null): ShieldedReadiness => ({
    denomination: "3000000000",
    checks: (["balance", "rested"] as const).map((check) => ({ check, ready: check !== failed })),
    readyAt: null,
    poolNotes: null,
    poolRequired: 250,
    change: null,
  });
  const has = (html: string, id: string) => html.includes(`data-testid="${id}"`);
  const broke = { network: "testnet", availableDuffs: 0, readiness: readiness("balance") } as const;

  beforeEach(() => {
    resetWizards();
    ui.set({ route: "joinDashPay", invitation: null, prefs: DEFAULT_PREFS });
  });
  afterEach(() => ui.set({ prefs: DEFAULT_PREFS }));

  it("offers Receive Dash in place of Create username, and keeps the invitation", () => {
    const html = renderPage(broke);
    expect(html).toContain("Add about 0.031 tDASH to create a username.");
    expect(has(html, "join-receive")).toBe(true);
    expect(has(html, "join-create")).toBe(false);
    expect(has(html, "join-invitation")).toBe(true);
    expect(html).toMatch(/data-testid="join-identity-only"[^>]*disabled/);
  });

  it("offers an identity without a username while a balance can pay for it, by its own price", () => {
    const off = (opts: Parameters<typeof renderPage>[0]) => {
      const html = renderPage({ ...broke, ...opts });
      expect(has(html, "join-receive")).toBe(true);
      return /data-testid="join-identity-only"[^>]*disabled/.test(html);
    };
    expect(off({})).toBe(true);
    expect(off({ identity: { platform: { quote: {} as RegistrationQuote } } })).toBe(false);
    expect(off({ identity: { readiness: readiness(null) } })).toBe(false);
    expect(off({ identity: { readiness: readiness("rested") } })).toBe(false);
    // It waits for the first read, and a read that failed says nothing against it.
    expect(off({ identity: { platform: undefined } })).toBe(true);
    expect(off({ identity: { readiness: null } })).toBe(true);
    expect(off({ identity: { platform: { error: { code: "platform.unavailable", message: "", data: null } } } })).toBe(false);
    // Mainnet takes no Platform registration: the Dash wallet and Shielded decide, or the Dash wallet
    // alone with Shielded turned off.
    const paid = { readiness: readiness(null), platform: { quote: {} as RegistrationQuote } };
    expect(off({ network: "mainnet", identity: { platform: paid.platform } })).toBe(true);
    expect(off({ network: "mainnet", identity: paid })).toBe(false);
    shieldedOff();
    expect(off({ network: "mainnet", identity: paid })).toBe(true);
  });

  it("reads an identity's price only under a username shortfall", () => {
    renderPage(broke);
    expect(state.identityReads).toBeGreaterThan(0);
    renderPage({ ...broke, availableDuffs: 10e8 });
    expect(state.identityReads).toBe(0);
  });

  it("with enough Dash on its way, says so beside Create username, off but still able to hold the focus", () => {
    const html = renderPage({ ...broke, pending: 3_100_000 });
    expect(html).toContain("Your Dash is arriving.");
    expect(has(html, "join-receive")).toBe(false);
    expect(html).toMatch(/<button(?=[^>]*data-testid="join-create")(?=[^>]*aria-disabled="true")(?![^>]* disabled)/);
  });

  it("shows Create username when Platform or Shielded can pay, and while one is unread", () => {
    for (const opts of [{ ...broke, platform: { quote: {} as RegistrationQuote } }, { ...broke, platform: undefined }, { ...broke, readiness: readiness(null) }, { ...broke, readiness: null }]) {
      const html = renderPage(opts);
      expect(has(html, "join-create")).toBe(true);
      expect(has(html, "join-shortfall")).toBe(false);
    }
  });

  it("shows the Shielded readiness only for funds that will pay", () => {
    expect(has(renderPage(broke), "join-shielded-readiness")).toBe(false);
    expect(has(renderPage({ ...broke, availableDuffs: 10e8 }), "join-shielded-readiness")).toBe(false);
    expect(has(renderPage({ ...broke, readiness: readiness("rested") }), "join-shielded-readiness")).toBe(true);
    expect(has(renderPage({ ...broke, held: true }), "join-shielded-readiness")).toBe(true);
  });
});
