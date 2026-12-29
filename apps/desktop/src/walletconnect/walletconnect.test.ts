import { clearMocks } from "@tauri-apps/api/mocks";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { WalletConnectProposal, WalletConnectVerifyStatus } from "../api/generated/types";
import { IpcBackend } from "../api/tauri";
import { DEFAULT_PREFS, ui } from "../app/ui";
import { installFixture, type FixtureHandle } from "../fixture";
import { FIXTURE_WALLET_ID } from "../fixture/scenarios";
import { savePrefs } from "../settings/prefs";
import {
  BIP122_TESTNET_CHAIN,
  DASHEVO_TESTNET_CHAIN,
  chainDisplayName,
  isPlausiblePairingUri,
  methodDisplayName,
  peerInitial,
  rejectIsPrimary,
  verifyStatusText,
  walletConnectPlatformSupported,
} from "./model";
import { ProposalSheet } from "./ProposalSheet";

const VALID_URI = `wc:${"ab".repeat(32)}@2?relay-protocol=irn&symKey=${"cd".repeat(32)}`;

describe("WalletConnect UI model", () => {
  it("validates WalletConnect v2 pairing URIs", () => {
    expect(isPlausiblePairingUri(VALID_URI)).toBe(true);
    expect(isPlausiblePairingUri("https://example.com")).toBe(false);
    expect(isPlausiblePairingUri(`wc:${"ab".repeat(32)}@1?relay-protocol=irn&symKey=${"cd".repeat(32)}`)).toBe(false);
    expect(isPlausiblePairingUri(`wc:${"ab".repeat(32)}@2?relay-protocol=waku&symKey=${"cd".repeat(32)}`)).toBe(false);
    expect(isPlausiblePairingUri(`wc:${"ab".repeat(32)}@2?relay-protocol=irn&symKey=nothex`)).toBe(false);
    expect(isPlausiblePairingUri("wc:short@2?relay-protocol=irn&symKey=aa")).toBe(false);
  });

  it("is unavailable on Windows", () => {
    expect(walletConnectPlatformSupported("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36")).toBe(false);
    expect(walletConnectPlatformSupported("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15")).toBe(true);
    expect(walletConnectPlatformSupported("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15")).toBe(true);
  });

  it("formats chain, method, verification status and peer initial", () => {
    expect(chainDisplayName(DASHEVO_TESTNET_CHAIN)).toBe("Dash Platform Testnet");
    expect(chainDisplayName(BIP122_TESTNET_CHAIN)).toBe("Dash Core Testnet (read-only)");
    expect(methodDisplayName("dashevo_getIdentities")).toContain("username");
    expect(methodDisplayName("dashevo_appConnect")).toContain("sign in with DashPay");
    expect(verifyStatusText("verified")).toBe("Verified domain");
    expect(verifyStatusText("unverified")).toBe("Domain not verified");
    expect(verifyStatusText("scam")).toBe("Flagged as suspicious");
    expect(peerInitial("Dash Dapp")).toBe("D");
    expect(peerInitial("  ")).toBe("?");
  });

  it("makes Reject primary and Approve destructive for scam and domainMismatch proposals", () => {
    expect(rejectIsPrimary("scam")).toBe(true);
    expect(rejectIsPrimary("domainMismatch")).toBe(true);
    expect(rejectIsPrimary("verified")).toBe(false);
    expect(rejectIsPrimary("unverified")).toBe(false);

    const renderFor = (verifyStatus: WalletConnectVerifyStatus) => {
      const proposal: WalletConnectProposal = {
        handle: "5001",
        id: "1001",
        pairingTopic: "ab".repeat(32),
        name: "Fixture Dapp",
        description: "Test proposal",
        url: "https://dapp.fixture.invalid",
        icon: null,
        verifyStatus,
        chains: [DASHEVO_TESTNET_CHAIN],
        methods: ["dashevo_getIdentities"],
        expiresAt: 1_800_000_000,
      };
      return renderToStaticMarkup(
        createElement(ProposalSheet, {
          proposal,
          busy: null,
          error: null,
          onApprove: () => {},
          onReject: () => {},
          onClose: () => {},
        }),
      );
    };

    const buttonTag = (html: string, testId: string) => {
      const match = html.match(new RegExp(`<button[^>]*data-testid="${testId}"[^>]*>`));
      expect(match, `button ${testId} missing`).not.toBeNull();
      return match![0];
    };

    for (const status of ["scam", "domainMismatch"] as const) {
      const html = renderFor(status);
      const reject = buttonTag(html, "wc-proposal-reject");
      const approve = buttonTag(html, "wc-proposal-approve");
      expect(reject, status).toContain("dash-button-filledBlue");
      expect(reject, status).toContain("data-autofocus");
      expect(approve, status).toContain("dash-button-plainRed");
      expect(approve, status).not.toContain("dash-button-filledBlue");
      expect(html.indexOf('data-testid="wc-proposal-approve"'), status).toBeLessThan(
        html.indexOf('data-testid="wc-proposal-reject"'),
      );
    }

    for (const status of ["verified", "unverified"] as const) {
      const html = renderFor(status);
      const reject = buttonTag(html, "wc-proposal-reject");
      const approve = buttonTag(html, "wc-proposal-approve");
      expect(reject, status).toContain("dash-button-tintedGray");
      expect(reject, status).not.toContain("data-autofocus");
      expect(approve, status).toContain("dash-button-filledBlue");
      expect(html.indexOf('data-testid="wc-proposal-reject"'), status).toBeLessThan(
        html.indexOf('data-testid="wc-proposal-approve"'),
      );
    }
  });
});

