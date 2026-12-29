import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { clearMocks } from "@tauri-apps/api/mocks";
import { IpcBackend } from "../api/tauri";
import { DEFAULT_PREFS, ui } from "../app/ui";
import { installFixture } from "../fixture";
import { registrationSends } from "../masternodes/registration";
import { registrarUpdateSends } from "../masternodes/changeKeys";
import { sharedSendsOn, setupOff } from "../masternodes/shared";
import { liveSources } from "../screens/pay/fromBalance";
import {
  EXPERIMENTAL_FEATURES,
  experimentalOverride,
  featureDefault,
  isExperimentalEnabled,
  networkOverrideCount,
  withExperimentalOverride,
  withoutNetworkOverrides,
} from "./experimental";
import { savePrefs } from "./prefs";

const MAINNET = { kind: "mainnet" as const, dirName: "mainnet", unitName: "DASH" };
const TESTNET = { kind: "testnet" as const, dirName: "testnet", unitName: "tDASH" };
const REGTEST = { kind: "regtest" as const, dirName: "regtest", unitName: "tDASH" };
const DEVNET = { kind: "devnet" as const, dirName: "devnet-alpha", unitName: "tDASH" };

describe("experimental feature overrides", () => {
  beforeEach(() => {
    vi.stubGlobal("window", globalThis);
  });

  afterEach(() => {
    clearMocks();
    vi.unstubAllGlobals();
    ui.set({ prefs: DEFAULT_PREFS });
  });

  it("exposes network defaults matching engine and app policy", () => {
    expect(EXPERIMENTAL_FEATURES.map((f) => f.id)).toEqual([
      "protxSending",
      "sharedMasternodeSends",
      "coinjoinConversions",
      "platformAddressSends",
      "identityToPlatformAddresses",
      "platformRegistration",
      "shieldedRegistration",
      "platformContactPayment",
      "shieldedRemainderRecover",
      "shieldedSpends",
      "ctxRequestPay",
    ]);

    expect(featureDefault("protxSending", "mainnet")).toBe(false);
    expect(featureDefault("protxSending", "testnet")).toBe(true);
    expect(featureDefault("sharedMasternodeSends", "mainnet")).toBe(false);
    expect(featureDefault("sharedMasternodeSends", "testnet")).toBe(true);
    expect(featureDefault("coinjoinConversions", "mainnet")).toBe(false);
    expect(featureDefault("coinjoinConversions", "testnet")).toBe(true);
    expect(featureDefault("platformAddressSends", "mainnet")).toBe(true);
    expect(featureDefault("platformAddressSends", "testnet")).toBe(true);
    expect(featureDefault("identityToPlatformAddresses", "mainnet")).toBe(false);
    expect(featureDefault("identityToPlatformAddresses", "testnet")).toBe(true);
    expect(featureDefault("platformRegistration", "mainnet")).toBe(false);
    expect(featureDefault("platformRegistration", "testnet")).toBe(true);
    expect(featureDefault("shieldedRegistration", "mainnet")).toBe(true);
    expect(featureDefault("shieldedRegistration", "testnet")).toBe(true);
    expect(featureDefault("platformContactPayment", "mainnet")).toBe(false);
    expect(featureDefault("platformContactPayment", "testnet")).toBe(true);
    expect(featureDefault("shieldedRemainderRecover", "mainnet")).toBe(false);
    expect(featureDefault("shieldedRemainderRecover", "testnet")).toBe(true);
    expect(featureDefault("shieldedSpends", "mainnet")).toBe(true);
    expect(featureDefault("shieldedSpends", "testnet")).toBe(true);
    expect(featureDefault("shieldedSpends", "regtest")).toBe(false);
    expect(featureDefault("shieldedSpends", "devnet")).toBe(false);
    expect(featureDefault("ctxRequestPay", "mainnet")).toBe(true);
    expect(featureDefault("ctxRequestPay", "testnet")).toBe(true);
  });

  it("overrides features in both directions and clears back to default cleanly", () => {
    // Enable mainnet-off feature on mainnet.
    let map = withExperimentalOverride({}, MAINNET, "protxSending", true);
    expect(map).toEqual({ mainnet: { protxSending: true } });
    expect(isExperimentalEnabled({ experimentalOverrides: map }, MAINNET, "protxSending")).toBe(true);
    expect(isExperimentalEnabled({ experimentalOverrides: map }, TESTNET, "protxSending")).toBe(true);
    expect(networkOverrideCount({ experimentalOverrides: map }, MAINNET)).toBe(1);

    // Disable testnet-on feature on testnet without touching mainnet.
    map = withExperimentalOverride(map, TESTNET, "protxSending", false);
    expect(isExperimentalEnabled({ experimentalOverrides: map }, TESTNET, "protxSending")).toBe(false);
    expect(isExperimentalEnabled({ experimentalOverrides: map }, MAINNET, "protxSending")).toBe(true);

    // Enable regtest-off shieldedSpends on regtest, disable on mainnet.
    map = withExperimentalOverride(map, REGTEST, "shieldedSpends", true);
    map = withExperimentalOverride(map, MAINNET, "shieldedSpends", false);
    expect(isExperimentalEnabled({ experimentalOverrides: map }, REGTEST, "shieldedSpends")).toBe(true);
    expect(isExperimentalEnabled({ experimentalOverrides: map }, MAINNET, "shieldedSpends")).toBe(false);
    expect(isExperimentalEnabled({ experimentalOverrides: map }, DEVNET, "shieldedSpends")).toBe(false);

    // Setting back to default removes the override entry.
    map = withExperimentalOverride(map, MAINNET, "protxSending", false);
    expect(experimentalOverride({ experimentalOverrides: map }, "mainnet", "protxSending")).toBeUndefined();

    // Unknown/future keys and no-op entries matching defaults are not counted, and reset preserves unknown keys.
    const withUnknown = {
      mainnet: { ...map.mainnet, futureFeature: true, protxSending: false },
      testnet: map.testnet,
    };
    expect(networkOverrideCount({ experimentalOverrides: withUnknown }, MAINNET)).toBe(1);
    const cleared = withoutNetworkOverrides(withUnknown, "mainnet");
    expect(cleared).toEqual({
      mainnet: { futureFeature: true },
      testnet: map.testnet,
    });
    expect(networkOverrideCount({ experimentalOverrides: map }, MAINNET)).toBe(1);

    // Clearing one network leaves other networks intact.
    map = withoutNetworkOverrides(map, "mainnet");
    expect(networkOverrideCount({ experimentalOverrides: map }, MAINNET)).toBe(0);
    expect(networkOverrideCount({ experimentalOverrides: map }, TESTNET)).toBe(1);
    expect(networkOverrideCount({ experimentalOverrides: map }, REGTEST)).toBe(1);
  });

  it("drives masternode and contact-payment UI models from overrides", () => {
    expect(registrationSends(MAINNET, DEFAULT_PREFS)).toBe(false);
    expect(registrarUpdateSends(MAINNET, DEFAULT_PREFS)).toBe(false);
    expect(sharedSendsOn(MAINNET, DEFAULT_PREFS)).toBe(false);
    expect(setupOff(MAINNET, DEFAULT_PREFS)).not.toBeNull();
    expect(liveSources(MAINNET, DEFAULT_PREFS).has("platform")).toBe(false);

    const enabledOnMainnet = {
      experimentalOverrides: {
        mainnet: {
          protxSending: true,
          sharedMasternodeSends: true,
          platformContactPayment: true,
        },
      },
    };
    expect(registrationSends(MAINNET, enabledOnMainnet)).toBe(true);
    expect(registrarUpdateSends(MAINNET, enabledOnMainnet)).toBe(true);
    expect(sharedSendsOn(MAINNET, enabledOnMainnet)).toBe(true);
    expect(setupOff(MAINNET, enabledOnMainnet)).toBeNull();
    expect(liveSources(MAINNET, enabledOnMainnet).has("platform")).toBe(true);

    const disabledOnTestnet = {
      experimentalOverrides: {
        testnet: {
          protxSending: false,
          sharedMasternodeSends: false,
          platformContactPayment: false,
        },
      },
    };
    expect(registrationSends(TESTNET, disabledOnTestnet)).toBe(false);
    expect(registrarUpdateSends(TESTNET, disabledOnTestnet)).toBe(false);
    expect(sharedSendsOn(TESTNET, disabledOnTestnet)).toBe(false);
    expect(liveSources(TESTNET, disabledOnTestnet).has("platform")).toBe(false);
  });

  it("persists overrides through setUiSettings and drives fixture shielded & platform status", async () => {
    const fixture = installFixture({ scenario: "funded", network: "mainnet" });
    const b = new IpcBackend("fixture", () => fixture.now, fixture.locale);
    const walletId = fixture.world.wallets[0].summary.walletId;

    // Default on mainnet: shieldedSpends on, platformAddressSends on.
    expect((await b.shieldedStatus(walletId))?.spendsAvailable).toBe(true);
    expect((await b.platformAddresses(walletId))?.sendsOff).toBeNull();

    // Override both OFF on mainnet.
    await savePrefs(b, fixture.world.launch, {
      experimentalOverrides: {
        mainnet: {
          shieldedSpends: false,
          platformAddressSends: false,
        },
      },
    });
    expect((await b.shieldedStatus(walletId))?.spendsAvailable).toBe(false);
    expect((await b.platformAddresses(walletId))?.sendsOff).toBe("platform_address_sends");

    // Restore defaults.
    await savePrefs(b, fixture.world.launch, { experimentalOverrides: {} });
    expect((await b.shieldedStatus(walletId))?.spendsAvailable).toBe(true);
    expect((await b.platformAddresses(walletId))?.sendsOff).toBeNull();
  });
});
