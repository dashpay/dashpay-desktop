import { describe, expect, it } from "vitest";
import { redact, supportReport, type SupportFacts } from "./supportReport";

// Fixture values shaped like the real things; none belongs to a wallet.
const SECRETS = {
  txid: "f".repeat(16) + "0123456789abcdef".repeat(3),
  coreAddress: "yQ9fixtureCoreAddressxxxxxxxxxxxxx",
  mainnetAddress: "XfixtureMainnetAddressxxxxxxxxxxxx",
  platformAddress: "tdash1kfxturepxatfrmaddrqqqqqqqqqqqqqqqqqqqqq",
  xpub: "tpubD6NzVbkrYhZ4fixtureExtendedPubxicKeyxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
  wif: "cFixtureWifPrivateKeyNotRea1xxxxxxxxxxxxxxxxxxxxxxxx",
  identity: "8fixtureXdentityYdBase58xxxxxxxxxxxxxxxxxxxx",
  username: "@fixture-alice",
  email: "fixture.user@example.invalid",
  ipv4: "192.0.2.17:19999",
  ipv6: "2001:db8:0:0:0:0:0:1",
  home: "/home/fixture-user/.local/share/dashpay",
  mac: "/Users/fixture-user/Library/Application Support/DashPay",
  win: "C:\\Users\\fixture-user\\AppData",
  link: "dash:yQ9fixtureCoreAddressxxxxxxxxxxxxx?amount=1.5",
  amount: "12.5 DASH",
  duffs: "150000 duffs",
};

describe("the support report", () => {
  it("redacts every kind of wallet data a line could carry", () => {
    for (const [what, value] of Object.entries(SECRETS)) {
      const out = redact(`before ${value} after`);
      expect(out, what).toContain("[redacted]");
      expect(out, what).not.toContain(value);
      expect(out, what).toMatch(/^before .*after$/);
    }
  });

  it("leaves versions, platforms, heights and counts readable", () => {
    for (const text of ["DashPay 1.0.0-rc.3", "/Dash Core:22.1.0/", "Linux x86_64", "tip 2190044", "8 peers", "headers 99%"]) {
      expect(redact(text)).toBe(text);
    }
  });

  const facts: SupportFacts = {
    kind: "issue",
    appVersion: "1.0.0",
    engineVersion: "0.9.1",
    network: "testnet",
    os: "linux",
    mobile: false,
    logAttached: false,
    layout: "regular",
    language: "en",
    userAgent: "/dash-spv:0.40.0/",
    sync: { running: true, activePhase: "headers", tipHeight: 1000, connectedPeers: 8, caughtUp: false, secondsSinceProgress: 90, phases: [{ phase: "headers", currentHeight: 500, targetHeight: 1000 }] } as unknown as SupportFacts["sync"],
  };

  it("lists the app's facts and nothing of a wallet", () => {
    expect(supportReport(facts)).toBe(
      [
        "Type: Problem",
        "App: DashPay 1.0.0",
        "Engine: 0.9.1",
        "Network: testnet",
        "Platform: linux, regular layout",
        "Language: en",
        "Node user agent: /dash-spv:0.40.0/",
        "Sync: syncing (headers 50%), 8 peers, tip 1000, no progress for 90 s",
        "Logs: app.log in the logs folder (Settings ▸ About ▸ Open logs folder).",
      ].join("\n"),
    );
  });

  it("redacts wallet data that reaches it through any field", () => {
    const leaky: SupportFacts = { ...facts, userAgent: `/x:${SECRETS.home}/ ${SECRETS.coreAddress}`, network: SECRETS.txid, os: `${SECRETS.username} ${SECRETS.email}` };
    const report = supportReport(leaky);
    for (const value of [SECRETS.home, SECRETS.coreAddress, SECRETS.txid, SECRETS.username, SECRETS.email]) expect(report).not.toContain(value);
  });

  it("says how far a look through past blocks is, and how long it has run", () => {
    const scan = { fromHeight: 2_167_092, height: 2_249_405, targetHeight: 2_593_147, blocksRead: 20_805, wentBack: false, runningSecs: 2_122 };
    const sync = { running: true, checking: null, activePhase: "filters", tipHeight: 2_593_147, connectedPeers: 8, caughtUp: false, secondsSinceProgress: 2, phases: [], scan } as SupportFacts["sync"];
    expect(supportReport({ ...facts, sync })).toContain("Sync: syncing (filters), scan 216… to 224… for 2122 s, 20805 blocks read, 8 peers, tip 2593147");
  });

  it("says that the stored data is checked before the sync runs, not that it stopped", () => {
    const sync = { ...facts.sync!, running: false, checking: { percent: 43 } };
    expect(supportReport({ ...facts, sync })).toContain("Sync: checking stored data,");
    expect(supportReport({ ...facts, sync: { ...sync, checking: null } })).toContain("Sync: stopped,");
  });

  it("says where the logs are, and whether a phone's goes along", () => {
    expect(supportReport(facts)).toContain("Logs: app.log in the logs folder");
    const phone = { ...facts, mobile: true, layout: "compact" as const };
    expect(supportReport({ ...phone, logAttached: true })).toContain("Logs: attached.");
    expect(supportReport(phone)).toContain("Logs: not attached.");
    expect(supportReport(phone)).not.toContain("app.log");
  });

  it("says when sync is not known", () => {
    expect(supportReport({ ...facts, sync: null, userAgent: null, kind: "feature", mobile: true, layout: "compact" })).toContain("Sync: unavailable");
  });
});
