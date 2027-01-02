import { clearMocks } from "@tauri-apps/api/mocks";
import { listen } from "@tauri-apps/api/event";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { isAppError } from "../api/backend";
import { pinCredential } from "../app/pin";
import { DEVICE_CREDENTIAL } from "../app/deviceUnlock";
import * as cmd from "../api/generated/commands";
import type { AppEvent } from "../api/generated/commands";
import type { HistoryRequest, RegistrationFunding, UserRelation, ChannelStateName } from "../api/generated/types";
import { IpcBackend } from "../api/tauri";
import { fixtureSentinels, IGNORED } from "../../scripts/fixture-sentinels.mjs";
import { ERROR_CLASSES } from "./errors";
import { IDENTITY } from "./dashpay";
import { fixtureOptionsFromUrl, FIXTURE_SENTINEL, installFixture, type FixtureOptions } from "./index";
import { FIXTURE_PASSPHRASE, FIXTURE_WALLET_ID, SCENARIO_NAMES } from "./scenarios";
import { FUNDRAISING_ADDRESS, FUNDRAISING_KEY } from "./shielded";

const ALL: HistoryRequest = { categories: [], text: null, sort: "newestFirst", cursor: null, limit: 500 };

function backend(opts: FixtureOptions) {
  const fixture = installFixture(opts);
  return { fixture, b: new IpcBackend("fixture", () => fixture.now, fixture.locale) };
}

beforeEach(() => vi.stubGlobal("window", globalThis));
afterEach(() => {
  clearMocks();
  vi.unstubAllGlobals();
});

