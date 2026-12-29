import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ShieldedCheckName, ShieldedReadiness } from "../../api/generated/types";
import type { usePoolBalances } from "../../api/queries";
import { DEFAULT_PREFS, ui } from "../../app/ui";
import type { PayWithInputs } from "../../dashpay/payWith";
import { READINESS_FAILED, type StatusInputs } from "../../dashpay/status";
import type { RegistrationWizard } from "../../dashpay/wizard";
import { GrantModel } from "../../tools/grant";
import { autoSource, WizardSteps } from "./Registration";

type PoolBalances = ReturnType<typeof usePoolBalances>;

const state = vi.hoisted(() => ({
  core: { availableDuffs: 10e8, totalDuffs: 3_002_260 } as PayWithInputs["core"],
  pools: { platform: 5e8, shielded: 2e8, shieldedHold: null } as unknown as PoolBalances,
  readiness: null as ShieldedReadiness | null,
  platform: undefined as PayWithInputs["platform"],
}));

vi.mock("../../onboarding/model", async (original) => ({
  ...(await original<typeof import("../../onboarding/model")>()),
  useModel: (model: unknown) => model,
}));
vi.mock("../../api/queries", async (original) => ({
  ...(await original<typeof import("../../api/queries")>()),
  useBackend: () => ({ locale: "en-US" }),
  usePoolBalances: () => state.pools,
}));
vi.mock("../../transfer/shieldArriving", () => ({ useShieldArriving: () => ({ arriving: 0, toFinish: null, finish: () => undefined }) }));
vi.mock("../../payments/coreGap", () => ({ useCoreGap: () => null, useCoreGapText: () => null, useDashElsewhere: (_w: string, _n: unknown, offered: number | null) => (offered === null ? undefined : { arriving: 0, held: null }) }));
vi.mock("../../dashpay/queries", async (original) => ({
  ...(await original<typeof import("../../dashpay/queries")>()),
  useUsernameQuote: () => state.core,
  useUsernameQuoteRead: () => ({ data: state.core ?? undefined, isError: false }),
  useShieldedReadiness: () => state.readiness,
  useShieldedRead: () => ({ readiness: state.readiness, latest: "read" }),
  useShieldedClosed: () => false,
  usePlatformSource: () => state.platform,
  useVote: () => ({ left: null, closed: null }),
}));

const CHECKS: ShieldedCheckName[] = ["poolActive", "featureOn", "denomination", "balance", "noUnsettledSpend", "synced", "rested", "poolSize"];
const readiness = (failed: ShieldedCheckName | null, readyAt: number | null = null): ShieldedReadiness => ({
  denomination: "3000000000",
  checks: CHECKS.map((check) => ({ check, ready: check !== failed })),
  readyAt,
  poolNotes: failed === "poolSize" ? 120 : null,
  poolRequired: 250,
  change: "7000000000",
});

const wiz = {
  mode: { kind: "core" },
  step: "source",
  source: null,
  setSource: () => undefined,
  pickSource: () => undefined,
  close: () => undefined,
  withoutPrivacy: () => undefined,
  grants: new GrantModel({} as never),
} as unknown as RegistrationWizard;

const inputs = {
  amount: (duffs: number) => `${duffs / 1e8} DASH`,
  discreet: false,
  date: () => "",
} as unknown as StatusInputs;

function renderStep(r: ShieldedReadiness | null, shieldedDuffs: number | null = 2e8, network: "testnet" | "mainnet" = "testnet") {
  state.readiness = r;
  state.pools = { platform: 5e8, shielded: shieldedDuffs, shieldedHold: null } as unknown as PoolBalances;
  return renderToStaticMarkup(createElement(WizardSteps, {
    wiz,
    walletId: "w",
    inputs,
    network: { kind: network, dirName: network, unitName: network === "mainnet" ? "DASH" : "tDASH" },
    onCore: () => undefined,
  }));
}

describe("PrivacyStep heading and body", () => {
  afterEach(() => ui.set({ prefs: DEFAULT_PREFS }));

  it("offers Shielded on mainnet as elsewhere", () => {
    const html = renderStep(readiness(null), 2e8, "mainnet");
    expect(html).toContain("Make your username private");
    expect(html).toContain('data-testid="pay-with-shielded"');
    expect(html).toContain('data-testid="pay-with-core"');
    expect(html).not.toContain('data-testid="privacy-advanced"');
  });

  it("omits Shielded once it is turned off, even when a cached readiness quote is ready", () => {
    ui.set({ prefs: { ...DEFAULT_PREFS, experimentalOverrides: { mainnet: { shieldedRegistration: false } } } });
    const html = renderStep(readiness(null), 2e8, "mainnet");
    expect(html).toContain('data-testid="pay-with-core"');
    expect(html).not.toContain('data-testid="pay-with-shielded"');
    expect(html).not.toContain('data-testid="privacy-body"');
  });

  it("uses Pay for your username and omits the privacy body when Shielded is not offered", () => {
    for (const r of [readiness("poolActive"), readiness("featureOn"), readiness("denomination")]) {
      const html = renderStep(r);
      expect(html).toContain('data-testid="registration-pay-with"');
      expect(html).toContain("Pay for your username");
      expect(html).not.toContain("Make your username private");
      expect(html).not.toContain('data-testid="privacy-body"');
      expect(html).not.toContain("Paying from your Shielded balance keeps your payment activity private");
      expect(html).toContain('data-testid="pay-with-core"');
      expect(html).toContain("Funds will be traceable to your username");
      expect(html).not.toContain('data-testid="pay-with-shielded"');
      expect(html).not.toContain('data-testid="privacy-shield-first"');
    }
  });

  it("says that Shielded could not be read beside a Dash wallet that can pay, and picks neither", () => {
    const html = renderStep(READINESS_FAILED);
    expect(html).toContain("Make your username private");
    expect(html).toContain('data-testid="pay-with-shielded-reason"');
    expect(html).toContain('data-testid="pay-with-core"');
    expect(html).not.toContain('checked=""');
  });

  it("keeps the privacy title, and no body under it, when Shielded is offered and can pay", () => {
    const html = renderStep(readiness(null));
    expect(html).toContain("Make your username private");
    expect(html).not.toContain('data-testid="privacy-body"');
    expect(html).toContain('data-testid="pay-with-shielded"');
    expect(html).toContain('data-testid="pay-with-core"');
  });

  it("keeps the privacy title, and no body under it, when Shielded is offered with a tip card", () => {
    for (const [r, bal] of [
      [readiness("balance"), 0],
      [readiness("balance"), 1_000_000],
      [readiness("rested", 1_700_000_000), 2e8],
      [readiness("poolSize"), 2e8],
      [readiness("synced"), 2e8],
    ] as const) {
      const html = renderStep(r, bal);
      expect(html).toContain("Make your username private");
      expect(html).not.toContain('data-testid="privacy-body"');
      expect(html).toContain('data-testid="privacy-tip"');
    }
  });
});

