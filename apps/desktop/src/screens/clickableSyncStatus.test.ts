import { createElement, isValidElement, type ReactElement, type ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { NameAvailability, RegistrationQuote, ShieldedReadiness, SyncStatus, UsernameCheck } from "../api/generated/types";
import { ui } from "../app/ui";
import { StatusBar } from "../components/shell";
import { homeCard, type StatusInputs } from "../dashpay/status";
import { RegistrationWizard } from "../dashpay/wizard";
import { DashPayCard, defaultCardAction } from "./dashpay/DashPayCard";
import { WizardSteps } from "./dashpay/Registration";

const mockState = vi.hoisted(() => ({
  check: {
    valid: true,
    normalized: "a11ce-77",
    contested: false,
    rules: [
      { rule: "minLength", passed: true },
      { rule: "maxLength", passed: true },
      { rule: "allowedCharacters", passed: true },
      { rule: "noEdgeHyphen", passed: true },
      { rule: "noDoubleHyphen", passed: true },
    ],
  } as UsernameCheck | undefined,
  availability: { kind: "available", contested: false, votePollMs: null } as NameAvailability | undefined,
  pending: false,
  quote: {
    contested: false,
    lockDuffs: 3_000_000,
    feeDuffs: 2_260,
    totalDuffs: 3_002_260,
    remainingCredits: "1000000000",
    availableDuffs: 10e8,
    tooManyCoins: false,
    grant: { maxDuffs: 3_002_261, maxCredits: "2000000000" },
    readiness: null,
    platform: null,
  } as RegistrationQuote,
  readiness: {
    denomination: "3000000000",
    checks: [{ check: "balance", ready: false }],
    readyAt: null,
    poolNotes: 300,
    poolRequired: 250,
    change: "0",
  } as ShieldedReadiness | null,
  platform: undefined as { quote: RegistrationQuote } | { error: unknown } | undefined,
}));

vi.mock("../api/queries", async (original) => ({
  ...(await original<typeof import("../api/queries")>()),
  useBackend: () => ({ locale: "en-US" }),
  usePoolBalances: () => ({ platform: 0, shielded: 0, shieldedHold: null }),
}));

vi.mock("../onboarding/model", async (original) => ({
  ...(await original<typeof import("../onboarding/model")>()),
  useModel: (model: unknown) => model,
}));

vi.mock("../transfer/shieldArriving", () => ({ useShieldArriving: () => ({ arriving: 0, toFinish: null, finish: () => undefined }) }));
vi.mock("../payments/coreGap", () => ({ useCoreGapText: () => null, useDashElsewhere: () => undefined }));
vi.mock("../dashpay/queries", async (original) => ({
  ...(await original<typeof import("../dashpay/queries")>()),
  useNameChecks: () => ({ check: mockState.check, availability: mockState.availability, pending: mockState.pending }),
  useUsernameCheck: () => ({ data: mockState.check }),
  useLabelQuote: () => ({ data: mockState.quote, dataUpdatedAt: Date.now(), isError: false, error: null, refetch: vi.fn() }),
  useNameCredits: () => ({ data: undefined, isError: false, error: null }),
  useShieldedReadiness: () => mockState.readiness,
  useShieldedRead: () => ({ readiness: mockState.readiness, latest: "read" }),
  useShieldedClosed: () => false,
  usePlatformSource: () => mockState.platform,
  useUsernameQuote: () => mockState.quote,
  useUsernameQuoteRead: () => ({ data: mockState.quote, isError: false }),
  useVote: () => ({ left: "1 hour 30 minutes", closed: null }),
  useVotePrice: () => null,
}));

function captureTree<P extends object>(Component: (props: P) => ReactNode, props: P): { tree: ReactNode; html: string } {
  let tree: ReactNode = null;
  function Capture() {
    tree = Component(props);
    return tree;
  }
  const html = renderToStaticMarkup(createElement(Capture));
  return { tree, html };
}

function findByTestId(node: ReactNode, testId: string): ReactElement<Record<string, unknown>> | null {
  if (!node || typeof node !== "object") return null;
  if (Array.isArray(node)) {
    for (const child of node) {
      const hit = findByTestId(child, testId);
      if (hit) return hit;
    }
    return null;
  }
  if (!isValidElement(node)) return null;
  const el = node as ReactElement<Record<string, unknown>>;
  if (el.props["data-testid"] === testId) return el;
  return findByTestId(el.props.children as ReactNode, testId);
}

function findByType(node: ReactNode, type: string): ReactElement<Record<string, unknown>> | null {
  if (!node || typeof node !== "object") return null;
  if (Array.isArray(node)) {
    for (const child of node) {
      const hit = findByType(child, type);
      if (hit) return hit;
    }
    return null;
  }
  if (!isValidElement(node)) return null;
  const el = node as ReactElement<Record<string, unknown>>;
  if (el.type === type) return el;
  return findByType(el.props.children as ReactNode, type);
}

const SYNCING: SyncStatus = {
  running: true,
  caughtUp: false,
  checking: null,
  scan: null,
  activePhase: "filters",
  phases: [
    { phase: "headers", currentHeight: 1000, targetHeight: 1000, done: true },
    { phase: "filterHeaders", currentHeight: 1000, targetHeight: 1000, done: true },
    { phase: "filters", currentHeight: 600, targetHeight: 1000, done: false },
    { phase: "masternodes", currentHeight: 0, targetHeight: 1000, done: false },
  ],
  tipHeight: 1000,
  tipTime: 1_700_000_000,
  chainlockHeight: 1000,
  connectedPeers: 8,
  secondsSinceProgress: 0, stuck: false,
};

const UNLOCKED = {
  state: "unlocked" as const,
  encrypted: true,
  quickUnlockEnrolled: false,
  failedAttempts: 0,
  retryAfterSecs: null,
  walletsWithSecrets: ["w1"],
};

function waitingInputs(reason: "waitingForSync" | null = "waitingForSync"): StatusInputs {
  return {
    status: { kind: "noIdentity", reason },
    statusError: false,
    main: undefined,
    registration: undefined,
    lock: "unlocked",
    syncPercent: reason === "waitingForSync" ? 65.0 : null,
    networkStopped: false,
    date: String,
    amount: (duffs) => `${duffs / 1e8} tDASH`,
    discreet: false,
  };
}

function makeWizard() {
  const api = {
    startRegistration: vi.fn(),
    registerName: vi.fn(),
    authorize: vi.fn(),
    lockStatus: vi.fn(),
    paymentAuthentication: vi.fn(),
  };
  const wiz = new RegistrationWizard(api as never, "w1");
  return { wiz, api };
}

afterEach(() => {
  ui.set({ dialog: null, route: "home" });
  mockState.readiness = {
    denomination: "3000000000",
    checks: [{ check: "balance", ready: false }],
    readyAt: null,
    poolNotes: 300,
    poolRequired: 250,
    change: "0",
  };
  mockState.platform = undefined;
});

describe("clickable sync status controls", () => {
  it("Home DashPay waiting pill is a button with an accessible name that opens Sync progress", () => {
    const card = homeCard(waitingInputs("waitingForSync"))!;
    expect(card.state).toBe("joinWaiting");
    expect(card.action).toMatchObject({ kind: "join", disabled: false });

    const { tree, html } = captureTree(DashPayCard, {
      card,
      onAction: (kind) => defaultCardAction(kind, () => {}, () => {}),
    });
    expect(html).toContain('<button type="button" class="dashpay-card-note" data-testid="dashpay-card-note"');
    expect(html).toContain('aria-label="Available after sync finishes · 65% — Show sync progress"');

    const pill = findByTestId(tree, "dashpay-card-note");
    expect(pill).not.toBeNull();
    expect(pill!.type).toBe("button");
    expect(pill!.props.type).toBe("button");

    expect(ui.get().dialog).toBeNull();
    (pill!.props.onClick as () => void)();
    expect(ui.get().dialog).toBe("sync");
  });

  it("bottom status bar sync indicator is a button with an accessible name that opens Sync progress", () => {
    const openSync = () => ui.set({ dialog: "sync" });
    const { tree, html } = captureTree(StatusBar, {
      sync: SYNCING,
      lock: UNLOCKED,
      unitName: "tDASH",
      hd: true,
      onUnlock: () => {},
      onSync: openSync,
    });
    const trigger = findByTestId(tree, "status-sync-trigger");
    expect(trigger).not.toBeNull();
    expect(trigger!.type).toBe("button");
    expect(trigger!.props.type).toBe("button");
    expect(trigger!.props["aria-label"]).toBe("Synchronizing with network… 86% — Show sync progress");

    expect(ui.get().dialog).toBeNull();
    (trigger!.props.onClick as () => void)();
    expect(ui.get().dialog).toBe("sync");

    expect(html).toContain('data-testid="status-sync-trigger"');
    expect(html).toContain('data-testid="status-state"');
    expect(html).toContain("Synchronizing with network…");
    expect(html).toContain(">86%<");
  });
});

function renderActiveStep(wiz: RegistrationWizard, inputs: StatusInputs) {
  const { tree: wizardTree } = captureTree(WizardSteps, { wiz, walletId: "w1", inputs, network: { kind: "testnet", dirName: "testnet", unitName: "tDASH" }, onCore: () => wiz.withoutPrivacy() });
  const stepChild = (wizardTree as ReactElement<{ children: ReactNode[] }>).props.children.find((c) => isValidElement(c)) as ReactElement<Record<string, unknown>>;
  return captureTree(stepChild.type as (p: Record<string, unknown>) => ReactNode, stepChild.props);
}

describe("username flow mid-sync", () => {
  it("shows read-only DPNS availability while keeping registration disabled with a reason and way back", () => {
    const { wiz, api } = makeWizard();
    wiz.begin({ kind: "core" }, "name", true);
    wiz.setLabel("alice-77");
    expect(wiz.source).toBeNull();
    const nextSpy = vi.spyOn(wiz, "next");

    const { html: syncingHtml } = captureTree(WizardSteps, { wiz, walletId: "w1", inputs: waitingInputs("waitingForSync"), network: { kind: "testnet", dirName: "testnet", unitName: "tDASH" }, onCore: () => wiz.withoutPrivacy() });
    expect(syncingHtml).toContain('data-testid="registration-name"');
    expect(syncingHtml).toContain("Username available");
    expect(syncingHtml).toContain('data-testid="registration-sync-wait"');
    expect(syncingHtml).toContain("You can create a username once the wallet has synced.");
    expect(syncingHtml).toMatch(/data-testid="registration-next"[^>]*disabled=""/);
    expect(syncingHtml).toContain('data-testid="registration-cancel"');
    expect(api.startRegistration).not.toHaveBeenCalled();

    // Render NameStep's element directly from WizardSteps' child to verify form submit stays blocked and Cancel returns.
    const { tree: nameTree } = renderActiveStep(wiz, waitingInputs("waitingForSync"));
    const form = findByType(nameTree, "form");
    expect(form).not.toBeNull();
    (form!.props.onSubmit as (e: { preventDefault: () => void }) => void)({ preventDefault: () => {} });
    expect(nextSpy).not.toHaveBeenCalled();
    expect(wiz.step).toBe("name");

    const cancel = findByTestId(nameTree, "registration-cancel");
    expect(cancel).not.toBeNull();
    (cancel!.props.onClick as () => void)();
    expect(wiz.step).toBeNull();

    // Once sync finishes, the sync-wait notice clears and Continue becomes enabled.
    wiz.begin({ kind: "core" }, "name", true);
    wiz.setLabel("alice-77");
    const { html: syncedHtml } = captureTree(WizardSteps, { wiz, walletId: "w1", inputs: waitingInputs(null), network: { kind: "testnet", dirName: "testnet", unitName: "tDASH" }, onCore: () => wiz.withoutPrivacy() });
    expect(syncedHtml).not.toContain('data-testid="registration-sync-wait"');
    expect(syncedHtml).not.toMatch(/data-testid="registration-next"[^>]*disabled=""/);
  });

  it("routes Continue from a mid-sync name step to the source step once sync finishes, keeping the typed name and preselecting nothing", () => {
    const { wiz, api } = makeWizard();
    wiz.begin({ kind: "core" }, "name", true);
    wiz.setLabel("alice-77");
    expect(wiz).toMatchObject({ step: "name", source: null, sourceDeferred: true, picked: false });

    // While syncing, Continue stays disabled and submitting does not leave the name step.
    const { tree: syncingTree, html: syncingHtml } = renderActiveStep(wiz, waitingInputs("waitingForSync"));
    expect(syncingHtml).toMatch(/data-testid="registration-next"[^>]*disabled=""/);
    (findByType(syncingTree, "form")!.props.onSubmit as (e: { preventDefault: () => void }) => void)({ preventDefault: () => {} });
    expect(wiz.step).toBe("name");

    // Sync finishes: Continue lands on the source step with the typed name kept and no source preselected.
    const { tree: syncedNameTree, html: syncedNameHtml } = renderActiveStep(wiz, waitingInputs(null));
    expect(syncedNameHtml).not.toMatch(/data-testid="registration-next"[^>]*disabled=""/);
    (findByType(syncedNameTree, "form")!.props.onSubmit as (e: { preventDefault: () => void }) => void)({ preventDefault: () => {} });
    expect(wiz).toMatchObject({ step: "source", label: "alice-77", source: null, sourceDeferred: true });

    // Source step offers the privacy tip and Back (returning to the name step with the label kept).
    const { tree: sourceTree, html: sourceHtml } = renderActiveStep(wiz, waitingInputs(null));
    expect(sourceHtml).toContain('data-testid="registration-pay-with"');
    expect(sourceHtml).toContain('data-testid="privacy-tip"');
    expect(sourceHtml).toContain('data-testid="privacy-without"');
    expect(sourceHtml).toContain('data-testid="privacy-shield-first"');
    expect(sourceHtml).toContain('data-testid="registration-back"');
    expect(sourceHtml).not.toContain('data-testid="registration-cancel"');

    const backFromSource = findByTestId(sourceTree, "registration-back");
    expect(backFromSource).not.toBeNull();
    (backFromSource!.props.onClick as () => void)();
    expect(wiz).toMatchObject({ step: "name", label: "alice-77", source: null, sourceDeferred: true });

    // Continue again -> source step -> Continue without privacy -> returns to name step with Back enabled and label kept.
    (findByType(renderActiveStep(wiz, waitingInputs(null)).tree, "form")!.props.onSubmit as (e: { preventDefault: () => void }) => void)({ preventDefault: () => {} });
    expect(wiz.step).toBe("source");
    const withoutPrivacy = findByTestId(renderActiveStep(wiz, waitingInputs(null)).tree, "privacy-without");
    expect(withoutPrivacy).not.toBeNull();
    (withoutPrivacy!.props.onClick as () => void)();
    expect(wiz).toMatchObject({ step: "name", label: "alice-77", source: "core", picked: true, sourceDeferred: false });

    // Name step now shows Back (not Cancel) to revisit the source step, and Continue now reaches Confirm.
    const { tree: pickedNameTree, html: pickedNameHtml } = renderActiveStep(wiz, waitingInputs(null));
    expect(pickedNameHtml).toContain('data-testid="registration-back"');
    expect(pickedNameHtml).not.toContain('data-testid="registration-cancel"');
    (findByTestId(pickedNameTree, "registration-back")!.props.onClick as () => void)();
    expect(wiz.step).toBe("source");
    wiz.pickSource();
    (findByType(renderActiveStep(wiz, waitingInputs(null)).tree, "form")!.props.onSubmit as (e: { preventDefault: () => void }) => void)({ preventDefault: () => {} });
    expect(wiz).toMatchObject({ step: "confirm", label: "alice-77", source: "core" });
    expect(api.startRegistration).not.toHaveBeenCalled();
  });

  it("blocks PrivacyStep form submission while waitingForSync is active", () => {
    mockState.readiness = {
      denomination: "3000000000",
      checks: [{ check: "balance", ready: true }],
      readyAt: null,
      poolNotes: 300,
      poolRequired: 250,
      change: "0",
    };
    const { wiz } = makeWizard();
    wiz.begin({ kind: "core" }, "source");
    wiz.setSource("core");
    const pickSpy = vi.spyOn(wiz, "pickSource");

    const { tree: sourceTree, html: sourceHtml } = renderActiveStep(wiz, waitingInputs("waitingForSync"));
    expect(sourceHtml).toContain('data-testid="registration-pay-with"');
    expect(sourceHtml).toMatch(/data-testid="registration-next"[^>]*disabled=""/);
    const form = findByType(sourceTree, "form");
    expect(form).not.toBeNull();
    (form!.props.onSubmit as (e: { preventDefault: () => void }) => void)({ preventDefault: () => {} });
    expect(pickSpy).not.toHaveBeenCalled();
    expect(wiz.step).toBe("source");
  });

  it("defensively disables Confirm & pay if waitingForSync is active on step 2", () => {
    const { wiz, api } = makeWizard();
    wiz.begin({ kind: "core" }, "name");
    wiz.setLabel("alice-77");
    wiz.next(false);
    expect(wiz.step).toBe("confirm");

    const html = renderToStaticMarkup(
      createElement(WizardSteps, { wiz, walletId: "w1", inputs: waitingInputs("waitingForSync"), network: { kind: "testnet", dirName: "testnet", unitName: "tDASH" }, onCore: () => undefined }),
    );
    expect(html).toContain('data-testid="registration-sync-wait"');
    expect(html).toMatch(/data-testid="registration-pay"[^>]*disabled=""/);
    expect(api.startRegistration).not.toHaveBeenCalled();
    expect(api.registerName).not.toHaveBeenCalled();
  });
});