describe("fixture backend", () => {
  it("reports Shielded spends available, as main's engine does, and refuses them, their quotes, new shields and the receive address before anything moves where they are off", async () => {
    const on = backend({ scenario: "funded" }).b;
    expect((await on.shieldedStatus(FIXTURE_WALLET_ID))?.spendsAvailable).toBe(true);
    const { b } = backend({ scenario: "shielded-spends-off" });
    const before = await b.shieldedStatus(FIXTURE_WALLET_ID);
    expect(before?.spendsAvailable).toBe(false);
    const history = await b.shieldedHistory(FIXTURE_WALLET_ID, 0, 50);
    for (const call of [
      () => b.shieldedSendQuote(FIXTURE_WALLET_ID, "tdash1zq0k8y", "10000000000"),
      () => b.unshieldQuote(FIXTURE_WALLET_ID, "10000000000", null),
      () => b.unshieldToPlatformQuote(FIXTURE_WALLET_ID, "10000000000", null),
      () => b.shieldedReceiveAddress(FIXTURE_WALLET_ID),
      () => b.shieldedFundraising(FIXTURE_WALLET_ID),
      () => b.shieldedNewAddress(FIXTURE_WALLET_ID),
      () => b.shieldedSend(FIXTURE_WALLET_ID, "tdash1zq0k8y", "10000000000", null, "g", false),
      () => b.unshieldToCore(FIXTURE_WALLET_ID, "10000000000", null, "g", false),
      () => b.unshieldToPlatform(FIXTURE_WALLET_ID, "10000000000", null, "g", false),
      () => b.shieldQuote(FIXTURE_WALLET_ID, { kind: "duffs", duffs: 1_000_000 }),
      () => b.shieldFromCore(FIXTURE_WALLET_ID, { kind: "duffs", duffs: 1_000_000 }, "g"),
      () => b.shieldMixedQuote(FIXTURE_WALLET_ID),
      () => b.shieldMixedCoins(FIXTURE_WALLET_ID, "g"),
    ]) {
      const e = await call().catch((x: unknown) => x);
      expect(isAppError(e) && e.code).toBe("platform.unavailable");
    }
    expect(await b.shieldedStatus(FIXTURE_WALLET_ID)).toEqual(before);
    expect(await b.shieldedHistory(FIXTURE_WALLET_ID, 0, 50)).toEqual(history);
  });

  // vite.config.ts fails a production build holding a module with this marker, wherever it
  // lives: a fixture module copied or renamed out of src/fixture/ keeps it. One whose marker
  // was also removed is found by its literals (scripts/check-bundle.mjs, sentinels.test.ts),
  // which are derived from the modules here. The exact list of files, of every type, makes
  // moving one out or adding one the sentinels do not read (Sol r3: a `.mts`) fail here, and
  // each module must give the check at least one sentinel of its own.
  it("every fixture module carries the production-build marker and has sentinels", { timeout: 120_000 }, async () => {
    const dir = fileURLToPath(new URL(".", import.meta.url));
    const files = (readdirSync(dir, { recursive: true }) as string[])
      .filter((f) => statSync(join(dir, f)).isFile())
      .map((f) => f.split(sep).join("/"))
      .filter((f) => !IGNORED.test(f));
    expect(files.sort()).toEqual([
      "accept.test.ts",
      "addContact.test.ts",
      "avatarFixtures.ts",
      "coinjoin.test.ts",
      "coinjoin.ts",
      "connect.ts",
      "contacts.test.ts",
      "dashpay.ts",
      "dex.ts",
      "errors.ts",
      "explore.ts",
      "fixture.test.ts",
      "giftCards.ts",
      "governance.test.ts",
      "governance.ts",
      "handlers.ts",
      "history.test.ts",
      "historyContacts.test.ts",
      "identities.test.ts",
      "identities.ts",
      "incoming.ts",
      "index.ts",
      "links.test.ts",
      "links.ts",
      "marketplace.test.ts",
      "marketplace.ts",
      "masternodes.test.ts",
      "masternodes.ts",
      "names.test.ts",
      "names.ts",
      "notes.test.ts",
      "notifications.test.ts",
      "pane.test.ts",
      "payContact.test.ts",
      "payFromBalance.test.ts",
      "paymentRequests.ts",
      "pending.test.ts",
      "pending.ts",
      "phone.ts",
      "profile.test.ts",
      "rates.test.ts",
      "rates.ts",
      "recovery.test.ts",
      "recovery.ts",
      "registration.test.ts",
      "registration.ts",
      "savedLinks.test.ts",
      "scan.ts",
      "scenarios.ts",
      "send.test.ts",
      "send.ts",
      "sendRoute.test.ts",
      "sendRoute.ts",
      "sentinels.test.ts",
      "settings.test.ts",
      "settings.ts",
      "shared.test.ts",
      "shared.ts",
      "sharedDetail.test.ts",
      "sharedMaintenance.test.ts",
      "shielded.ts",
      "shieldedMove.test.ts",
      "shieldedNotes.test.ts",
      "shieldedSeam.ts",
      "sign.ts",
      "takeover.ts",
      "tokens.test.ts",
      "tokens.ts",
      "tools.test.ts",
      "tools.ts",
      "topup.test.ts",
      "topup.ts",
      "transfer.ts",
      "trezor.test.ts",
      "trezor.ts",
      "unshieldToPlatform.test.ts",
      "updates.ts",
      "vault.ts",
      "vectors/accept.json",
      "vectors/governance.json",
      "vectors/history.json",
      "vectors/notifications.json",
      "wallet.ts",
      "walletconnect.ts",
    ]);
    // Only `*.test.ts` is a test (vite.config.ts `test.include`): a `*.test.mts` is a module.
    const modules = files.filter((f) => /\.[cm]?[jt]sx?$/.test(f) && !f.endsWith(".test.ts"));
    expect(modules).toEqual(["avatarFixtures.ts", "coinjoin.ts", "connect.ts", "dashpay.ts", "dex.ts", "errors.ts", "explore.ts", "giftCards.ts", "governance.ts", "handlers.ts", "identities.ts", "incoming.ts", "index.ts", "links.ts", "marketplace.ts", "masternodes.ts", "names.ts", "paymentRequests.ts", "pending.ts", "phone.ts", "rates.ts", "recovery.ts", "registration.ts", "scan.ts", "scenarios.ts", "send.ts", "sendRoute.ts", "settings.ts", "shared.ts", "shielded.ts", "shieldedSeam.ts", "sign.ts", "takeover.ts", "tokens.ts", "tools.ts", "topup.ts", "transfer.ts", "trezor.ts", "updates.ts", "vault.ts", "wallet.ts", "walletconnect.ts"]);
    const { bySource } = await fixtureSentinels(fileURLToPath(new URL("../..", import.meta.url)));
    for (const f of modules) {
      expect(readFileSync(join(dir, f), "utf8").startsWith("// dw-fixture-module"), f).toBe(true);
      expect(bySource.get(`src/fixture/${f}`)?.length ?? 0, f).toBeGreaterThan(0);
    }
    // Test data has no marker, so it is found by its sentinels alone (Sol r4: a `?raw` copy).
    for (const f of files.filter((f) => f.startsWith("vectors/"))) expect(bySource.get(`src/fixture/${f}`)?.length ?? 0, f).toBeGreaterThan(0);
    // The vectors are test data: no module imports them, so no fixture copy can carry them.
    for (const f of modules) expect(readFileSync(join(dir, f), "utf8"), f).not.toMatch(/(import|export|require)[^;]*vectors\//);
  });

  it("the pending receive's coin carries its row's address", async () => {
    const { b } = backend({ scenario: "funded" });
    const page = await b.historyPage(FIXTURE_WALLET_ID, ALL);
    const pending = page.rows.find((r) => r.amount === 20_000_000 && r.status.kind === "unconfirmed" && !r.status.instantLocked)!;
    const detail = await b.txDetail(FIXTURE_WALLET_ID, pending.txid);
    const coins = await cmd.utxos(FIXTURE_WALLET_ID, { includeLocked: true, fullyMixedOnly: false, minConfirmations: null });
    const coin = coins.find((c) => c.outpoint.txid === pending.txid && c.outpoint.vout === 0)!;
    expect(coin.address).toBe(detail.outputs[0].address);
    expect(coin.address).toBe(pending.address);
  });

  it("is deterministic and newest first", async () => {
    const a = await backend({ scenario: "funded" }).b.historyPage(FIXTURE_WALLET_ID, ALL);
    const b = await backend({ scenario: "funded" }).b.historyPage(FIXTURE_WALLET_ID, ALL);
    expect(a).toEqual(b);
    const times = a.rows.map((r) => r.timestamp ?? 0);
    expect([...times].sort((x, y) => y - x)).toEqual(times);
    expect(a.rows[0].amount).toBe(20_000_000);
  });

  it("pages with a cursor and filters by category", async () => {
    const { b } = backend({ scenario: "large" });
    const first = await b.historyPage(FIXTURE_WALLET_ID, { ...ALL, limit: 200 });
    expect(first.rows).toHaveLength(200);
    expect(first.totalMatching).toBe(10_003);
    const second = await b.historyPage(FIXTURE_WALLET_ID, { ...ALL, cursor: first.nextCursor, limit: 200 });
    expect(second.rows[0].txid).not.toBe(first.rows[0].txid);
    const sent = await b.historyPage(FIXTURE_WALLET_ID, { ...ALL, categories: ["sent"], limit: 50 });
    expect(sent.rows.every((r) => r.category === "sent")).toBe(true);
  });

  it("unlocks only with the fixture passphrase", async () => {
    const { b, fixture } = backend({ scenario: "locked" });
    expect((await b.lockStatus()).state).toBe("locked");
    await expect(b.unlock("nope")).rejects.toMatchObject({ code: "vault.wrong_passphrase", data: { kind: "wrongPassphrase", failedAttempts: 1 } });
    expect((await b.unlock(fixture.world.passphrase)).state).toBe("unlocked");
  });

  it("opens every scenario through the generated commands", { timeout: 30_000 }, async () => {
    for (const scenario of SCENARIO_NAMES) {
      const { b } = backend({ scenario });
      const launch = await b.launchInfo();
      expect(launch.engineVersion, scenario).toBe("fixture");
      // Prices are Mainnet's (MP-01): the fiat scenarios open it, as does a first run with no choice saved.
      const network = (scenario.startsWith("fiat") && !scenario.startsWith("fiat-testnet")) || scenario === "no-wallet-mainnet" || scenario.endsWith("-mainnet") ? "mainnet" : scenario === "network-pinned" ? "regtest" : "testnet";
      expect((await b.openNetwork()).network.dirName, scenario).toBe(network);
      const wallets = await b.listWallets();
      const count = scenario.startsWith("no-wallet") || scenario === "fiat-first-run" ? 0 : scenario.endsWith("two-wallets") ? 2 : scenario.startsWith("accounts") ? 4 : 1;
      expect(wallets.length, scenario).toBe(count);
      await b.syncStatus();
      clearMocks();
    }
  });

  it("covers every DashPay relation and channel state, in the right sections", async () => {
    backend({ scenario: "dashpay-registered" });
    const list = await cmd.dashpayContacts(FIXTURE_WALLET_ID, IDENTITY.alice, { sections: [], sort: "displayName", text: null });
    const contacts = list.sections.flatMap((s) => s.contacts.map((c) => ({ ...c, section: s.section })));
    const directory = await cmd.searchUsers(FIXTURE_WALLET_ID, "", 100);
    const relations = new Set<UserRelation>(directory.map((u) => u.relation));
    const channels = new Set<ChannelStateName>(contacts.map((c) => c.channel));
    // Records over the generated unions: a new relation or channel state fails to compile here.
    const allRelations: Record<UserRelation, true> = { contact: true, ignored: true, isSelf: true, pendingIncoming: true, pendingOutgoing: true, stranger: true };
    const allChannels: Record<ChannelStateName, true> = { broken: true, notEstablished: true, ready: true, setupPending: true };
    expect([...relations].sort()).toEqual(Object.keys(allRelations).sort());
    expect([...channels].sort()).toEqual(Object.keys(allChannels).sort());
    expect(contacts.filter((c) => c.section === "requests").every((c) => c.relation === "pendingIncoming")).toBe(true);
    expect(contacts.filter((c) => c.section === "pending").every((c) => c.relation === "pendingOutgoing")).toBe(true);
    expect(contacts.filter((c) => c.section === "hidden").map((c) => c.username).sort()).toEqual(["ivan", "judy"]);
    // The bell waits on the requests section (notifications.test.ts replays the engine's bell).
    const bell = await cmd.dashpayEvents(FIXTURE_WALLET_ID, IDENTITY.alice, null, 10);
    expect(bell.pending.map((c) => c.contact)).toEqual(contacts.filter((c) => c.section === "requests").map((c) => c.contact));
    expect((await cmd.dashpayStatus(FIXTURE_WALLET_ID)).kind).toBe("ready");
  });

  it("gives the fundraising address with the payments received, and the viewing key only for an unused revealSecret grant", async () => {
    const { b } = backend({ scenario: "funded" });
    expect(await b.shieldedFundraising(FIXTURE_WALLET_ID)).toEqual({ address: FUNDRAISING_ADDRESS, account: 0, diversifierIndex: 1, receivedNotes: 3 });
    const spend = await cmd.authorize({ kind: "platformOp", maxDuffs: 0, maxCredits: "1" }, FIXTURE_WALLET_ID, { kind: "passphrase", passphrase: FIXTURE_PASSPHRASE });
    const refused = await b.revealShieldedViewingKey(FIXTURE_WALLET_ID, spend.id).catch((x: unknown) => x);
    expect(isAppError(refused) && refused.code).toBe("platform.grant_invalid");
    const reveal = await cmd.authorize({ kind: "revealSecret" }, FIXTURE_WALLET_ID, { kind: "passphrase", passphrase: FIXTURE_PASSPHRASE });
    expect(await b.revealShieldedViewingKey(FIXTURE_WALLET_ID, reveal.id)).toEqual({ key: FUNDRAISING_KEY });
    const again = await b.revealShieldedViewingKey(FIXTURE_WALLET_ID, reveal.id).catch((x: unknown) => x);
    expect(isAppError(again) && again.code).toBe("platform.grant_invalid");
    clearMocks();
    const locked = backend({ scenario: "shielded-locked" }).b;
    const unbound = await locked.shieldedFundraising(FIXTURE_WALLET_ID).catch((x: unknown) => x);
    expect(isAppError(unbound) && unbound.code).toBe("shielded.not_synced");
    clearMocks();
    // Bound, no scan completed yet: the address, and no count rather than 0.
    const syncing = backend({ scenario: "shielded-syncing" }).b;
    expect(await syncing.shieldedFundraising(FIXTURE_WALLET_ID)).toEqual({ address: FUNDRAISING_ADDRESS, account: 0, diversifierIndex: 1, receivedNotes: null });
  });

  it("accepting a request moves it to contacts and signals the change", async () => {
    backend({ scenario: "dashpay-registered" });
    const seen: AppEvent[] = [];
    await listen<AppEvent>(cmd.ENGINE_EVENT, (e) => seen.push(e.payload));
    const grace = (await cmd.resolveUser(FIXTURE_WALLET_ID, "grace"))!;
    // The engine redeems an authorised platformOp grant (accept.test.ts replays its outcomes).
    const grant = await cmd.authorize({ kind: "platformOp", maxDuffs: 0, maxCredits: "150000000" }, FIXTURE_WALLET_ID, {
      kind: "passphrase",
      passphrase: FIXTURE_PASSPHRASE,
    });
    expect(await cmd.dashpayAcceptRequest(FIXTURE_WALLET_ID, IDENTITY.alice, grace.identity, grant.id)).toMatchObject({ kind: "established" });
    expect((await cmd.dashpayContact(FIXTURE_WALLET_ID, IDENTITY.alice, grace.identity))?.summary).toMatchObject({ relation: "contact", channel: "setupPending" });
    expect(seen).toContainEqual(expect.objectContaining({ kind: "platform", change: { domain: "contacts", identity: IDENTITY.alice } }));
  });

  it("has the DashPay states before registration", async () => {
    backend({ scenario: "dashpay-no-identity" });
    expect(await cmd.dashpayStatus(FIXTURE_WALLET_ID)).toEqual({ kind: "noIdentity", reason: null });
    expect(await cmd.identities(FIXTURE_WALLET_ID)).toEqual([]);
    clearMocks();
    backend({ scenario: "dashpay-registering" });
    expect(await cmd.dashpayStatus(FIXTURE_WALLET_ID)).toEqual({ kind: "registering", draft: "reg-1" });
    expect((await cmd.registrations(FIXTURE_WALLET_ID))[0]).toMatchObject({ phase: "fundingSent", waiting: "instantSend", fundsCommitted: true });
  });

  it("quotes a registration as the engine plans it (DP1-08 D6)", async () => {
    backend({ scenario: "dashpay-no-identity" });
    const quote = (label: string, funding: RegistrationFunding = { kind: "coreBalance" }) =>
      cmd.registrationQuote(FIXTURE_WALLET_ID, { label, temporaryLabel: null, funding, initialProfile: null });
    expect(await quote("dashpaydesktopquote2")).toMatchObject({ contested: false, lockDuffs: 3_000_000, totalDuffs: 3_041_200 });
    expect(await quote("alice")).toMatchObject({ contested: true, lockDuffs: 25_000_000 });
    await expect(quote("-alice")).rejects.toMatchObject({ code: "name.invalid" });
    // DP5-03: a claim's quote reads the stash; a link not in it has expired.
    await expect(quote("dashpaydesktopquote2", { kind: "invitation", linkId: "1".padStart(32, "0"), requestInviter: true })).rejects.toMatchObject({
      code: "invitation.expired",
    });
    // C-funding F5: from the Platform balance the identity receives the name's credits and the grant is the
    // funding and the create's fee bound; the start takes only those numbers, under a grant it can redeem.
    const fromPlatform = await quote("dashpaydesktopquote2", { kind: "platformAddresses", fundingCredits: "0", feeReserveCredits: "0" });
    expect(fromPlatform).toMatchObject({
      lockDuffs: 0,
      totalDuffs: 0,
      remainingCredits: "0",
      grant: { maxDuffs: 0, maxCredits: "2481500000" },
      platform: { fundingCredits: "2000000000", feeCredits: "41500000", feeReserveCredits: "481500000", debitCredits: "2481500000" },
    });
    expect((await quote("dashpaydesktopquote2")).platform).toBeNull();
    const { fundingCredits, feeReserveCredits } = fromPlatform.platform!;
    await expect(
      cmd.startRegistration(FIXTURE_WALLET_ID, { label: "dashpaydesktopquote2", temporaryLabel: null, funding: { kind: "platformAddresses", fundingCredits, feeReserveCredits }, initialProfile: null }, "g"),
    ).rejects.toMatchObject({ code: "platform.grant_invalid" });
    await expect(
      cmd.startRegistration(FIXTURE_WALLET_ID, { label: "dashpaydesktopquote2", temporaryLabel: null, funding: { kind: "platformAddresses", fundingCredits, feeReserveCredits: "1" }, initialProfile: null }, "g"),
    ).rejects.toMatchObject({ code: "registration.quote_changed" });
    // The label's rules come first, as the engine's: the quote and the start refuse it alike.
    const doubled = { kind: "platformAddresses", fundingCredits, feeReserveCredits } as const;
    await expect(quote("foo--bar", doubled)).rejects.toMatchObject({ code: "name.invalid" });
    await expect(
      cmd.startRegistration(FIXTURE_WALLET_ID, { label: "foo--bar", temporaryLabel: null, funding: doubled, initialProfile: null }, "g"),
    ).rejects.toMatchObject({ code: "name.invalid" });
    // A move that may still execute holds the addresses: refused, naming it.
    clearMocks();
    backend({ scenario: "platform-send-held" });
    await expect(quote("dashpaydesktopquote2", { kind: "platformAddresses", fundingCredits: "0", feeReserveCredits: "0" })).rejects.toMatchObject({
      code: "credits.move_pending",
      data: { kind: "artifact", artifact: "ps-held" },
    });
    // Mainnet: off (flag platform_registration).
    clearMocks();
    backend({ scenario: "dashpay-no-identity", network: "mainnet" });
    await expect(quote("dashpaydesktopquote2", { kind: "platformAddresses", fundingCredits: "0", feeReserveCredits: "0" })).rejects.toMatchObject({
      code: "platform.feature_off",
      data: { feature: "platform_registration" },
    });
    await expect(
      cmd.startRegistration(FIXTURE_WALLET_ID, { label: "dashpaydesktopquote2", temporaryLabel: null, funding: { kind: "platformAddresses", fundingCredits, feeReserveCredits }, initialProfile: null }, "g"),
    ).rejects.toMatchObject({ code: "platform.feature_off", data: { feature: "platform_registration" } });
    // From the Shielded balance: on for mainnet as elsewhere.
    const fromShielded = { kind: "shielded", denomination: "0" } as const;
    await expect(quote("dashpaydesktopquote2", fromShielded)).resolves.toMatchObject({ readiness: { checks: expect.any(Array) } });
    // Turned off in Settings (flag shielded_registration): refused before any read.
    clearMocks();
    backend({ scenario: "dashpay-no-identity", network: "mainnet" }).fixture.world.settings.ui.experimentalOverrides = { mainnet: { shieldedRegistration: false } };
    await expect(quote("dashpaydesktopquote2", fromShielded)).rejects.toMatchObject({ code: "platform.feature_off", data: { feature: "shielded_registration" } });
    await expect(
      cmd.startRegistration(FIXTURE_WALLET_ID, { label: "dashpaydesktopquote2", temporaryLabel: null, funding: fromShielded, initialProfile: null }, "g"),
    ).rejects.toMatchObject({ code: "platform.feature_off", data: { feature: "shielded_registration" } });
    // While this build cannot spend from Shielded: platform.unavailable, before the grant (m4 item 114).
    clearMocks();
    backend({ scenario: "shielded-spends-off" });
    await expect(quote("dashpaydesktopquote2", fromShielded)).rejects.toMatchObject({ code: "platform.unavailable" });
    await expect(
      cmd.startRegistration(FIXTURE_WALLET_ID, { label: "dashpaydesktopquote2", temporaryLabel: null, funding: fromShielded, initialProfile: null }, "g"),
    ).rejects.toMatchObject({ code: "platform.unavailable" });
  });

  it("opens a transaction on the window's network and refuses regtest and devnet", async () => {
    const txid = "ab".repeat(32);
    const { fixture } = backend({ scenario: "funded" });
    expect(await cmd.openTxInExplorer(txid)).toBeNull();
    expect(fixture.calls).toContain("open_tx_in_explorer");
    expect(fixture.world.explorerOpened).toEqual([txid]);
    clearMocks();
    backend({ scenario: "funded", network: "regtest" });
    await expect(cmd.openTxInExplorer(txid)).rejects.toMatchObject({ code: "invalid_argument" });
    clearMocks();
    backend({ scenario: "funded", network: "devnet" });
    await expect(cmd.openTxInExplorer(txid)).rejects.toMatchObject({ code: "invalid_argument" });
    clearMocks();
    backend({ scenario: "funded" });
    await expect(cmd.openTxInExplorer("abc")).rejects.toMatchObject({ code: "invalid_argument" });
  });

  it("answers protocol compatibility states and counts open_releases_page", async () => {
    const unknown = backend({ scenario: "protocol-unknown" });
    expect(await unknown.b.protocolCompatibility()).toEqual({ networkVersion: null, supportedVersion: 15 });
    clearMocks();
    const equal = backend({ scenario: "protocol-equal" });
    expect(await equal.b.protocolCompatibility()).toEqual({ networkVersion: 15, supportedVersion: 15 });
    clearMocks();
    const upgraded = backend({ scenario: "protocol-upgraded" });
    expect(await upgraded.b.protocolCompatibility()).toEqual({ networkVersion: 16, supportedVersion: 15 });
    expect(await upgraded.b.openReleasesPage()).toBeNull();
    expect(upgraded.fixture.world.releasesOpened).toBe(1);
  });

  it("rejects a command it does not implement with a typed AppError", async () => {
    backend({ scenario: "funded" });
    const e = await cmd.coinjoinSalt(FIXTURE_WALLET_ID).catch((x: unknown) => x);
    expect(isAppError(e)).toBe(true);
    expect(e).toMatchObject({ code: "platform.not_implemented", data: { kind: "call", call: "coinjoin_salt" } });
  });

  it("injects a sample of every ErrorData class", async () => {
    for (const cls of ERROR_CLASSES) {
      const { b } = backend({ scenario: "funded", failures: { list_wallets: cls } });
      const e = await b.listWallets().catch((x: unknown) => x);
      expect(isAppError(e), cls).toBe(true);
      expect((e as cmd.AppError).data?.kind ?? "none").toBe(cls);
      // Only the failing command fails.
      expect((await b.lockStatus()).state).toBe("unlocked");
      clearMocks();
    }
  });

  it("emits the engine's events when the vault locks", async () => {
    const { b } = backend({ scenario: "funded" });
    const seen: AppEvent["kind"][] = [];
    const stop = await b.onEvent((e) => seen.push(e.kind));
    const outcome = await b.lock();
    expect(outcome.status.state).toBe("locked");
    expect(seen).toEqual(["vaultLockState", "lockProgress"]);
    expect(await b.lastLockReport()).toEqual(outcome);
    stop();
  });

  it("selects scenarios, failures and delays from the URL", () => {
    expect(fixtureOptionsFromUrl("")).toMatchObject({ scenario: "funded", theme: null, failures: {} });
    expect(fixtureOptionsFromUrl("?scenario=locked&theme=dark")).toMatchObject({ scenario: "locked", theme: "dark" });
    expect(fixtureOptionsFromUrl("?scenario=error-duffs").failures).toEqual({ list_wallets: "duffs" });
    expect(fixtureOptionsFromUrl("?fail=balance:rpc&fail=sync_status:none&delay=50")).toMatchObject({
      failures: { balance: "rpc", sync_status: "none" },
      delayMs: 50,
    });
    expect(() => fixtureOptionsFromUrl("?scenario=nope")).toThrow("unknown fixture scenario");
    expect(() => fixtureOptionsFromUrl("?scenario=error-nope")).toThrow("unknown error class");
    expect(() => fixtureOptionsFromUrl("?fail=balance")).toThrow("expected <command>:<error class>");
    expect(fixtureOptionsFromUrl("?openRestore=notStarted:fileVanished&restoreAvailable=no&restored=yes")).toMatchObject({ openRestore: "notStarted:fileVanished", restoreAvailable: false, restored: true });
    expect(fixtureOptionsFromUrl("?openRefused=refusedRestore&restoreAvailable=yes")).toMatchObject({ openRefused: "refusedRestore", restoreAvailable: true, restored: undefined });
    expect(() => fixtureOptionsFromUrl("?openRestore=refused:diskFull")).toThrow("unknown openRestore=refused:diskFull");
    expect(fixtureOptionsFromUrl("?notPrivate=otherOwner")).toMatchObject({ notPrivate: "otherOwner" });
    expect(() => fixtureOptionsFromUrl("?notPrivate=worldWritable")).toThrow("unknown notPrivate=worldWritable");
  });

  it("a phone without secure hardware (`pin=noHardware`) says why before a PIN is asked, and refuses a PIN or the device lock", async () => {
    const opts = fixtureOptionsFromUrl("?scenario=no-wallet&device=android&phoneLock=biometric&pin=noHardware");
    expect(opts.phone).toMatchObject({ noHardware: true });
    expect(opts.pinUnsupported).toBeUndefined();
    const { b, fixture } = backend(opts);
    // A status says nothing of a new PIN until the probe, asked by a screen about to offer one, has answered.
    expect(await b.deviceUnlockStatus()).toMatchObject({ available: false, reason: "noHardware", pinUnknown: true });
    expect(await b.deviceUnlockStatus()).not.toHaveProperty("pinReason");
    expect(fixture.world.phone?.probeCalls).toBe(0);
    expect(await b.deviceUnlockPinProbe!()).toEqual({ pinReason: "noHardware", pinUnknown: false });
    expect(await b.deviceUnlockStatus()).toMatchObject({ available: false, reason: "noHardware", pinReason: "noHardware", pinUnknown: false });
    await expect(b.createVault(pinCredential("123456"))).rejects.toMatchObject({ code: "app.pin_unavailable" });
    // As dw-app maps the store's `unavailable: noHardware`.
    await expect(b.createVault(DEVICE_CREDENTIAL)).rejects.toMatchObject({ code: "app.device_unlock_unsupported" });
    expect((await b.lockStatus()).state).toBe("noVault");
    const able = backend(fixtureOptionsFromUrl("?scenario=no-wallet&device=android")).b;
    expect(await able.deviceUnlockStatus()).not.toHaveProperty("pinReason");
    expect(await able.deviceUnlockPinProbe!()).toEqual({ pinUnknown: false });
  });

  it("holds every call for a startup hold= option until release() is called", async () => {
    const { b, fixture } = backend({ scenario: "funded", holds: ["shielded_status"] });
    let firstDone = false;
    let secondDone = false;
    const p1 = b.shieldedStatus(FIXTURE_WALLET_ID).then((v) => {
      firstDone = true;
      return v;
    });
    const p2 = b.shieldedStatus(FIXTURE_WALLET_ID).then((v) => {
      secondDone = true;
      return v;
    });
    await new Promise((r) => setTimeout(r, 20));
    expect(firstDone).toBe(false);
    expect(secondDone).toBe(false);
    fixture.release("shielded_status");
    const [r1, r2] = await Promise.all([p1, p2]);
    expect(r1?.balance).toBe("125000000000");
    expect(r2?.balance).toBe("125000000000");
    // Calls after release() answer immediately without waiting.
    const r3 = await b.shieldedStatus(FIXTURE_WALLET_ID);
    expect(r3?.balance).toBe("125000000000");
  });

  it("carries the sentinel the production bundle check looks for", () => {
    expect(installFixture({ scenario: "funded" }).sentinel).toBe(FIXTURE_SENTINEL);
  });
});