describe("PrivacyStep with no Dash anywhere", () => {
  afterEach(() => {
    state.core = { availableDuffs: 10e8, totalDuffs: 3_002_260 };
    state.platform = undefined;
    ui.set({ prefs: DEFAULT_PREFS });
  });

  it("says what to add and offers Receive Dash, never to shield or to go on", () => {
    state.core = { availableDuffs: 0, totalDuffs: 3_002_260 };
    state.platform = { error: { code: "platform.insufficient_credits", message: "", data: null } };
    for (const [r, network, shieldedRegistration] of [[readiness("balance"), "testnet", true], [readiness("balance"), "mainnet", true], [null, "mainnet", false]] as const) {
      ui.set({ prefs: { ...DEFAULT_PREFS, experimentalOverrides: { mainnet: { shieldedRegistration } } } });
      const html = renderStep(r, 0, network);
      expect(html).toContain("Add about 0.031 DASH to create a username.");
      expect(html).toContain('data-testid="registration-receive"');
      for (const id of ["privacy-tip", "privacy-shield-first", "privacy-without", "registration-next", "registration-source-cost"]) expect(html).not.toContain(`data-testid="${id}"`);
    }
  });

  it("resting Shielded funds wait alone: nothing to shield, no Dash wallet to pay from", () => {
    state.core = { availableDuffs: 0, totalDuffs: 3_002_260 };
    state.platform = { error: { code: "platform.insufficient_credits", message: "", data: null } };
    const html = renderStep(readiness("rested", 1_700_000_000));
    expect(html).toContain('data-kind="resting"');
    for (const id of ["privacy-shield-first", "privacy-without", "registration-source-cost"]) expect(html).not.toContain(`data-testid="${id}"`);
  });
});

describe("autoSource: a phone's choice of where a username is paid from", () => {
  const row = (source: "core" | "platform" | "shielded", reason: string | null = null) => ({ source, label: source, balance: "1 DASH", reason });
  const core = row("core");

  it("pays from Shielded when it can pay now", () => {
    expect(autoSource({ kind: "sources", rows: [row("shielded"), core], preselect: "shielded", platform: null }, core, "read", "read")).toBe("shielded");
  });

  it("pays from the Dash wallet when Shielded cannot (or is not offered) and the Dash wallet can", () => {
    expect(autoSource({ kind: "sources", rows: [core], preselect: null, platform: null }, core, "read", "read")).toBe("core");
    expect(autoSource({ kind: "tip", tip: { kind: "nothing", title: "", text: "" }, corePays: true, shieldFirst: true, platform: null }, core, "read", "read")).toBe("core");
  });

  it("never picks the Dash wallet by itself while Shielded could not be read: it may have enough", () => {
    const unread = { kind: "sources" as const, rows: [row("shielded", "Dash Platform did not answer. Try again."), core], preselect: null, platform: null };
    expect(autoSource(unread, core, "read", "failed")).toBeNull();
    // An earlier answer that it could not pay is kept, and says nothing of what arrived since.
    const nothing = { kind: "tip" as const, tip: { kind: "nothing" as const, title: "", text: "" }, corePays: true, shieldFirst: true, platform: null };
    expect(autoSource(nothing, core, "read", "failed")).toBeNull();
    expect(autoSource(nothing, core, "read", "reading")).toBe("wait");
  });

  it("never picks Platform by itself: its payment is public, which the step says", () => {
    const platform = row("platform");
    expect(autoSource({ kind: "sources", rows: [platform], preselect: null, platform: null }, row("core", "Not enough here."), "read", "read")).toBeNull();
  });

  it("waits while a source is still being read", () => {
    expect(autoSource({ kind: "loading", platform: null }, core, "read", "read")).toBe("wait");
    expect(autoSource({ kind: "sources", rows: [core], preselect: null, platform: null }, core, "reading", "read")).toBe("wait");
  });

  it("keeps the step when neither can pay, or the Dash wallet's quote was refused", () => {
    const short = row("core", "Not enough here.");
    expect(autoSource({ kind: "short", platform: null }, short, "read", "read")).toBeNull();
    expect(autoSource({ kind: "sources", rows: [short], preselect: null, platform: null }, short, "read", "read")).toBeNull();
    expect(autoSource({ kind: "tip", tip: { kind: "nothing", title: "", text: "" }, corePays: true, shieldFirst: true, platform: null }, short, "read", "read")).toBeNull();
    expect(autoSource({ kind: "sources", rows: [core], preselect: null, platform: null }, core, "failed", "read")).toBeNull();
  });
});
