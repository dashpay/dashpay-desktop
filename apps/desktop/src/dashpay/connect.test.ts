// "Sign in to an app": refusals said by code only (connect.failed's detail from a fixed list), the
// passphrase every time, and the flow over the fixture backend's IPC: the sheet, the primary key
// that stays, re-quotes, Deny, Approve to done, a send that failed and its retry, a request that
// changed on Platform.

import { QueryClient } from "@tanstack/react-query";
import { clearMocks } from "@tauri-apps/api/mocks";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { bridgeEvents } from "../api/events";
import type { AppError, ConnectFailureName, LockStatus } from "../api/generated/types";
import { IpcBackend } from "../api/tauri";
import { CONNECT_LINKS, type ConnectOutcome } from "../fixture/connect";
import { installFixture } from "../fixture/index";
import { FIXTURE_WALLET_ID } from "../fixture/scenarios";
import { t } from "../i18n";
import { ConnectSteps } from "../screens/dashpay/AppConnectSheet";
import { shortId } from "../contacts/model";
import { needsPassphrase } from "../tools/grant";
import {
  bindingText,
  cannotText,
  ConnectFlow,
  connectErrorText,
  creditsDash,
  criticalText,
  EXPIRY_PRESET_DAYS,
  expiryDays,
  expiryPresetLabel,
  expiryProblemText,
  FAILURE_KEYS,
  failureDetail,
  formatDateInput,
  formatExpiryDate,
  limitCredits,
  limitText,
  matchExpiryPreset,
  maxCustomExpiryDate,
  minCustomExpiryDate,
  parseCustomExpiryDate,
  quotedLimit,
  tokenAmountText,
  tokenCostText,
  appClaim,
  appName,
  validLimit,
} from "./connect";
import type { ConnectBinding } from "../api/generated/types";

const err = (code: AppError["code"], data: AppError["data"] = null, message = "a message the engine wrote"): AppError => ({ code, message, data });

describe("connect.failed's detail", () => {
  const NAMES: Record<ConnectFailureName, true> = {
    keyConflict: true,
    notConfirmed: true,
    noResponseKey: true,
    nothingToSend: true,
    scopeChanged: true,
    unverifiedKey: true,
    feeTooHigh: true,
    disconnectConflict: true,
    pendingFeeTooHigh: true,
    pendingWrite: true,
  };
  const generic = failureDetail(null);

  it("maps every failure name to its own text", () => {
    const texts = (Object.keys(NAMES) as ConnectFailureName[]).map((failure) => failureDetail({ kind: "connectFailure", failure }));
    for (const text of texts) expect(text).not.toBe(generic);
    expect(new Set(texts).size).toBe(texts.length);
  });

  it("falls back to a generic detail for anything else", () => {
    expect(generic).toBe("something went wrong on the way.");
    for (const data of [undefined, "keyConflict", { kind: "connectFailure", failure: "toString" }, { kind: "connectFailure" }, { kind: "credits", failure: "keyConflict" }])
      expect(failureDetail(data)).toBe(generic);
  });

  it("is said without the error's own text", () => {
    const text = connectErrorText(err("connect.failed", { kind: "connectFailure", failure: "notConfirmed" }), "testnet");
    expect(text).toBe("Sign-in didn't finish: The new keys weren't confirmed in time. If you try again, DashPay Desktop checks first.");
    expect(connectErrorText(err("connect.failed"), "testnet")).toBe("Sign-in didn't finish: something went wrong on the way.");
  });

  it("tells the user the keys were added when the app's request expired during the approval", () => {
    const text = connectErrorText(err("app.connect_expired_granted"), "testnet");
    expect(text).toContain("it may still have access");
    expect(text).toContain("Settings ▸ Advanced ▸ Connected apps");
  });

  it("directs the user to disconnect older keys before starting a new sign-in", () => {
    const error = err("connect.failed", { kind: "connectFailure", failure: "unverifiedKey" });
    expect(connectErrorText(error, "testnet")).toContain("Settings ▸ Advanced ▸ Connected apps, review and disconnect this app’s older keys. Then start sign-in again from the app.");
  });

  it("adds what is on the identity only where the engine proved it, never after notConfirmed", () => {
    const added = "The keys were added.";
    const suffix = (failure: string) => {
      const text = connectErrorText(err("connect.failed", { kind: "connectFailure", failure } as AppError["data"]), "testnet");
      return text.endsWith(added) ? "added" : null;
    };
    const pinned = {
      keyConflict: null,
      notConfirmed: null,
      noResponseKey: null,
      nothingToSend: null,
      scopeChanged: "added",
      unverifiedKey: null,
      feeTooHigh: null,
      disconnectConflict: null,
      pendingFeeTooHigh: null,
      pendingWrite: null,
      unknown: null,
    } as const;
    expect(FAILURE_KEYS).toEqual(pinned);
    for (const [failure, keys] of Object.entries(pinned)) expect([failure, suffix(failure)]).toEqual([failure, keys]);
    expect(connectErrorText(err("connect.failed", { kind: "connectFailure", failure: "scopeChanged" }), "testnet")).toBe(
      "Sign-in didn't finish: the app changed its contracts or keys on Dash Platform after your keys were added. The keys were added.",
    );
  });
});

describe("refusals", () => {
  it("say each code's own text, never the message", () => {
    expect(connectErrorText(err("connect.stale"), "testnet")).toBe("This sign-in request has expired. Ask the app for a new one.");
    expect(connectErrorText(err("connect.owner"), "testnet")).toBe("DashPay Desktop refused this request: the app asked for keys covering contracts it doesn't own.");
    expect(connectErrorText(err("connect.network", { kind: "connectNetwork", requested: "mainnet" }), "testnet")).toBe(
      "This request is for Mainnet, but this wallet uses Testnet.",
    );
    expect(connectErrorText(err("connect.network"), "testnet")).toBe("Couldn't check this request with Platform. Try again.");
    expect(connectErrorText(err("connect.credits", { kind: "credits", needed: "120000000", available: "4000000" }), "testnet")).toBe(
      "You need 116000 more in your DashPay balance. Top up, then try again.",
    );
    expect(connectErrorText(err("platform.unavailable"), "testnet")).toContain("Dash Platform isn't available right now");
    expect(connectErrorText(err("platform.restored"), "testnet")).toContain("Finish checking the restored wallet data");
    expect(connectErrorText(new Error("boom"), "testnet")).toBe("Couldn't check this request with Platform. Try again.");
  });
});

describe("the grant", () => {
  const lock: LockStatus = { state: "unlocked", encrypted: true, quickUnlockEnrolled: false, failedAttempts: 0, retryAfterSecs: null, walletsWithSecrets: [] };
  const purpose = { kind: "appConnect", maxCredits: "1", request: "00".repeat(20), plan: "00".repeat(32) } as const;

  it("asks for the passphrase even while the vault is unlocked and payments need none", () => {
    expect(needsPassphrase(purpose, lock, false)).toBe(true);
    expect(needsPassphrase({ kind: "signMessage" }, lock, false)).toBe(false);
    expect(needsPassphrase(purpose, { ...lock, encrypted: false, state: "unencrypted" }, false)).toBe(false);
  });
});