describe("WalletConnect fixture IPC lifecycle", () => {
  let fixture: FixtureHandle;
  let b: IpcBackend;

  beforeEach(() => {
    vi.stubGlobal("window", globalThis);
    fixture = installFixture({ scenario: "funded", network: "testnet" });
    b = new IpcBackend("fixture", () => fixture.now, fixture.locale);
    ui.set({ prefs: DEFAULT_PREFS, theme: null, discreet: false });
  });

  afterEach(() => {
    clearMocks();
    vi.unstubAllGlobals();
  });

  it("refuses commands while experimental flag is off or project id is missing", async () => {
    const statusOff = await b.walletconnectStatus();
    expect(statusOff).toEqual({
      enabled: false,
      configured: true,
      networkSupported: true,
      active: false,
      persistenceBlocked: false,
      saveFailed: false,
    });
    await expect(b.walletconnectPair(VALID_URI)).rejects.toMatchObject({ code: "invalid_argument" });

    await savePrefs(b, fixture.world.launch, { walletConnectNetworks: ["testnet"] });
    fixture.world.walletConnect = { configured: false };
    const unconfigured = await b.walletconnectStatus();
    expect(unconfigured.configured).toBe(false);
    expect(unconfigured.active).toBe(false);
    await expect(b.walletconnectPair(VALID_URI)).rejects.toMatchObject({
      code: "invalid_argument",
      message: "Fixture WalletConnect project ID is unset.",
    });
  });

  it("keeps WalletConnect off by default on mainnet and activates when enabled in Settings", async () => {
    clearMocks();
    fixture = installFixture({ scenario: "funded", network: "mainnet" });
    b = new IpcBackend("fixture", () => fixture.now, fixture.locale);
    const statusOff = await b.walletconnectStatus();
    expect(statusOff.networkSupported).toBe(true);
    expect(statusOff.enabled).toBe(false);
    expect(statusOff.active).toBe(false);
    await expect(b.walletconnectPair(VALID_URI)).rejects.toMatchObject({ code: "invalid_argument" });

    await savePrefs(b, fixture.world.launch, { walletConnectNetworks: ["mainnet"] });
    const statusOn = await b.walletconnectStatus();
    expect(statusOn.networkSupported).toBe(true);
    expect(statusOn.enabled).toBe(true);
    expect(statusOn.active).toBe(true);
    const pairing = await b.walletconnectPair(VALID_URI);
    expect(pairing.topic).toBe("ab".repeat(32));
    const proposals = await b.walletconnectProposals();
    expect(proposals).toHaveLength(1);
    expect(proposals[0].chains).toContain("dashevo:evo1");
  });

  it("pairs, reviews proposal, approves, lists session, and disconnects", async () => {
    await savePrefs(b, fixture.world.launch, { walletConnectNetworks: ["testnet"] });
    const pairing = await b.walletconnectPair(VALID_URI);
    expect(pairing.topic).toBe("ab".repeat(32));
    expect(pairing.relayProtocol).toBe("irn");

    const proposals = await b.walletconnectProposals();
    expect(proposals).toHaveLength(1);
    expect(proposals[0].chains).toContain(DASHEVO_TESTNET_CHAIN);
    expect(proposals[0].methods).toEqual(["dashevo_getIdentities", "dashevo_appConnect"]);

    const session = await b.walletconnectApproveProposal(proposals[0].handle, FIXTURE_WALLET_ID);
    expect(session.name).toBe("Fixture Dash Testnet Dapp");
    expect(await b.walletconnectProposals()).toHaveLength(0);
    expect(await b.walletconnectSessions()).toHaveLength(1);

    await b.walletconnectDisconnect(session.topic);
    expect(await b.walletconnectSessions()).toHaveLength(0);
  });

  it("rejects a proposal cleanly by its handle", async () => {
    await savePrefs(b, fixture.world.launch, { walletConnectNetworks: ["testnet"] });
    await b.walletconnectPair(VALID_URI);
    const [proposal] = await b.walletconnectProposals();
    await b.walletconnectRejectProposal(proposal.handle);
    expect(await b.walletconnectProposals()).toHaveLength(0);
    expect(await b.walletconnectSessions()).toHaveLength(0);
  });

  it("binds approval to the wallet-issued handle, not the dapp's proposal id", async () => {
    await savePrefs(b, fixture.world.launch, { walletConnectNetworks: ["testnet"] });
    fixture.world.walletConnect = {
      configured: true,
      proposals: [
        {
          handle: "9001",
          id: "77",
          pairingTopic: "aa".repeat(32),
          name: "Dapp A",
          description: "A",
          url: "https://a.example",
          icon: null,
          verifyStatus: "unverified",
          chains: [DASHEVO_TESTNET_CHAIN],
          methods: ["dashevo_getIdentities"],
          expiresAt: Math.floor(Date.now() / 1000) + 300,
        },
        {
          handle: "9002",
          id: "77",
          pairingTopic: "bb".repeat(32),
          name: "Dapp B",
          description: "B",
          url: "https://b.example",
          icon: null,
          verifyStatus: "unverified",
          chains: [DASHEVO_TESTNET_CHAIN],
          methods: ["dashevo_getIdentities"],
          expiresAt: Math.floor(Date.now() / 1000) + 300,
        },
      ],
    };
    const approved = await b.walletconnectApproveProposal("9001", FIXTURE_WALLET_ID);
    expect(approved.name).toBe("Dapp A");
    const remaining = await b.walletconnectProposals();
    expect(remaining).toHaveLength(1);
    expect(remaining[0].pairingTopic).toBe("bb".repeat(32));
    expect(remaining[0].name).toBe("Dapp B");
    await expect(b.walletconnectApproveProposal("9001", FIXTURE_WALLET_ID)).rejects.toMatchObject({
      code: "invalid_argument",
    });
  });

  it("surfaces persistenceBlocked and clears it via walletconnectResetSavedSessions", async () => {
    clearMocks();
    fixture = installFixture({
      scenario: "funded",
      network: "testnet",
      wcPersistenceBlocked: true,
    });
    b = new IpcBackend("fixture", () => fixture.now, fixture.locale);
    await savePrefs(b, fixture.world.launch, { walletConnectNetworks: ["testnet"] });

    expect((await b.walletconnectStatus()).persistenceBlocked).toBe(true);
    await b.walletconnectResetSavedSessions();
    expect((await b.walletconnectStatus()).persistenceBlocked).toBe(false);
  });

  it("surfaces saveFailed and clears it via walletconnectRetrySave", async () => {
    await savePrefs(b, fixture.world.launch, { walletConnectNetworks: ["testnet"] });
    fixture.world.walletConnect = { saveFailed: true };
    expect((await b.walletconnectStatus()).saveFailed).toBe(true);
    await b.walletconnectRetrySave();
    expect((await b.walletconnectStatus()).saveFailed).toBe(false);
  });
});