describe("helpers", () => {
  it("reads the limit in Dash and the end as whole days", () => {
    expect(["1", " 0.05 ", "0,00000001"].map(limitCredits)).toEqual([100_000_000_000n, 5_000_000_000n, 1_000n]);
    const max = "500000000000";
    expect(["", "0", "0.000000001", "1.123456789", "-3", "1e9", "abc"].map((l) => validLimit(l, max))).toEqual([false, false, false, false, false, false, false]);
    expect(limitCredits("1.123456789")).toBeNull();
    expect(limitText("5000000000")).toBe("0.05");
    expect(["5", "5.00000001", "6"].map((l) => validLimit(l, max))).toEqual([true, false, false]);
    expect(["2", "2.00000001"].map((l) => validLimit(l, "200000000000"))).toEqual([true, false]);
    expect(t("dashpay.connect.limitInvalid", { max: limitText(max) })).toBe("Enter an amount of Dash more than 0 and at most 5, like 0.5.");
    expect(expiryDays({ blockTimeMs: 0, terms: { fundingLimit: "1", expiresAtMs: 30 * 86_400_000 } })).toBe(30);
    expect(expiryDays({ blockTimeMs: 0, terms: { fundingLimit: "1", expiresAtMs: 1 } })).toBe(1);
  });

  it("shows the limit the quote writes, every digit kept", () => {
    expect([0n, 1n, 100_000_000_000n, 5_000_000_000n, 123_456_789_012n].map(creditsDash)).toEqual(["0", "0.00000000001", "1", "0.05", "1.23456789012"]);
    const quote = { grant: { kind: "appConnect", maxCredits: "1", request: "", plan: "" }, fee: "1", balance: "1", budgets: ["30000000000", "1000000000"], groups: "" } as const;
    expect(quotedLimit({ ...quote, budgets: [...quote.budgets] })).toBe("0.31");
  });

  it("warns under a critical key, and names tokens where it can reach them", () => {
    const group = { group: "g", owner: "o", admins: [], contracts: [], documentTypes: [], tokens: [] };
    const scopes: ConnectBinding["scope"][] = [
      { kind: "group", group },
      { kind: "contract", contract: "c", tokens: true },
      { kind: "contract", contract: "c", tokens: false },
      { kind: "documentType", contract: "c", documentType: "post" },
      { kind: "profile" },
    ];
    const line = (level: ConnectBinding["level"]) => scopes.map((scope) => criticalText({ level, scope }));
    const tokens =
      "This key can do anything these contracts allow, including sending the app's tokens you hold. The funding limit doesn't cap tokens.";
    const noTokens = "This key has critical access: within what it covers, it can do anything your identity can.";
    expect(line("critical")).toEqual([tokens, tokens, noTokens, noTokens, noTokens]);
    expect(line("high")).toEqual([null, null, null, null, null]);
  });

  it("shows no token-cost warning when the contract has none, names the token and max when known, and fails safe when unknown", () => {
    const group = { group: "g", owner: "o", admins: [], contracts: [], documentTypes: [], tokens: [] };
    const scopes: ConnectBinding["scope"][] = [
      { kind: "group", group },
      { kind: "contract", contract: "c", tokens: true },
      { kind: "contract", contract: "c", tokens: false },
      { kind: "documentType", contract: "c", documentType: "post" },
      { kind: "profile" },
    ];
    const line = (level: ConnectBinding["level"], tokenCost: ConnectBinding["tokenCost"]) =>
      scopes.map((scope) => tokenCostText({ index: 0, primary: true, level, scope, tokenCost }));
    const unknown = { text: "This key can also spend tokens you hold. The funding limit doesn't apply to tokens.", charges: [] };
    const known: ConnectBinding["tokenCost"] = { kind: "known", charges: [{ tokenName: "Yappr Points", maxAmount: "5000", decimals: 2 }], mutable: false };
    const knownMutable: ConnectBinding["tokenCost"] = { kind: "known", charges: [{ tokenName: "Yappr Points", maxAmount: "5000", decimals: 2 }], mutable: true };
    const multi: ConnectBinding["tokenCost"] = {
      kind: "known",
      charges: [
        { tokenName: "Yappr Points", maxAmount: "1250", decimals: 2 },
        { tokenName: "Badges", maxAmount: "3", decimals: 0 },
      ],
      mutable: false,
    };
    const intro = "This key can spend tokens. The funding limit doesn't apply to them. At most, per action:";
    const namedText = { text: intro, charges: ["50 “Yappr Points”"] };
    const mutableText = {
      text: "This key can spend tokens, and the contract can add more. The funding limit doesn't apply to them. At most now, per action:",
      charges: ["50 “Yappr Points”"],
    };
    const multiText = { text: intro, charges: ["12.5 “Yappr Points”", "3 “Badges”"] };

    // No token costs -> no warning anywhere.
    expect(line("high", { kind: "none" })).toEqual([null, null, null, null, null]);
    expect(line("critical", { kind: "none" })).toEqual([null, null, null, null, null]);

    // Unknown (fetch/parse failure, external unfetched token, mutable contract without costs, or group) -> fail safe.
    expect(line("high", { kind: "unknown" })).toEqual([unknown, unknown, unknown, unknown, null]);
    expect(line("critical", { kind: "unknown" })).toEqual([null, null, unknown, unknown, null]);

    // Known token cost -> names token and max per-action amount, unless profile or critical already warns about tokens.
    expect(line("high", known)).toEqual([namedText, namedText, namedText, namedText, null]);
    expect(line("critical", known)).toEqual([null, null, namedText, namedText, null]);
    expect(tokenCostText({ index: 0, primary: true, level: "high", scope: scopes[1], tokenCost: knownMutable })).toEqual(mutableText);
    expect(tokenCostText({ index: 0, primary: true, level: "high", scope: scopes[2], tokenCost: multi })).toEqual(multiText);

    // Token amount decimal formatting.
    expect([
      tokenAmountText("50", 0),
      tokenAmountText("5000", 2),
      tokenAmountText("1250", 2),
      tokenAmountText("5", 2),
      tokenAmountText("100000000", 8),
      tokenAmountText("25000000", 8),
    ]).toEqual(["50", "50", "12.5", "0.05", "1", "0.25"]);
  });

  it("names an app by what it calls itself, or by its ID where it gives no readable name", () => {
    const appId = "3xYmQ7bN2vKfWc5LrT8pHdZs6JgUa9EeRt4BnMkVwXyD";
    expect([appClaim("Zoé's 店"), appName({ label: "Zoé's 店", appId })]).toEqual(["“Zoé's 店” (name given by the app, not verified)", "Zoé's 店"]);
    expect([appClaim(""), appName({ label: "", appId })]).toEqual(["This app gives no readable name", `App ${shortId(appId)}`]);
  });

  it("pins the ruled group sentence, {admins, select}, as its two keys", () => {
    const group = { group: "g", owner: "o", admins: [] as string[], contracts: ["a", "b"], documentTypes: [], tokens: [] };
    const row = (admins: string[]) => bindingText({ scope: { kind: "group", group: { ...group, admins } } });
    expect(row([])).toBe("A key for the app's contracts (2). It also works for contracts the app adds later.");
    expect(row(["x"])).toBe("A key for the app's contracts (2). It also works for contracts the app or its admins add later.");
  });

  it("validates expiry presets and custom end dates against the 1-year maximum", () => {
    const day = 86_400_000;
    const blockTime = new Date(2026, 9, 6, 12, 0, 0).getTime();
    const maxExpires = blockTime + 365 * day;
    expect(EXPIRY_PRESET_DAYS).toEqual([1, 7, 30, 90, 365]);
    expect(EXPIRY_PRESET_DAYS.map(expiryPresetLabel)).toEqual(["1 day", "7 days", "30 days", "90 days", "1 year"]);
    expect(minCustomExpiryDate(blockTime)).toBe("2026-10-07");
    expect(maxCustomExpiryDate(maxExpires)).toBe("2027-10-06");
    expect(formatDateInput(blockTime)).toBe("2026-10-06");
    expect(matchExpiryPreset(blockTime + 7 * day, blockTime)).toBe(7);
    expect(matchExpiryPreset(blockTime + 30 * day - 5 * 60_000, blockTime)).toBe(30);
    expect(matchExpiryPreset(blockTime + 14 * day, blockTime)).toBeNull();

    // Past, today, invalid, and over-max dates are rejected.
    expect(parseCustomExpiryDate("", blockTime, maxExpires)).toEqual({ ok: false, reason: "invalid" });
    expect(parseCustomExpiryDate("2026-02-30", blockTime, maxExpires)).toEqual({ ok: false, reason: "invalid" });
    expect(parseCustomExpiryDate("not-a-date", blockTime, maxExpires)).toEqual({ ok: false, reason: "invalid" });
    expect(parseCustomExpiryDate("2026-10-05", blockTime, maxExpires)).toEqual({ ok: false, reason: "past" });
    expect(parseCustomExpiryDate("2026-10-06", blockTime, maxExpires)).toEqual({ ok: false, reason: "past" });
    expect(parseCustomExpiryDate("2027-10-07", blockTime, maxExpires)).toEqual({ ok: false, reason: "tooFar" });

    // Tomorrow, an intermediate date, and the exact 365th day are valid and within bounds.
    const tomorrow = parseCustomExpiryDate("2026-10-07", blockTime, maxExpires);
    expect(tomorrow.ok).toBe(true);
    if (tomorrow.ok) expect(formatDateInput(tomorrow.expiresAtMs)).toBe("2026-10-07");

    const maxDay = parseCustomExpiryDate("2027-10-06", blockTime, maxExpires);
    expect(maxDay).toEqual({ ok: true, expiresAtMs: maxExpires });

    expect(expiryProblemText("invalid", maxExpires, "en-US")).toBe("Enter a valid end date.");
    expect(expiryProblemText("past", maxExpires, "en-US")).toBe("Choose a date after today.");
    expect(expiryProblemText("tooFar", maxExpires, "en-US")).toBe(`Access can last at most 1 year (on or before ${formatExpiryDate(maxExpires, "en-US")}).`);
  });
});

describe("the flow over the fixture", () => {
  beforeEach(() => {
    vi.stubGlobal("window", globalThis);
    vi.stubGlobal("sessionStorage", { getItem: () => null, setItem: () => undefined, removeItem: () => undefined });
    vi.stubGlobal("location", { reload: () => undefined });
  });
  afterEach(() => {
    clearMocks();
    vi.unstubAllGlobals();
  });

  const settle = () => new Promise((r) => setTimeout(r, 0));

  async function open(outcome: ConnectOutcome, returnsTo: string | null = "yappr.example", lockGate = false) {
    const fixture = installFixture({ scenario: "dashpay-registered", lockGate });
    const linkId = CONNECT_LINKS[outcome];
    fixture.world.links.push({ kind: "appConnect", linkId, returnsTo });
    const backend = new IpcBackend("fixture");
    await backend.takeLinks(fixture.world.launch.network.dirName);
    const closed = vi.fn();
    const flow = new ConnectFlow(backend, FIXTURE_WALLET_ID, linkId, returnsTo, closed);
    await flow.load();
    await settle();
    return { fixture, flow, closed, backend, link: () => fixture.world.connect![linkId] };
  }

  async function approve(flow: ConnectFlow) {
    const done = flow.approve();
    await vi.waitFor(() => expect(flow.grants.pending).not.toBeNull());
    expect(await flow.grants.submit("demo")).toBe(true);
    await done;
  }

  it.each(["platform.context_unavailable", "platform.timeout", "platform.unavailable"] as const)("retries the first read after %s without answering the app", async (code) => {
    const { backend, link } = await open("ok");
    const flow = new ConnectFlow(backend, FIXTURE_WALLET_ID, CONNECT_LINKS.ok, "yappr.example", vi.fn());
    const read = vi.spyOn(backend, "appConnectSheet").mockRejectedValueOnce(err(code));
    flow.setNetworkReady(false);
    await flow.load();
    expect([flow.phase, flow.waitingForNetwork]).toEqual(["loading", true]);
    flow.setNetworkReady(true);
    await vi.waitFor(() => expect(flow.quote).not.toBeNull());
    expect([read.mock.calls.length, flow.phase, flow.error, flow.retryableLoad]).toEqual([2, "sheet", null, false]);
    expect(link()).toMatchObject({ started: false, answer: null });
  });

  it("offers a retry when the first Platform check fails after the network is ready", async () => {
    const { backend } = await open("ok");
    const flow = new ConnectFlow(backend, FIXTURE_WALLET_ID, CONNECT_LINKS.ok, "yappr.example", vi.fn());
    const read = vi.spyOn(backend, "appConnectSheet").mockRejectedValueOnce(err("platform.timeout"));
    await flow.load();
    expect([flow.phase, flow.retryableLoad, read.mock.calls.length]).toEqual(["refused", true, 1]);
    flow.retryLoad();
    await vi.waitFor(() => expect(flow.phase).toBe("sheet"));
    expect(read).toHaveBeenCalledTimes(2);
  });

  it("restarts a temporary read that began before the network became ready", async () => {
    const { backend } = await open("ok");
    const real = backend.appConnectSheet.bind(backend);
    let rejectFirst!: (e: unknown) => void;
    let releaseSecond!: () => void;
    const read = vi.spyOn(backend, "appConnectSheet")
      .mockImplementationOnce(() => new Promise((_, reject) => { rejectFirst = reject; }))
      .mockImplementationOnce(() => new Promise((resolve) => { releaseSecond = () => void real(FIXTURE_WALLET_ID, CONNECT_LINKS.ok).then(resolve); }));
    const flow = new ConnectFlow(backend, FIXTURE_WALLET_ID, CONNECT_LINKS.ok, "yappr.example", vi.fn());
    flow.setNetworkReady(false);
    void flow.load();
    flow.setNetworkReady(true);
    rejectFirst(err("platform.timeout"));
    await vi.waitFor(() => expect(read).toHaveBeenCalledTimes(2));
    releaseSecond();
    await vi.waitFor(() => expect(flow.phase).toBe("sheet"));
    expect(flow.retryableLoad).toBe(false);
  });

  it("does not reload a flow when readiness changes after the first read", async () => {
    const { flow, backend } = await open("ok");
    const read = vi.spyOn(backend, "appConnectSheet");
    for (const phase of ["sheet", "approving", "sending", "sendFailed", "done", "denied", "refused"] as const) {
      flow.phase = phase;
      flow.setNetworkReady(false);
      flow.setNetworkReady(true);
    }
    expect(read).not.toHaveBeenCalled();
  });

  it("waits on, and shows no error, if the network goes while the first read runs", async () => {
    const { backend } = await open("ok");
    const flow = new ConnectFlow(backend, FIXTURE_WALLET_ID, CONNECT_LINKS.ok, "yappr.example", vi.fn());
    vi.spyOn(backend, "appConnectSheet").mockRejectedValueOnce(err("platform.timeout"));
    const read = flow.load();
    flow.setNetworkReady(false);
    await read;
    expect([flow.phase, flow.waitingForNetwork, flow.error]).toEqual(["loading", true, null]);
    flow.setNetworkReady(true);
    await vi.waitFor(() => expect(flow.phase).toBe("sheet"));
  });

  it("stops the waiting retry when the sheet unmounts", async () => {
    const { backend } = await open("ok");
    const flow = new ConnectFlow(backend, FIXTURE_WALLET_ID, CONNECT_LINKS.ok, "yappr.example", vi.fn());
    vi.useFakeTimers();
    try {
      const read = vi.spyOn(backend, "appConnectSheet").mockRejectedValue(err("platform.timeout"));
      flow.setNetworkReady(false);
      await flow.load();
      expect(read).toHaveBeenCalledTimes(1);
      flow.stop();
      await vi.advanceTimersByTimeAsync(20_000);
      expect(read).toHaveBeenCalledTimes(1);
    } finally {
      vi.useRealTimers();
    }
  });

  it("reports an expired request if it expires while waiting for the network", async () => {
    const { backend } = await open("ok");
    vi.useFakeTimers();
    try {
      const flow = new ConnectFlow(backend, FIXTURE_WALLET_ID, CONNECT_LINKS.ok, "yappr.example", vi.fn());
      vi.spyOn(backend, "appConnectSheet").mockRejectedValueOnce(err("platform.timeout")).mockRejectedValueOnce(err("connect.stale"));
      flow.setNetworkReady(false);
      await flow.load();
      expect(flow.waitingForNetwork).toBe(true);
      await vi.advanceTimersByTimeAsync(10_000);
      expect([flow.phase, connectErrorText(flow.error, "testnet")]).toEqual(["refused", "This sign-in request has expired. Ask the app for a new one."]);
    } finally {
      vi.useRealTimers();
    }
  });

  it("shows the sheet; the primary key can't be left out; changes quote again", async () => {
    const { flow } = await open("ok");
    expect(flow.phase).toBe("sheet");
    expect(flow.sheet).toMatchObject({ label: "Yappr", encryption: true });
    const [primary, profile] = flow.sheet!.bindings;
    const fee = flow.quote!.fee;
    flow.toggle(primary);
    expect(flow.selected(primary)).toBe(true);
    flow.toggle(profile);
    expect(flow.selected(profile)).toBe(true);
    await settle();
    expect(flow.choice()!.selection).toEqual([0, 1, 2]);
    expect(BigInt(flow.quote!.fee)).toBeGreaterThan(BigInt(fee));
    flow.setLimit("0");
    await settle();
    expect([flow.choice(), flow.quote]).toEqual([null, null]);
  });

  it("signs in without the DashPay profile key unless the user turns it on", async () => {
    const { flow, link } = await open("ok");
    const profile = flow.sheet!.bindings.find((b) => b.scope.kind === "profile")!;
    expect(flow.selected(profile)).toBe(false);
    expect(flow.choice()!.selection).toEqual([0, 2]);
    await approve(flow);
    expect(flow.phase).toBe("done");
    expect(link().answer).toBe("ok");
  });

  it("keeps the profile key the user turned on when the sheet is read again", async () => {
    const { flow } = await open("ok");
    const profile = flow.sheet!.bindings[1];
    flow.toggle(profile);
    await flow.load();
    await settle();
    expect(flow.selected(profile)).toBe(true);
    flow.toggle(profile);
    await flow.load();
    expect(flow.selected(profile)).toBe(false);
  });

  it("says what the keys can't do by whether the app asks for the profile", () => {
    const group = { index: 0, primary: true, level: "high", scope: { kind: "contract", contract: "c", tokens: false }, tokenCost: { kind: "none" } } as ConnectBinding;
    const profile = { ...group, index: 1, primary: false, scope: { kind: "profile" } } as ConnectBinding;
    expect(cannotText({ bindings: [group] })).toContain("It can't spend Dash from this wallet");
    expect(cannotText({ bindings: [group, profile] })).toContain("It can't spend Dash that's already in this wallet");
  });

  it("Deny answers the request; Return goes back, then the sheet closes", async () => {
    const { flow, closed, link } = await open("ok");
    await flow.deny();
    expect(flow.phase).toBe("denied");
    expect(link().answer).toBe("declined");
    await flow.returnToApp();
    expect(link()).toMatchObject({ returned: true, dismissed: true });
    expect(closed).toHaveBeenCalledOnce();
  });

  it("a quote or a read of the request that answers after Deny leaves the decline and its Return", async () => {
    for (const late of ["quote", "sheet", "typing"] as const) {
      const { flow, backend, closed, link } = await open("ok");
      const real = backend.appConnectQuote;
      const realSheet = backend.appConnectSheet.bind(backend);
      let answer: (() => void) | undefined;
      const quote = vi.spyOn(backend, "appConnectQuote").mockImplementation((...args) => {
        const read = real(...args);
        return new Promise((resolve) => (answer = () => void read.then((q) => resolve({ ...q, groups: "c".repeat(64) }))));
      });
      const sheet = vi.spyOn(backend, "appConnectSheet");
      if (late === "quote") void flow.requote();
      if (late === "sheet") {
        sheet.mockImplementationOnce((...args) => {
          const read = realSheet(...args);
          return new Promise((resolve) => (answer = () => void read.then(resolve)));
        });
        void flow.load();
      }
      if (late === "typing") flow.setLimit("0.02");
      await flow.deny();
      expect([late, flow.phase]).toEqual([late, "denied"]);
      answer?.();
      await new Promise((r) => setTimeout(r, 450));
      await settle();
      expect([late, flow.phase, flow.quoting, flow.closed]).toEqual([late, "denied", false, false]);
      expect([late, sheet.mock.calls.length]).toEqual([late, late === "sheet" ? 1 : 0]);
      expect([late, quote.mock.calls.length]).toEqual([late, late === "quote" ? 1 : 0]);
      expect(link().answer).toBe("declined");
      await flow.returnToApp();
      expect(link()).toMatchObject({ returned: true, dismissed: true });
      expect(closed).toHaveBeenCalledOnce();
      clearMocks();
    }
  });

  it("Deny on a request with no return link closes straight away when no approval was attempted", async () => {
    const { flow, closed, link } = await open("ok", null);
    await flow.deny();
    expect(flow.attempted).toBeNull();
    expect(link().answer).toBe("declined");
    expect(flow.closed).toBe(true);
    expect(closed).toHaveBeenCalledOnce();
  });

  it("Deny on a request with no return link shows the denied state when an approval was attempted", async () => {
    const { flow, closed, link } = await open("notConfirmed", null);
    await approve(flow);
    expect(flow.attempted).not.toBeNull();
    await flow.deny();
    expect(flow.phase).toBe("denied");
    expect(flow.closed).toBe(false);
    expect(closed).not.toHaveBeenCalled();
    expect(link().answer).toBe("declined");
    flow.close();
    expect(closed).toHaveBeenCalledOnce();
  });

  it("Deny on a reopened sheet with no return link shows the denied state after an earlier approval", async () => {
    const { flow } = await open("notConfirmed", null);
    await approve(flow);
    const closed = vi.fn();
    const again = new ConnectFlow(new IpcBackend("fixture"), FIXTURE_WALLET_ID, flow.linkId, null, closed);
    await again.load();
    await again.deny();
    expect(again.phase).toBe("denied");
    expect(again.attempted).not.toBeNull();
    expect(again.closed).toBe(false);
    expect(closed).not.toHaveBeenCalled();
  });

  it("Approve asks for the passphrase every time, then signs in", async () => {
    const { fixture, flow, link } = await open("ok");
    await approve(flow);
    expect(flow.phase).toBe("done");
    expect(flow.done!.keysAdded).toEqual([5, 6]);
    expect(link().answer).toBe("ok");
    expect(fixture.world.grants.filter((g) => g.grant.purpose.kind === "appConnect").map((g) => g.used)).toEqual([true]);
  });

  it("a cancelled passphrase leaves the sheet as it was", async () => {
    const { flow, link } = await open("ok");
    const done = flow.approve();
    await vi.waitFor(() => expect(flow.grants.pending).not.toBeNull());
    flow.grants.cancel();
    await done;
    expect([flow.phase, flow.busy, link().started]).toEqual(["sheet", false, false]);
  });

  it("a send that failed can be retried", async () => {
    const { flow, link } = await open("sendFailed");
    await approve(flow);
    expect(flow.phase).toBe("sendFailed");
    expect(flow.closable).toBe(true);
    expect(t("dashpay.connect.sendFailed")).toBe(
      "The app may not have received the keys yet. Retry, or go back to the app and start again.",
    );
    expect(t("dashpay.connect.app.unverified")).toBe(
      "DashPay Desktop can't tell which app sent this. Approve only if you just started signing in on that app's own website.",
    );
    await flow.retrySend();
    expect(flow.phase).toBe("done");
    expect(link().answer).toBe("ok");
  });

  it("a request that changed on Platform is read again and says so", async () => {
    const { flow } = await open("planChanged");
    expect(flow.sheet!.bindings).toHaveLength(3);
    await approve(flow);
    await settle();
    expect(flow.phase).toBe("sheet");
    expect(flow.planChanged).toBe(true);
    expect(flow.sheet!.bindings).toHaveLength(2);
    await approve(flow);
    expect(flow.phase).toBe("done");
  });

  it("an approval whose fresh quote read anything other than the sheet showed reads the request again", async () => {
    const { flow, backend, link } = await open("ok");
    const shown = flow.quote!;
    const real = backend.appConnectQuote;
    const quote = vi.spyOn(backend, "appConnectQuote").mockImplementationOnce(async (...args) => {
      const fresh = await real(...args);
      return { ...fresh, grant: { ...fresh.grant, plan: "b".repeat(64) } } as typeof fresh;
    });
    await flow.approve();
    await settle();
    expect([flow.phase, flow.planChanged, flow.grants.pending, link().started]).toEqual(["sheet", true, null, false]);
    await vi.waitFor(() => expect(flow.quote).toEqual(shown));
    quote.mockRestore();
    await approve(flow);
    expect(flow.phase).toBe("done");
  });

  it("a quote that read the group facts the sheet shows is kept, with no second read", async () => {
    const { flow, backend } = await open("ok");
    const sheet = vi.spyOn(backend, "appConnectSheet");
    await flow.requote();
    expect([flow.quote?.groups, flow.planChanged, flow.phase]).toEqual([flow.sheet!.groups, false, "sheet"]);
    expect(sheet).not.toHaveBeenCalled();
  });

  it("a quote that read other group facts than the sheet shows reads the request again and says so", async () => {
    const { flow } = await open("groupChanged");
    await vi.waitFor(() => expect(flow.quote).not.toBeNull());
    expect(flow.planChanged).toBe(true);
    const group = flow.sheet!.bindings.find((b) => b.scope.kind === "group")!.scope;
    expect(group.kind === "group" && group.group.admins).toHaveLength(2);
    expect(flow.quote!.groups).toBe(flow.sheet!.groups);
    await approve(flow);
    expect(flow.phase).toBe("done");
  });

  it("group facts that disagree again after one read fail the quote, and Try again reads the request once more", async () => {
    const { flow, backend } = await open("ok");
    const real = backend.appConnectQuote;
    const quote = vi.spyOn(backend, "appConnectQuote").mockImplementation(async (...args) => ({ ...(await real(...args)), groups: "c".repeat(64) }));
    const sheet = vi.spyOn(backend, "appConnectSheet");
    await flow.requote();
    await vi.waitFor(() => expect(flow.quoteError).not.toBeNull());
    await settle();
    expect([sheet.mock.calls.length, flow.quote, flow.quoting, flow.phase, flow.planChanged]).toEqual([1, null, false, "sheet", true]);
    expect(connectErrorText(flow.quoteError, "testnet")).toBe("Couldn't check this request with Platform. Try again.");
    flow.retryQuote();
    await vi.waitFor(() => expect(sheet).toHaveBeenCalledTimes(2));
    await vi.waitFor(() => expect(flow.quoteError).not.toBeNull());
    await settle();
    expect([sheet.mock.calls.length, flow.quote]).toEqual([2, null]);
    quote.mockRestore();
    flow.retryQuote();
    await vi.waitFor(() => expect(flow.quote).not.toBeNull());
    expect([sheet.mock.calls.length, flow.quoteError, flow.quote!.groups]).toEqual([3, null, flow.sheet!.groups]);
    vi.spyOn(backend, "appConnectQuote").mockImplementationOnce(async (...args) => ({ ...(await real(...args)), groups: "c".repeat(64) }));
    await flow.requote();
    await vi.waitFor(() => expect(flow.quote).not.toBeNull());
    expect([sheet.mock.calls.length, flow.quoteError]).toEqual([4, null]);
    await approve(flow);
    expect(flow.phase).toBe("done");
  });

  it("a temporary Platform error on the sheet refresh after a group mismatch keeps Try again and recovers on the next read", async () => {
    const { flow, backend } = await open("ok");
    const realQuote = backend.appConnectQuote.bind(backend);
    const realSheet = backend.appConnectSheet.bind(backend);
    const quote = vi.spyOn(backend, "appConnectQuote").mockImplementation(async (...args) => ({ ...(await realQuote(...args)), groups: "c".repeat(64) }));
    const sheet = vi.spyOn(backend, "appConnectSheet");
    await flow.requote();
    await vi.waitFor(() => expect(flow.quoteError).not.toBeNull());
    await settle();
    expect([sheet.mock.calls.length, flow.phase, flow.quote, flow.planChanged]).toEqual([1, "sheet", null, true]);

    sheet.mockRejectedValueOnce(err("platform.unavailable")).mockRejectedValueOnce(err("platform.timeout")).mockImplementation(realSheet);

    flow.retryQuote();
    await vi.waitFor(() => expect(sheet).toHaveBeenCalledTimes(2));
    await vi.waitFor(() => expect(flow.phase).toBe("sheet"));
    await settle();
    expect([flow.phase, flow.quote, flow.quoting, flow.error]).toEqual(["sheet", null, false, null]);
    expect(connectErrorText(flow.quoteError, "testnet")).toContain("Dash Platform isn't available right now");

    flow.retryQuote();
    await vi.waitFor(() => expect(sheet).toHaveBeenCalledTimes(3));
    await vi.waitFor(() => expect(flow.phase).toBe("sheet"));
    await settle();
    expect([flow.phase, flow.quote, flow.quoting, flow.error]).toEqual(["sheet", null, false, null]);
    expect(connectErrorText(flow.quoteError, "testnet")).toBe("Couldn't check this request with Platform. Try again.");

    quote.mockRestore();
    flow.retryQuote();
    await vi.waitFor(() => expect(flow.quote).not.toBeNull());
    expect([sheet.mock.calls.length, flow.phase, flow.quoteError, flow.quote!.groups]).toEqual([4, "sheet", null, flow.sheet!.groups]);
    await approve(flow);
    expect(flow.phase).toBe("done");
  });

  it("a temporary Platform error on the automatic refresh after a first group mismatch keeps Try again and recovers", async () => {
    const { flow, backend } = await open("ok");
    const realQuote = backend.appConnectQuote.bind(backend);
    const realSheet = backend.appConnectSheet.bind(backend);
    vi.spyOn(backend, "appConnectQuote").mockImplementationOnce(async (...args) => ({ ...(await realQuote(...args)), groups: "c".repeat(64) }));
    const sheet = vi.spyOn(backend, "appConnectSheet").mockRejectedValueOnce(err("platform.timeout")).mockImplementation(realSheet);
    await flow.requote();
    await vi.waitFor(() => expect(flow.quoteError).not.toBeNull());
    await settle();
    expect([sheet.mock.calls.length, flow.phase, flow.quote, flow.planChanged]).toEqual([1, "sheet", null, true]);
    expect(connectErrorText(flow.quoteError, "testnet")).toBe("Couldn't check this request with Platform. Try again.");

    flow.retryQuote();
    await vi.waitFor(() => expect(flow.quote).not.toBeNull());
    expect([sheet.mock.calls.length, flow.phase, flow.quoteError]).toEqual([2, "sheet", null]);
  });

  it("a quote that fails for another reason after an automatic group refresh retries as a quote, not a sheet read", async () => {
    const { flow, backend } = await open("ok");
    const realQuote = backend.appConnectQuote.bind(backend);
    const sheet = vi.spyOn(backend, "appConnectSheet");
    const quote = vi
      .spyOn(backend, "appConnectQuote")
      .mockImplementationOnce(async (...args) => ({ ...(await realQuote(...args)), groups: "c".repeat(64) }))
      .mockRejectedValueOnce(err("platform.timeout"));
    await flow.requote();
    await vi.waitFor(() => expect(flow.quoteError).not.toBeNull());
    await settle();
    expect([sheet.mock.calls.length, quote.mock.calls.length, flow.phase, flow.quote]).toEqual([1, 2, "sheet", null]);

    flow.retryQuote();
    await vi.waitFor(() => expect(flow.quote).not.toBeNull());
    expect([sheet.mock.calls.length, quote.mock.calls.length, flow.quoteError]).toEqual([1, 3, null]);
  });

  it("a permanent refusal on the sheet refresh after a group mismatch still refuses the request", async () => {
    const { flow, backend } = await open("ok");
    const realQuote = backend.appConnectQuote.bind(backend);
    vi.spyOn(backend, "appConnectQuote").mockImplementation(async (...args) => ({ ...(await realQuote(...args)), groups: "c".repeat(64) }));
    const sheet = vi.spyOn(backend, "appConnectSheet");
    await flow.requote();
    await vi.waitFor(() => expect(flow.quoteError).not.toBeNull());
    await settle();

    sheet.mockRejectedValueOnce(err("connect.stale"));
    flow.retryQuote();
    await vi.waitFor(() => expect(flow.phase).toBe("refused"));
    expect(connectErrorText(flow.error, "testnet")).toBe("This sign-in request has expired. Ask the app for a new one.");
  });

  it("a temporary Platform error on the read an approval's group mismatch needs keeps the sheet, with Approve off until Try again reads it", async () => {
    const { flow, backend, link } = await open("ok");
    const realQuote = backend.appConnectQuote.bind(backend);
    const realSheet = backend.appConnectSheet.bind(backend);
    vi.spyOn(backend, "appConnectQuote").mockImplementationOnce(async (...args) => ({ ...(await realQuote(...args)), groups: "c".repeat(64) }));
    const sheet = vi.spyOn(backend, "appConnectSheet").mockRejectedValueOnce(err("platform.timeout")).mockImplementation(realSheet);
    const approved = vi.spyOn(backend, "appConnectApprove");
    await flow.approve();
    await vi.waitFor(() => expect(sheet).toHaveBeenCalledTimes(1));
    await settle();
    expect([flow.phase, flow.planChanged, flow.quote, flow.error, approved.mock.calls.length, link().started]).toEqual(["sheet", true, null, null, 0, false]);
    expect(flow.quoteError).toEqual(err("platform.timeout"));

    flow.retryQuote();
    await vi.waitFor(() => expect(flow.quote).not.toBeNull());
    expect([sheet.mock.calls.length, flow.phase, flow.quoteError]).toEqual([2, "sheet", null]);
    await approve(flow);
    expect(flow.phase).toBe("done");
  });

  it("an edit after a refresh that failed temporarily doesn't quote the stale sheet: only Try again's read turns Approve on", async () => {
    const { flow, backend, link } = await open("ok");
    const realSheet = backend.appConnectSheet.bind(backend);
    const quote = vi.spyOn(backend, "appConnectQuote").mockRejectedValueOnce(err("connect.plan_changed"));
    const sheet = vi.spyOn(backend, "appConnectSheet").mockRejectedValueOnce(err("platform.timeout")).mockImplementation(realSheet);
    const approved = vi.spyOn(backend, "appConnectApprove");
    await flow.approve();
    await vi.waitFor(() => expect(sheet).toHaveBeenCalledTimes(1));
    await settle();
    expect([flow.phase, flow.quote, flow.editable]).toEqual(["sheet", null, false]);

    flow.toggle(flow.sheet!.bindings[1]!);
    flow.setLimit("0.02");
    flow.setIdentity(flow.identity!);
    await settle();
    await settle();
    expect([quote.mock.calls.length, flow.quote, flow.quoting, flow.limit, flow.quoteError]).toEqual([1, null, false, "0.05", err("platform.timeout")]);

    await flow.approve();
    await settle();
    expect([sheet.mock.calls.length, approved.mock.calls.length, link().started]).toEqual([2, 0, false]);
    await vi.waitFor(() => expect(flow.quote).not.toBeNull());
    await approve(flow);
    expect([flow.phase, sheet.mock.calls.length]).toEqual(["done", 2]);
  });

  it("a quote still running when a refresh fails temporarily doesn't answer on the sheet it no longer matches", async () => {
    const { flow, backend } = await open("ok");
    const realQuote = backend.appConnectQuote.bind(backend);
    let sheetFails!: (e: unknown) => void;
    let quoteLands!: () => void;
    const quote = vi
      .spyOn(backend, "appConnectQuote")
      .mockImplementationOnce(async (...args) => ({ ...(await realQuote(...args)), groups: "c".repeat(64) }))
      .mockImplementationOnce(async (...args) => {
        const q = await realQuote(...args);
        await new Promise<void>((r) => (quoteLands = r));
        return q;
      });
    vi.spyOn(backend, "appConnectSheet").mockImplementationOnce(() => new Promise((_, reject) => (sheetFails = reject)));
    void flow.requote();
    await vi.waitFor(() => expect(flow.phase).toBe("loading"));
    void flow.requote();
    await vi.waitFor(() => expect(quote).toHaveBeenCalledTimes(2));
    sheetFails(err("platform.unavailable"));
    await vi.waitFor(() => expect(flow.phase).toBe("sheet"));
    quoteLands();
    await settle();
    await settle();
    expect([flow.quote, flow.quoting, flow.quoteError]).toEqual([null, false, err("platform.unavailable")]);
  });

  it("an approval whose fresh quote read other group facts than the sheet shows reads the request again", async () => {
    const { flow, backend, link } = await open("ok");
    const real = backend.appConnectQuote;
    vi.spyOn(backend, "appConnectQuote").mockImplementationOnce(async (...args) => ({ ...(await real(...args)), groups: "c".repeat(64) }));
    await flow.approve();
    await settle();
    expect([flow.phase, flow.planChanged, flow.grants.pending, link().started]).toEqual(["sheet", true, null, false]);
  });

  it("retries a transiently unavailable sheet after another group mismatch", async () => {
    const { flow, backend, link } = await open("ok");
    const realQuote = backend.appConnectQuote;
    const quote = vi.spyOn(backend, "appConnectQuote").mockImplementation(async (...args) => ({ ...(await realQuote(...args)), groups: "c".repeat(64) }));
    const sheet = vi.spyOn(backend, "appConnectSheet");
    await flow.requote();
    await vi.waitFor(() => expect(flow.quoteError).not.toBeNull());
    const unavailable = err("platform.unavailable");
    sheet.mockRejectedValueOnce(unavailable);
    flow.retryQuote();
    await vi.waitFor(() => expect(flow.quoteError).toBe(unavailable));
    expect([flow.phase, flow.quote, flow.quoting, link().started]).toEqual(["sheet", null, false, false]);
    quote.mockRestore();
    flow.retryQuote();
    await vi.waitFor(() => expect(flow.quote).not.toBeNull());
    expect(sheet).toHaveBeenCalledTimes(3);
    await approve(flow);
    expect(flow.phase).toBe("done");
  });

  it("retries the quote after one group refresh succeeded but quoting timed out", async () => {
    const { flow, backend } = await open("ok");
    const realQuote = backend.appConnectQuote;
    const timeout = err("platform.timeout");
    const quote = vi.spyOn(backend, "appConnectQuote")
      .mockImplementationOnce(async (...args) => ({ ...(await realQuote(...args)), groups: "c".repeat(64) }))
      .mockRejectedValueOnce(timeout);
    const sheet = vi.spyOn(backend, "appConnectSheet");
    await flow.requote();
    await vi.waitFor(() => expect(flow.quoteError).toBe(timeout));
    flow.retryQuote();
    await vi.waitFor(() => expect(flow.quote).not.toBeNull());
    expect(sheet).toHaveBeenCalledTimes(1);
    expect(quote).toHaveBeenCalledTimes(3);
  });

  it("keys not confirmed in time leave the request open, and approving again finishes it", async () => {
    const { flow } = await open("notConfirmed");
    const approved = flow.choice();
    await approve(flow);
    expect(flow.phase).toBe("sheet");
    expect(connectErrorText(flow.quoteError, "testnet")).toContain("DashPay Desktop checks first.");
    expect(flow.attempted).toEqual(approved);
    flow.setLimit("0.02");
    flow.toggle(flow.sheet!.bindings[1]!);
    expect([flow.limit, flow.choice()]).toEqual(["0.05", approved]);
    await approve(flow);
    expect(flow.phase).toBe("done");
  });

  it("a sheet opened again after an approval that didn't finish keeps that approval's choice", async () => {
    const { flow } = await open("notConfirmed");
    expect(flow.sheet!.earlierApproval).toBeNull();
    flow.setLimit("0.02");
    flow.toggle(flow.sheet!.bindings[1]!);
    await vi.waitFor(() => expect(flow.quote).not.toBeNull());
    const approved = flow.choice();
    await approve(flow);
    const again = new ConnectFlow(new IpcBackend("fixture"), FIXTURE_WALLET_ID, flow.linkId, flow.returnsTo, vi.fn());
    await again.load();
    expect([again.sheet!.earlierApproval, again.attempted, again.choice()]).toEqual([approved, approved, approved]);
    expect([again.editable, again.limit, again.selected(again.sheet!.bindings[1]!)]).toEqual([false, "0.02", true]);
    await again.deny();
    expect(again.phase).toBe("denied");
    expect(again.attempted).toEqual(approved);
  });

  it("a Deny after an approval that didn't finish doesn't say nothing was added", async () => {
    const { flow } = await open("notConfirmed");
    await approve(flow);
    await flow.deny();
    expect(flow.phase).toBe("denied");
    expect(flow.attempted).not.toBeNull();
    expect(t("dashpay.connect.deniedAfterApprove")).toBe(
      "You declined. Keys from your earlier approval may already be with the app.",
    );
    expect(t("dashpay.connect.denied")).toBe("You declined. Nothing was added.");
  });

  it("a refusal shows its code's text", async () => {
    const stale = (await open("stale")).flow;
    expect(stale.phase).toBe("refused");
    expect(stale.retryableLoad).toBe(false);
    expect(connectErrorText(stale.error, "testnet")).toBe("This sign-in request has expired. Ask the app for a new one.");
    const failed = (await open("failed")).flow;
    await approve(failed);
    expect([failed.phase, connectErrorText(failed.error, "testnet")]).toEqual(["refused", "Sign-in didn't finish: a key for this app is already on your identity, with different limits."]);
  });

  it("a locked sheet whose quote failed quotes the same choice again on Try again", async () => {
    const { flow, backend } = await open("quoteOffline");
    const earlier = flow.sheet!.earlierApproval!;
    expect([flow.editable, flow.choice(), flow.quote]).toEqual([false, earlier, null]);
    expect(connectErrorText(flow.quoteError, "testnet")).toContain("Dash Platform isn't available right now");
    const quote = vi.spyOn(backend, "appConnectQuote");
    await flow.requote();
    expect(quote).toHaveBeenCalledWith(FIXTURE_WALLET_ID, flow.linkId, earlier);
    expect([flow.quoteError, flow.quote?.grant.kind]).toEqual([null, "appConnect"]);
    await approve(flow);
    expect(flow.phase).toBe("done");
  });

  it("a credit shortfall keeps the sheet open, Approve off", async () => {
    const { flow } = await open("credits");
    expect([flow.phase, flow.quote]).toEqual(["sheet", null]);
    expect(connectErrorText(flow.quoteError, "testnet")).toMatch(/^You need \d+ more in your DashPay balance/);
    await flow.requote();
    expect([flow.phase, flow.quote, flow.quoting]).toEqual(["sheet", null, false]);
    expect(connectErrorText(flow.quoteError, "testnet")).toMatch(/^You need \d+ more in your DashPay balance/);
  });

  it("carries token-cost state on the sheet: none for ok, named for tokenCost, unknown for tokenCostUnknown", async () => {
    const none = (await open("ok")).flow;
    expect(tokenCostText(none.sheet!.bindings[0]!)).toBeNull();
    clearMocks();

    const named = (await open("tokenCost")).flow;
    expect(tokenCostText(named.sheet!.bindings[0]!)?.charges).toEqual(["50 “Yappr Points”"]);
    clearMocks();

    const unknown = (await open("tokenCostUnknown")).flow;
    expect(tokenCostText(unknown.sheet!.bindings[0]!)).toEqual({
      text: "This key can also spend tokens you hold. The funding limit doesn't apply to tokens.",
      charges: [],
    });
  });

  it("moves each progress step from pending to active to done as appConnectProgress events arrive", async () => {
    const { fixture, flow, backend } = await open("ok");
    const client = new QueryClient();
    const network = fixture.world.launch.network.dirName;
    const stopBridge = await bridgeEvents(backend, client, network);
    const request = flow.sheet!.request;
    const stepStates = () => {
      const html = renderToStaticMarkup(createElement(ConnectSteps, { steps: flow.steps }));
      const stateOf = (step: string) => html.match(new RegExp(`data-testid="connect-step-${step}"[^>]*data-state="([^"]+)"`))?.[1];
      return { keys: stateOf("keys"), confirm: stateOf("confirm"), send: stateOf("send"), html };
    };
    try {
      const release = fixture.hold("app_connect_approve");
      const done = flow.approve();
      await vi.waitFor(() => expect(flow.grants.pending).not.toBeNull());
      expect(await flow.grants.submit("demo")).toBe(true);
      await vi.waitFor(() => expect(flow.phase).toBe("approving"));

      expect(stepStates()).toMatchObject({ keys: "pending", confirm: "pending", send: "pending" });

      // Events for another wallet, another request, or another network are ignored.
      fixture.emit({ kind: "appConnectProgress", network, walletId: "other-wallet", request, step: "confirm", status: "active" });
      fixture.emit({ kind: "appConnectProgress", network, walletId: FIXTURE_WALLET_ID, request: "00".repeat(20), step: "confirm", status: "active" });
      fixture.emit({ kind: "appConnectProgress", network: "mainnet", walletId: FIXTURE_WALLET_ID, request, step: "confirm", status: "active" });
      await settle();
      expect(stepStates()).toMatchObject({ keys: "pending", confirm: "pending", send: "pending" });

      // Step 1: pending -> active -> done
      fixture.emit({ kind: "appConnectProgress", network, walletId: FIXTURE_WALLET_ID, request, step: "keys", status: "active" });
      await vi.waitFor(() => expect(flow.steps.keys).toBe("active"));
      expect(stepStates()).toMatchObject({ keys: "active", confirm: "pending", send: "pending" });
      expect(stepStates().html).toContain('data-step="keys"');

      fixture.emit({ kind: "appConnectProgress", network, walletId: FIXTURE_WALLET_ID, request, step: "keys", status: "done" });
      await vi.waitFor(() => expect(flow.steps.keys).toBe("done"));
      expect(stepStates()).toMatchObject({ keys: "done", confirm: "pending", send: "pending" });

      // Step 2: pending -> active -> done
      fixture.emit({ kind: "appConnectProgress", network, walletId: FIXTURE_WALLET_ID, request, step: "confirm", status: "active" });
      await vi.waitFor(() => expect(flow.steps.confirm).toBe("active"));
      expect(stepStates()).toMatchObject({ keys: "done", confirm: "active", send: "pending" });
      expect(stepStates().html).toContain('data-step="confirm"');

      // Regressing to an earlier step is ignored.
      fixture.emit({ kind: "appConnectProgress", network, walletId: FIXTURE_WALLET_ID, request, step: "keys", status: "active" });
      await settle();
      expect(stepStates()).toMatchObject({ keys: "done", confirm: "active", send: "pending" });

      fixture.emit({ kind: "appConnectProgress", network, walletId: FIXTURE_WALLET_ID, request, step: "confirm", status: "done" });
      await vi.waitFor(() => expect(flow.steps.confirm).toBe("done"));
      expect(stepStates()).toMatchObject({ keys: "done", confirm: "done", send: "pending" });

      // Step 3: pending -> active -> done
      fixture.emit({ kind: "appConnectProgress", network, walletId: FIXTURE_WALLET_ID, request, step: "send", status: "active" });
      await vi.waitFor(() => expect(flow.steps.send).toBe("active"));
      expect(stepStates()).toMatchObject({ keys: "done", confirm: "done", send: "active" });
      expect(stepStates().html).toContain('data-step="send"');

      fixture.emit({ kind: "appConnectProgress", network, walletId: FIXTURE_WALLET_ID, request, step: "send", status: "done" });
      await vi.waitFor(() => expect(flow.steps.send).toBe("done"));
      expect(stepStates()).toMatchObject({ keys: "done", confirm: "done", send: "done" });

      release();
      await done;
      expect(flow.phase).toBe("done");
    } finally {
      stopBridge();
    }
  });
  it("completes approval when final progress is withheld during lock", async () => {
    const { fixture, flow, backend } = await open("ok", "yappr.example", true);
    const progress = vi.fn();
    const stop = await backend.onEvent((event) => {
      if (event.kind === "appConnectProgress") progress(event);
    });
    try {
      const release = fixture.hold("app_connect_approve");
      const done = flow.approve();
      await vi.waitFor(() => expect(flow.grants.pending).not.toBeNull());
      expect(await flow.grants.submit("demo")).toBe(true);
      await vi.waitFor(() => expect(flow.phase).toBe("approving"));
      await backend.lock();
      release();
      await done;
      await backend.unlock("demo");
      expect(flow.phase).toBe("done");
      expect(flow.busy).toBe(false);
      expect(progress).not.toHaveBeenCalled();
    } finally {
      stop();
    }
  });

  it("defaults to the sheet's expiry preset, lets the user pick another preset or custom date, and grants the chosen expiry", async () => {
    const day = 86_400_000;
    const { flow, backend } = await open("ok");
    const blockTime = flow.sheet!.blockTimeMs;
    // Fixture request asks for 30 days.
    expect(flow.expiryMode).toBe(30);
    expect(flow.choice()!.terms.expiresAtMs).toBe(blockTime + 30 * day);

    // Pick 7 days preset -> requotes with 7-day expiry.
    flow.setExpiryPreset(7);
    await vi.waitFor(() => expect(flow.quote).not.toBeNull());
    expect(flow.expiryMode).toBe(7);
    expect(flow.choice()!.terms.expiresAtMs).toBe(blockTime + 7 * day);

    // Switch to custom date and enter invalid dates (past, over 1 year, empty) -> inline error, no quote.
    flow.selectCustomExpiry();
    await vi.waitFor(() => expect(flow.quote).not.toBeNull());
    expect(flow.expiryMode).toBe("custom");

    flow.setCustomExpiryDate("2026-10-05");
    expect(flow.expiryProblem("en-US")).toBe("Choose a date after today.");
    expect([flow.choice(), flow.quote]).toEqual([null, null]);

    flow.setCustomExpiryDate("2027-10-07");
    expect(flow.expiryProblem("en-US")).toContain("at most 1 year");
    expect([flow.choice(), flow.quote]).toEqual([null, null]);

    flow.setCustomExpiryDate("");
    expect(flow.expiryProblem("en-US")).toBe("Enter a valid end date.");
    expect([flow.choice(), flow.quote]).toEqual([null, null]);

    // Pick 7 days again and approve -> Connected Apps lists the 7-day expiry.
    flow.setExpiryPreset(7);
    await vi.waitFor(() => expect(flow.quote).not.toBeNull());
    expect(flow.expiryProblem("en-US")).toBeNull();
    await approve(flow);
    expect(flow.phase).toBe("done");
    const listed = await backend.appConnectList(FIXTURE_WALLET_ID, flow.done!.identity);
    expect(listed.apps[0]!.expiresAtMs).toBe(blockTime + 7 * day);
  });

  it("defaults to 90 days when the sheet returns the 90-day default and selects custom for a non-preset request", async () => {
    const day = 86_400_000;
    const { flow, backend } = await open("ok");
    const realSheet = backend.appConnectSheet.bind(backend);
    const base = flow.sheet!;
    vi.spyOn(backend, "appConnectSheet").mockResolvedValueOnce({
      ...base,
      terms: { ...base.terms, expiresAtMs: base.blockTimeMs + 90 * day },
    });
    const flow90 = new ConnectFlow(backend, FIXTURE_WALLET_ID, flow.linkId, flow.returnsTo, vi.fn());
    await flow90.load();
    expect(flow90.expiryMode).toBe(90);
    expect(flow90.expiresAtMs()).toBe(base.blockTimeMs + 90 * day);

    vi.spyOn(backend, "appConnectSheet").mockResolvedValueOnce({
      ...base,
      terms: { ...base.terms, expiresAtMs: base.blockTimeMs + 14 * day },
    });
    const flow14 = new ConnectFlow(backend, FIXTURE_WALLET_ID, flow.linkId, flow.returnsTo, vi.fn());
    await flow14.load();
    expect(flow14.expiryMode).toBe("custom");
    expect(flow14.expiresAtMs()).toBe(base.blockTimeMs + 14 * day);
    expect(flow14.expiryProblem("en-US")).toBeNull();
    vi.spyOn(backend, "appConnectSheet").mockImplementation(realSheet);
  });

  it("defaults to the sheet's expiry preset, lets the user pick another preset or custom date, and grants the chosen expiry", async () => {
    const day = 86_400_000;
    const { flow, backend } = await open("ok");
    const blockTime = flow.sheet!.blockTimeMs;
    // Fixture request asks for 30 days.
    expect(flow.expiryMode).toBe(30);
    expect(flow.choice()!.terms.expiresAtMs).toBe(blockTime + 30 * day);

    // Pick 7 days preset -> requotes with 7-day expiry.
    flow.setExpiryPreset(7);
    await vi.waitFor(() => expect(flow.quote).not.toBeNull());
    expect(flow.expiryMode).toBe(7);
    expect(flow.choice()!.terms.expiresAtMs).toBe(blockTime + 7 * day);

    // Switch to custom date and enter invalid dates (past, over 1 year, empty) -> inline error, no quote.
    flow.selectCustomExpiry();
    await vi.waitFor(() => expect(flow.quote).not.toBeNull());
    expect(flow.expiryMode).toBe("custom");

    flow.setCustomExpiryDate("2026-10-05");
    expect(flow.expiryProblem("en-US")).toBe("Choose a date after today.");
    expect([flow.choice(), flow.quote]).toEqual([null, null]);

    flow.setCustomExpiryDate("2027-10-07");
    expect(flow.expiryProblem("en-US")).toContain("at most 1 year");
    expect([flow.choice(), flow.quote]).toEqual([null, null]);

    flow.setCustomExpiryDate("");
    expect(flow.expiryProblem("en-US")).toBe("Enter a valid end date.");
    expect([flow.choice(), flow.quote]).toEqual([null, null]);

    // Pick 7 days again and approve -> Connected Apps lists the 7-day expiry.
    flow.setExpiryPreset(7);
    await vi.waitFor(() => expect(flow.quote).not.toBeNull());
    expect(flow.expiryProblem("en-US")).toBeNull();
    await approve(flow);
    expect(flow.phase).toBe("done");
    const listed = await backend.appConnectList(FIXTURE_WALLET_ID, flow.done!.identity);
    expect(listed.apps[0]!.expiresAtMs).toBe(blockTime + 7 * day);
  });

  it("defaults to 90 days when the sheet returns the 90-day default and selects custom for a non-preset request", async () => {
    const day = 86_400_000;
    const { flow, backend } = await open("ok");
    const realSheet = backend.appConnectSheet.bind(backend);
    const base = flow.sheet!;
    vi.spyOn(backend, "appConnectSheet").mockResolvedValueOnce({
      ...base,
      terms: { ...base.terms, expiresAtMs: base.blockTimeMs + 90 * day },
    });
    const flow90 = new ConnectFlow(backend, FIXTURE_WALLET_ID, flow.linkId, flow.returnsTo, vi.fn());
    await flow90.load();
    expect(flow90.expiryMode).toBe(90);
    expect(flow90.expiresAtMs()).toBe(base.blockTimeMs + 90 * day);

    vi.spyOn(backend, "appConnectSheet").mockResolvedValueOnce({
      ...base,
      terms: { ...base.terms, expiresAtMs: base.blockTimeMs + 14 * day },
    });
    const flow14 = new ConnectFlow(backend, FIXTURE_WALLET_ID, flow.linkId, flow.returnsTo, vi.fn());
    await flow14.load();
    expect(flow14.expiryMode).toBe("custom");
    expect(flow14.expiresAtMs()).toBe(base.blockTimeMs + 14 * day);
    expect(flow14.expiryProblem("en-US")).toBeNull();
    vi.spyOn(backend, "appConnectSheet").mockImplementation(realSheet);
  });
});

describe("a wallet without its keys", () => {
  it("is told what it needs, not to try again", () => {
    expect(connectErrorText({ code: "signer.no_secret", message: "", data: null }, "testnet")).toBe("Add this wallet's keys first.");
  });
});
