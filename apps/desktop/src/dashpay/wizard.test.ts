// The registration wizard's flow (DP1-09), by parity ID: IOS-067 (Confirm & pay under the quote's
// grant), IOS-068 (Continue, Choose another username, Finish transfers) and the design's D6–D8,
// D10, D12.

import { afterEach, describe, expect, it, vi } from "vitest";
import { hasCode } from "../api/backend";
import { t } from "../i18n";
import type { RegistrationQuote, RegistrationRequest, RegistrationStatus, ShieldedSpendOutcome } from "../api/generated/types";
import { appError, WALLET_A } from "../onboarding/testWorld";
import { fakeVault } from "../tools/testApi";
import { noteShieldedRegistrations, resetShielded, shieldedEstimate, shieldedFor } from "../shielded/flow";
import { nextMillisecond } from "../shielded/testClock";
import { CLAIM_COPY, CLAIM_KEPT, claimErrorText } from "./claim";
import type { PaySource } from "./payWith";
import { startErrorText } from "./registration";
import { QUOTE_LABEL } from "./status";
import { coreRequest, invitationRequest, platformRequest, RegistrationWizard, resetWizards, shieldedRequest, wizardFor } from "./wizard";

// A Shielded start leaves its registration counted until a read of its row: each test starts clean.
afterEach(() => resetShielded());

const quote = (label: string): RegistrationQuote => ({
  contested: label.length < 6,
  lockDuffs: 3_000_000,
  feeDuffs: 2_260,
  totalDuffs: 3_002_260,
  remainingCredits: "1000000000",
  writesCredits: "1000000000",
  availableDuffs: 10e8,
  tooManyCoins: false,
  grant: { maxDuffs: 3_002_261, maxCredits: "2000000000" },
  readiness: null,
  platform: null,
});

/** A quote from the Platform balance: no duffs; the grant covers the debit and the name. */
const shieldedQuote: RegistrationQuote = {
  ...quote("alice-77"),
  lockDuffs: 0,
  feeDuffs: 0,
  totalDuffs: 0,
  availableDuffs: 0,
  tooManyCoins: false,
  grant: { maxDuffs: 0, maxCredits: "5000000000" },
  readiness: { denomination: "3000000000", checks: [], readyAt: null, poolNotes: null, poolRequired: 250, change: "0" },
};

const platformQuote: RegistrationQuote = {
  ...quote("alice-77"),
  lockDuffs: 0,
  feeDuffs: 0,
  totalDuffs: 0,
  availableDuffs: 0,
  tooManyCoins: false,
  grant: { maxDuffs: 0, maxCredits: "4126000000" },
  platform: { fundingCredits: "2000000000", feeCredits: "42000000", feeReserveCredits: "126000000", debitCredits: "2126000000" },
};

const row = (r: Partial<RegistrationStatus> = {}): RegistrationStatus => ({
  draft: "reg-1",
  phase: "fundingSent",
  label: "alice-77",
  temporaryLabel: null,
  identity: null,
  txid: "f0".repeat(32),
  waiting: "authorize",
  holdsKey: false,
  running: false,
  fundsCommitted: true,
  contestEndsAt: null,
  failure: null,
  nameFailure: null,
  profileFailure: null,
  invitation: null,
  fromPlatform: false,
  fromShielded: false,
  createdAt: 0,
  updatedAt: 0,
  ...r,
});

function setup(lock = { encrypted: false }) {
  const calls: string[] = [];
  const vault = fakeVault(lock);
  let rows: RegistrationStatus[] = [];
  const api = {
    ...vault.api,
    registrationQuote: vi.fn(async (_: string, req: RegistrationRequest) => (calls.push(`quote ${req.label}`), quote(req.label))),
    startRegistration: vi.fn(async (_: string, req: RegistrationRequest, grant: string) => (calls.push(`start ${req.label} ${grant}`), "reg-9")),
    startRegistrationPastUnknownFunding: vi.fn(async (_: string, req: RegistrationRequest, grant: string, past: string[]) => {
      calls.push(`start ${req.label} ${grant} past ${past.join(",")}`);
      return "reg-10";
    }),
    resumeRegistration: vi.fn(async (_: string, draft: string, grant: string | null) => (calls.push(`resume ${draft} ${grant}`), null)),
    discardRegistration: vi.fn(async (_: string, draft: string) => (calls.push(`discard ${draft}`), null)),
    finishAssetLocks: vi.fn(async (_: string, grant: string) => (calls.push(`finish ${grant}`), { resumed: 1, completed: 0, stillPending: 0, alreadyUsed: 0, byKind: [], unread: [] })),
    registrations: vi.fn(async () => rows),
    grantRequest: vi.fn(async () => ({ maxDuffs: 0, maxCredits: "2000000000" })),
    registrationResumeGrant: vi.fn(async (_: string, draft: string) => (calls.push(`resume grant ${draft}`), { maxDuffs: 0, maxCredits: "3500000000" })),
    registerName: vi.fn(async (_: string, identity: string, label: string, grant: string) => {
      calls.push(`name ${identity} ${label} ${grant}`);
      return { kind: "registered" as const };
    }),
  };
  const wiz = new RegistrationWizard(api, WALLET_A);
  return { wiz, api, calls, vault, setRows: (r: RegistrationStatus[]) => (rows = r) };
}

/** The wizard on step 2 for `label`, through "Pay with" from `source`. */
function viaSource(wiz: RegistrationWizard, source: PaySource, label = "alice-77") {
  wiz.begin({ kind: "core" }, "source");
  wiz.setSource(source);
  wiz.pickSource();
  wiz.setLabel(label);
  wiz.next();
}

/** The wizard on step 2 for `label`. */
function atConfirm(wiz: RegistrationWizard, label: string) {
  wiz.begin({ kind: "core" });
  wiz.setLabel(label);
  wiz.next();
}

describe("IOS-067 Confirm & pay", () => {
  it("starts once under a platformOp grant of the quote's caps, then shows the row's progress", async () => {
    const { wiz, calls, vault } = setup();
    atConfirm(wiz, "alice-77");
    await wiz.confirm(quote("alice-77"));
    expect(vault.calls.authorize[0]).toMatchObject({ purpose: { kind: "platformOp", maxDuffs: 3_002_261, maxCredits: "2000000000" }, walletId: WALLET_A });
    expect(calls).toEqual(["start alice-77 grant-1"]);
    expect(wiz).toMatchObject({ step: null, draft: "reg-9", running: null, error: null });
  });

  it("D8: a second Confirm while the first runs starts nothing", async () => {
    const { wiz, calls } = setup();
    atConfirm(wiz, "alice-77");
    await Promise.all([wiz.confirm(quote("x")), wiz.confirm(quote("x"))]);
    expect(calls).toEqual(["start alice-77 grant-1"]);
  });

  it("resumes an extra-name pair with its own grant and no Core funding authority", async () => {
    const { wiz, api, vault } = setup();
    await wiz.resume(row({ phase: "nameRequested", identity: "ID", txid: null, temporaryLabel: "alice2", fundsCommitted: false }));
    expect(api.registrationResumeGrant).toHaveBeenCalledWith(WALLET_A, "reg-1");
    expect(api.registrationQuote).not.toHaveBeenCalled();
    expect(vault.calls.authorize[0]?.purpose).toEqual({ kind: "platformOp", maxDuffs: 0, maxCredits: "3500000000" });
    expect(api.resumeRegistration).toHaveBeenCalledWith(WALLET_A, "reg-1", "grant-1");
  });

  it("a cancelled passphrase starts nothing and stays on step 2", async () => {
    const { wiz, calls } = setup({ encrypted: true });
    atConfirm(wiz, "alice-77");
    const running = wiz.confirm(quote("x"));
    await vi.waitFor(() => expect(wiz.grants.pending).not.toBeNull());
    wiz.grants.cancel();
    await running;
    expect(calls).toEqual([]);
    expect(wiz).toMatchObject({ step: "confirm", draft: null, error: null });
  });

  it("that a press may have paid outlives a retry cancelled or refused before it paid; one that ends well, another such error and leaving Confirm end it", async () => {
    const { wiz, api } = setup({ encrypted: true });
    const maySent = appError("platform.broadcast_unknown");
    /** Pressed again after `error`, until the passphrase is asked for. */
    const again = async (error: unknown) => {
      wiz.begin({ kind: "credits", identity: "ID", extra: true });
      wiz.setLabel("bob-77");
      wiz.next();
      wiz.error = error;
      const done = wiz.registerName("ID", { maxDuffs: 0, maxCredits: "2000000000" });
      await vi.waitFor(() => expect(wiz.grants.pending).not.toBeNull());
      // Not said while the retry runs, but not taken back either.
      expect(wiz).toMatchObject({ error: null, sent: error === maySent ? maySent : null });
      return { done };
    };
    let retry = await again(maySent);
    wiz.grants.cancel();
    await retry.done;
    expect(wiz).toMatchObject({ step: "confirm", running: null, error: maySent, sent: maySent });
    // Refused before anything was paid: nothing to bring back.
    retry = await again(appError("platform.insufficient_credits"));
    wiz.grants.cancel();
    await retry.done;
    expect(wiz).toMatchObject({ step: "confirm", error: null, sent: null });
    for (const leave of [() => wiz.back(), () => wiz.chooseAnother(), () => wiz.close()]) {
      retry = await again(maySent);
      leave();
      await retry.done;
      expect(wiz).toMatchObject({ error: null, sent: null });
    }
    const ends = async (how: () => void) => {
      how();
      retry = await again(maySent);
      expect(await wiz.grants.submit("pw")).toBe(true);
      await retry.done;
    };
    for (const code of ["name.contest_open", "name.taken", "name.locked", "platform.insufficient_credits", "platform.grant_exceeded"] as const) {
      const refused = appError(code);
      await ends(() => api.registerName.mockRejectedValueOnce(refused));
      expect(wiz, code).toMatchObject({ error: refused, sent: maySent });
      // Over, it leaves what stood before it.
      wiz.clearError();
      expect(wiz, code).toMatchObject({ error: maySent, sent: maySent });
    }
    // Cleared itself, it is shown no more, but not taken back.
    wiz.clearError();
    expect(wiz).toMatchObject({ error: null, sent: maySent });
    wiz.clearError();
    expect(wiz).toMatchObject({ error: null, sent: maySent });
    const lost = appError("platform.timeout");
    await ends(() => api.registerName.mockRejectedValueOnce(lost));
    expect(wiz).toMatchObject({ error: lost, sent: lost });
    await ends(() => undefined);
    expect(wiz).toMatchObject({ named: { label: "bob-77" }, error: null, sent: null });
  });

  it("a start that shows another screen leaves behind that one before it may have paid", async () => {
    const maySent = appError("platform.broadcast_unknown");
    const other = appError("registration.in_progress", { kind: "draft", draft: "reg-1" });
    for (const refused of [other, appError("registration.identity_found")]) {
      const { wiz, api, setRows } = setup({ encrypted: true });
      setRows([row({ draft: "reg-1", label: "alice-77" })]);
      api.startRegistration.mockRejectedValueOnce(maySent).mockRejectedValueOnce(refused);
      atConfirm(wiz, "alice-77");
      for (const [said, sent] of [[maySent, maySent], [null, null]]) {
        const pressed = wiz.confirm(quote("x"));
        await vi.waitFor(() => expect(wiz.grants.pending).not.toBeNull());
        expect(await wiz.grants.submit("pw")).toBe(true);
        await pressed;
        expect(wiz).toMatchObject({ step: said === null ? null : "confirm", error: said, sent });
      }
      if (refused !== other) continue;
      // Its own Continue, cancelled, has nothing to bring back.
      const resumed = wiz.resume(row({ draft: "reg-1" }));
      await vi.waitFor(() => expect(wiz.grants.pending).not.toBeNull());
      wiz.grants.cancel();
      await resumed;
      expect(wiz).toMatchObject({ draft: "reg-1", error: null, sent: null });
    }
  });

  it("a quote without the chosen source's numbers starts nothing, and takes nothing back of a press before it", async () => {
    const { wiz, api } = setup();
    const maySent = appError("platform.broadcast_unknown");
    for (const source of ["platform", "shielded"] as const) {
      viaSource(wiz, source);
      wiz.error = maySent;
      await wiz.confirm(quote("alice-77"));
      expect(api.startRegistration).not.toHaveBeenCalled();
      expect(wiz).toMatchObject({ step: "confirm", error: { code: "registration.quote_changed" }, sent: maySent });
    }
  });

  it("a refusal is kept for the screen, and its unused grant is revoked", async () => {
    const { wiz, api, vault } = setup();
    api.startRegistration.mockRejectedValueOnce(appError("registration.funding_insufficient", { kind: "duffs", needed: 3_002_260, available: 1 }));
    atConfirm(wiz, "alice-77");
    await wiz.confirm(quote("x"));
    expect(wiz.error).toMatchObject({ code: "registration.funding_insufficient" });
    expect(wiz.step).toBe("confirm");
    expect(vault.calls.revoked).toEqual(["grant-1"]);
  });

  it("registration.in_progress shows the registration that goes on instead of starting a second one", async () => {
    const { wiz, api, setRows } = setup();
    setRows([row({ draft: "reg-1", waiting: "instantSend" })]);
    api.startRegistration.mockRejectedValueOnce(appError("registration.in_progress", { kind: "draft", draft: "reg-1" }));
    atConfirm(wiz, "alice-77");
    await wiz.confirm(quote("x"));
    expect(wiz).toMatchObject({ step: null, draft: "reg-1", error: null, wedge: null });
  });

  it("a start that finds the wallet's identity leaves the steps, and one that could not check stays on Confirm", async () => {
    const { wiz, api, vault } = setup();
    atConfirm(wiz, "alice-77");
    api.startRegistration.mockRejectedValueOnce(appError("registration.identity_unchecked"));
    await wiz.confirm(quote("x"));
    expect(wiz).toMatchObject({ step: "confirm", draft: null, error: { code: "registration.identity_unchecked" } });
    api.startRegistration.mockRejectedValueOnce(appError("registration.identity_found"));
    await wiz.confirm(quote("x"));
    expect(wiz).toMatchObject({ step: null, draft: null, found: true, error: null });
    expect(vault.calls.revoked).toHaveLength(2);
  });

  it("D27: a start refused by a row stopped for good shows that row and says why", async () => {
    const { wiz, api, setRows } = setup();
    setRows([row({ draft: "reg-1", phase: "failed", waiting: null, failure: { code: "registration.islock_timeout", phase: "fundingSent", retryable: false, needed: null, available: null } })]);
    api.startRegistration.mockRejectedValueOnce(appError("registration.in_progress", { kind: "draft", draft: "reg-1" }));
    atConfirm(wiz, "alice-77");
    await wiz.confirm(quote("x"));
    expect(wiz).toMatchObject({ step: null, draft: "reg-1", error: { code: "registration.in_progress" } });
  });

  it("the wedge: behind a funding that is unknown, it asks, then starts past it (m4 §2.2)", async () => {
    const { wiz, api, calls, setRows } = setup();
    setRows([row({ draft: "reg-1", waiting: "fundingUnknown" })]);
    api.startRegistration.mockRejectedValueOnce(appError("registration.in_progress", { kind: "draft", draft: "reg-1" }));
    atConfirm(wiz, "alice-77");
    await wiz.confirm(quote("x"));
    expect(wiz).toMatchObject({ step: "confirm", wedge: ["reg-1"], draft: null });
    await wiz.confirmWedge(quote("x"));
    expect(calls).toEqual(["start alice-77 grant-2 past reg-1"]);
    expect(wiz).toMatchObject({ step: null, draft: "reg-10" });
  });

  it("the wedge behind two unknown fundings: the second start passes both (review M4)", async () => {
    const { wiz, api, calls, setRows } = setup();
    setRows([row({ draft: "reg-1", waiting: "fundingUnknown" }), row({ draft: "reg-2", waiting: "fundingUnknown" })]);
    api.startRegistration.mockRejectedValueOnce(appError("registration.in_progress", { kind: "draft", draft: "reg-2" }));
    api.startRegistrationPastUnknownFunding.mockRejectedValueOnce(appError("registration.in_progress", { kind: "draft", draft: "reg-1" }));
    atConfirm(wiz, "alice-77");
    await wiz.confirm(quote("x"));
    await wiz.confirmWedge(quote("x"));
    expect(wiz.wedge).toEqual(["reg-2", "reg-1"]);
    await wiz.confirmWedge(quote("x"));
    expect(calls.at(-1)).toBe("start alice-77 grant-3 past reg-2,reg-1");
    expect(wiz.draft).toBe("reg-10");
  });

  it("review M3: step 2 takes the trimmed label", () => {
    const { wiz } = setup();
    wiz.begin({ kind: "core" });
    wiz.setLabel("  alice-77 ");
    wiz.next();
    expect(wiz.label).toBe("alice-77");
  });

  it("D6: from credits, the name's own grant, then its outcome", async () => {
    const { wiz, api, calls, vault } = setup();
    wiz.begin({ kind: "credits", identity: "ID" });
    wiz.setLabel("bob-77");
    wiz.next();
    await wiz.registerName("ID", { maxDuffs: 0, maxCredits: "2000000000" });
    expect(api.grantRequest).toHaveBeenCalledWith(WALLET_A, "ID", { kind: "registerName", label: "bob-77" });
    expect(vault.calls.authorize[0].purpose).toEqual({ kind: "platformOp", maxDuffs: 0, maxCredits: "2000000000" });
    expect(calls).toEqual(["name ID bob-77 grant-1"]);
    expect(wiz).toMatchObject({ step: null, named: { label: "bob-77", result: { kind: "registered" } } });
  });

  it("holds a username that now costs more than the confirmed quote", async () => {
    const { wiz, api, vault } = setup();
    wiz.begin({ kind: "credits", identity: "ID" });
    wiz.setLabel("bob-77");
    wiz.next();
    await wiz.registerName("ID", { maxDuffs: 0, maxCredits: "1999999999" });
    expect(wiz).toMatchObject({ step: "confirm", error: { code: "platform.grant_exceeded" } });
    expect(vault.calls.authorize).toEqual([]);
    expect(api.registerName).not.toHaveBeenCalled();
  });
});

describe("IOS-068 the row's actions", () => {
  it("D12 Continue: quotes the row's label again for the grant, then resumes the same draft (no second start)", async () => {
    const { wiz, api, calls } = setup();
    await wiz.resume(row());
    expect(api.registrationQuote).toHaveBeenCalledWith(WALLET_A, coreRequest("alice-77"));
    expect(calls).toEqual(["quote alice-77", "resume reg-1 grant-1"]);
    expect(api.startRegistration).not.toHaveBeenCalled();
    expect(wiz.draft).toBe("reg-1");
  });

  it("Continue of an unpaid row that needs too many coins says to combine them and asks for nothing; a paid one goes on", async () => {
    const { wiz, api, vault } = setup();
    api.registrationQuote.mockImplementation(async (_, req) => ({ ...quote(req.label), tooManyCoins: true }));
    await wiz.resume(row({ fundsCommitted: false }));
    expect(startErrorText(wiz.error, String)).toBe(t("errors.detail.combineFirst"));
    expect(vault.calls.authorize).toEqual([]);
    expect(api.resumeRegistration).not.toHaveBeenCalled();
    await wiz.resume(row({ fundsCommitted: true }));
    expect(wiz.error).toBeNull();
    expect(api.resumeRegistration).toHaveBeenCalledTimes(1);
  });

  it("D7: Choose another username discards an unfunded row and opens the source step; a funded row is never discarded", async () => {
    const { wiz, calls } = setup();
    await wiz.another(row({ fundsCommitted: true }));
    expect(calls).toEqual([]);
    await wiz.another(row({ fundsCommitted: false, phase: "failed" }));
    expect(calls).toEqual(["discard reg-1"]);
    expect(wiz).toMatchObject({ step: "source", source: null, mode: { kind: "core" }, label: "" });
  });

  it("F22: a Platform run whose plan changed goes back to Confirm for its name and source, and Pay waits for a new quote", async () => {
    const { wiz, calls, api } = setup();
    const changed = row({ phase: "failed", fundsCommitted: false, fromPlatform: true, failure: { code: "registration.quote_changed", phase: "keysPrepared", retryable: false, needed: null, available: null } });
    const before = Date.now();
    await wiz.reconfirm(changed);
    expect(calls).toEqual(["discard reg-1"]);
    expect(wiz).toMatchObject({ step: "confirm", source: "platform", label: "alice-77", draft: null, error: null });
    expect(wiz.fromPlatform).toBe(true);
    expect(api.startRegistration).not.toHaveBeenCalled();
    // Only a quote read after the refusal may be paid.
    expect(wiz.quoteStands(before - 1)).toBe(false);
    expect(wiz.quoteStands(wiz.requoteAt! - 1)).toBe(false);
    expect(wiz.quoteStands(wiz.requoteAt!)).toBe(true);
    // Back goes to the name, then "Pay with".
    wiz.back();
    expect(wiz.step).toBe("name");
    wiz.back();
    expect(wiz.step).toBe("source");
    expect(wiz.quoteStands(before - 1)).toBe(false);
    // A new wizard pays any quote; a row with its funds committed is never reopened from here.
    wiz.begin({ kind: "core" });
    expect(wiz.quoteStands(0)).toBe(true);
    await wiz.reconfirm({ ...changed, fundsCommitted: true });
    expect(calls).toEqual(["discard reg-1"]);
    expect(wiz.step).toBe("name");
  });

  it("D27: from a row stopped for good with its funds committed, the source step opens and nothing is discarded", async () => {
    const { wiz, calls } = setup();
    await wiz.another(row({ phase: "failed", fundsCommitted: true, failure: { code: "registration.islock_timeout", phase: "fundingSent", retryable: false, needed: null, available: null } }));
    expect(calls).toEqual([]);
    expect(wiz).toMatchObject({ step: "source", source: null, mode: { kind: "core" }, draft: null });
  });

  it("R10: after a refused name, another one is paid from the identity's credits", async () => {
    const { wiz, calls } = setup();
    await wiz.another(row({ phase: "done", identity: "ID", fundsCommitted: true, nameFailure: "name.taken" }));
    expect(calls).toEqual([]);
    expect(wiz.mode).toEqual({ kind: "credits", identity: "ID" });
    // Without an identity the next name would need a second lock: nothing opens.
    wiz.close();
    await wiz.another(row({ phase: "done", identity: null, nameFailure: "name.taken" }));
    expect(wiz.step).toBeNull();
  });

  it("D10 Finish transfers: one duff and the quote's credits, and its report", async () => {
    const { wiz, calls, vault } = setup();
    await wiz.finish();
    expect(vault.calls.authorize[0].purpose).toEqual({ kind: "platformOp", maxDuffs: 1, maxCredits: "2000000000" });
    expect(calls).toEqual([`quote ${QUOTE_LABEL}`, "finish grant-1"]);
    expect(wiz.finished).toEqual({ resumed: 1, completed: 0, stillPending: 0, alreadyUsed: 0, byKind: [], unread: [] });
  });

  it("D12: a row the page shows is adopted, so its result stays until Done; never over an open step", () => {
    const { wiz } = setup();
    wiz.adopt("reg-1");
    expect(wiz.draft).toBe("reg-1");
    wiz.adopt("reg-2");
    expect(wiz.draft).toBe("reg-1");
    wiz.close();
    wiz.begin({ kind: "core" });
    wiz.adopt("reg-3");
    expect(wiz.draft).toBeNull();
  });

  it("D1: one wizard per wallet while the app runs; a relaunch starts empty", () => {
    const { api } = setup();
    resetWizards();
    const a = wizardFor(api, WALLET_A);
    a.begin({ kind: "core" });
    expect(wizardFor(api, WALLET_A)).toBe(a);
    expect(wizardFor(api, "b2".repeat(32))).not.toBe(a);
    resetWizards();
    expect(wizardFor(api, WALLET_A).step).toBeNull();
  });
});

describe("DP5-03 the claim (invitation mode)", () => {
  const LINK = "1".padStart(32, "0");
  const BOB = { identity: "8GopLQQPjKr2gXjNEt9G8k2PzRZrdbBqQBNTCXV2DYiN", username: "bob", displayName: null, avatarUrl: null };
  const claimRow = (r: Partial<RegistrationStatus> = {}) =>
    row({ draft: "claim-1", phase: "keysPrepared", txid: null, fundsCommitted: false, invitation: { linkId: LINK, inviter: BOB.identity, requestFailure: null }, ...r });

  it("D7: Claim starts the invitation's request, asking the inviter unless unchecked", async () => {
    const { wiz, api } = setup();
    wiz.begin({ kind: "invitation", linkId: LINK, contestedAllowed: false, inviter: BOB });
    wiz.setLabel("carol-77 ");
    wiz.next();
    expect(wiz.request()).toEqual(invitationRequest("carol-77", LINK, true));
    wiz.setRequestInviter(false);
    expect(wiz.request()).toEqual(invitationRequest("carol-77", LINK, false));
    await wiz.confirm({ grant: { maxDuffs: 0, maxCredits: "3500000000" }, platform: null, readiness: null });
    expect(api.startRegistration).toHaveBeenCalledWith(WALLET_A, invitationRequest("carol-77", LINK, false), "grant-1");
    expect(wiz.draft).toBe("reg-9");
    // A new claim checks the request again; without an inviter there is no one to ask.
    wiz.begin({ kind: "invitation", linkId: LINK, contestedAllowed: false, inviter: null });
    wiz.setLabel("carol-77");
    expect(wiz.requestInviter).toBe(true);
    expect(wiz.request().funding).toEqual({ kind: "invitation", linkId: LINK, requestInviter: false });
  });

  it("D9, D20: a claim row resumes under the row's own grant, never its invitation's quote", async () => {
    const { wiz, api, vault } = setup();
    await wiz.resume(claimRow());
    expect(api.registrationResumeGrant).toHaveBeenCalledWith(WALLET_A, "claim-1");
    expect(api.registrationQuote).not.toHaveBeenCalled();
    expect(api.grantRequest).not.toHaveBeenCalled();
    expect(vault.calls.authorize[0]).toMatchObject({ purpose: { kind: "platformOp", maxDuffs: 0, maxCredits: "3500000000" } });
    expect(api.resumeRegistration).toHaveBeenCalledWith(WALLET_A, "claim-1", "grant-1");
  });

  it("#685: a Platform-funded row resumes under the row's own grant, never a Core quote's", async () => {
    const { wiz, api, vault } = setup();
    await wiz.resume(row({ waiting: "paymentHeld", running: false, fundsCommitted: true, fromPlatform: true }));
    expect(api.registrationResumeGrant).toHaveBeenCalledWith(WALLET_A, "reg-1");
    expect(api.registrationQuote).not.toHaveBeenCalled();
    expect(vault.calls.authorize[0]).toMatchObject({ purpose: { kind: "platformOp", maxDuffs: 0, maxCredits: "3500000000" } });
    expect(api.resumeRegistration).toHaveBeenCalledWith(WALLET_A, "reg-1", "grant-1");
  });

  it("Choose another username on a failed claim discards it and goes back to the invitation", async () => {
    const { wiz, calls } = setup();
    await wiz.another(claimRow({ phase: "failed", failure: { phase: "keysPrepared", code: "platform.unavailable", retryable: true, needed: null, available: null } }));
    expect(calls).toEqual(["discard claim-1"]);
    expect(wiz).toMatchObject({ step: null, draft: null });
  });

  it("D11: Choose another username on a claim that may have landed keeps it, and says so", async () => {
    const { wiz, api } = setup();
    const failed = claimRow({ phase: "failed", failure: { phase: "keysPrepared", code: "platform.unavailable", retryable: true, needed: null, available: null } });
    api.discardRegistration.mockRejectedValueOnce(appError("invalid_argument"));
    await wiz.another(failed);
    expect(wiz.error).toBe(CLAIM_KEPT);
    expect(claimErrorText(wiz.error, String)).toBe(CLAIM_COPY.kept);
    // Another refusal of a claim's discard, and any of a Core row's, reads as it is.
    api.discardRegistration.mockRejectedValueOnce(appError("platform.unavailable"));
    await wiz.another(failed);
    expect(hasCode(wiz.error, "platform.unavailable")).toBe(true);
    api.discardRegistration.mockRejectedValueOnce(appError("invalid_argument"));
    await wiz.another(row({ phase: "failed", fundsCommitted: false, failure: { phase: "draft", code: "platform.unavailable", retryable: true, needed: null, available: null } }));
    expect(hasCode(wiz.error, "invalid_argument")).toBe(true);
  });

  it("D24: Choose another username on a claim refused for the seed's other identity keeps it and goes back to the invitation", async () => {
    const { wiz, api } = setup();
    wiz.adopt("claim-1");
    await wiz.another(claimRow({ phase: "failed", failure: { phase: "keysPrepared", code: "invitation.already_has_identity", retryable: false, needed: null, available: null } }));
    expect(api.discardRegistration).not.toHaveBeenCalled();
    expect(api.registrationQuote).not.toHaveBeenCalled();
    expect(wiz).toMatchObject({ step: null, draft: null, error: null });
  });

  it("D11 (Opus r2 1): a stopped claim the engine keeps goes back to its invitation, as a discarded one", async () => {
    const { wiz, api } = setup();
    wiz.adopt("claim-1");
    const stopped = claimRow({ phase: "failed", failure: { phase: "keysPrepared", code: "invitation.expired", retryable: false, needed: null, available: null } });
    api.discardRegistration.mockRejectedValueOnce(appError("invalid_argument"));
    await wiz.another(stopped);
    expect(api.discardRegistration).toHaveBeenCalledWith(WALLET_A, "claim-1");
    expect(wiz).toMatchObject({ step: null, draft: null, error: null });
  });
});

describe("the source step (C-funding F18, F19, mobile parity)", () => {
  it("only skips the name for the advanced flow and keeps that choice through Back and a changed quote", async () => {
    const { wiz } = setup();
    wiz.begin({ kind: "core", identityOnly: true }, "source");
    wiz.withoutPrivacy();
    expect(wiz.step).toBe("confirm");
    expect(wiz.request()).toEqual({ ...coreRequest(""), identityOnly: true });
    wiz.back();
    expect(wiz.step).toBe("source");
    await wiz.reconfirm(row({ label: "", identityOnly: true, fromPlatform: true, fundsCommitted: false }));
    expect(wiz.request()).toEqual({ ...platformRequest(""), identityOnly: true });
    wiz.close();
    wiz.begin({ kind: "core" }, "source");
    wiz.withoutPrivacy();
    expect(wiz.step).toBe("name");
    expect(wiz.request().identityOnly).toBeFalsy();
  });

  it("opens with nothing chosen every time, never the last choice", () => {
    const { wiz } = setup();
    wiz.begin({ kind: "core" }, "source");
    expect(wiz).toMatchObject({ step: "source", source: null });
    wiz.setSource("shielded");
    wiz.close();
    wiz.begin({ kind: "core" }, "source");
    expect(wiz.source).toBeNull();
    // The name step opened directly pays from the Dash wallet.
    wiz.setSource("platform");
    wiz.begin({ kind: "core" });
    expect(wiz.source).toBe("core");
  });

  it("continues to the name only once a source is chosen, and Back returns to it", () => {
    const { wiz } = setup();
    wiz.begin({ kind: "core" }, "source");
    wiz.pickSource();
    expect(wiz.step).toBe("source");
    for (const s of ["shielded", "core", "platform"] as const) {
      wiz.setSource(s);
      wiz.pickSource();
      expect(wiz.step).toBe("name");
      wiz.back();
      expect(wiz.step).toBe("source");
    }
    wiz.back();
    expect(wiz.step).toBeNull();
  });

  it("Create username skips the step, and its Back closes", () => {
    const { wiz } = setup();
    wiz.begin({ kind: "core" });
    expect(wiz.step).toBe("name");
    wiz.back();
    expect(wiz.step).toBeNull();
  });

  it("Continue without privacy is the Core-funded request", async () => {
    const { wiz, api } = setup();
    wiz.begin({ kind: "core" }, "source");
    wiz.withoutPrivacy();
    expect(wiz).toMatchObject({ step: "name", source: "core" });
    wiz.setLabel("alice-77");
    wiz.next();
    await wiz.confirm(quote("alice-77"));
    expect(api.startRegistration).toHaveBeenCalledTimes(1);
    expect(api.startRegistration.mock.calls[0][1]).toEqual(coreRequest("alice-77"));
  });

  it("F4, F5: from the Platform balance, the start carries the quote's numbers under its grant with no duffs", async () => {
    const { wiz, api, vault } = setup();
    viaSource(wiz, "platform");
    expect(wiz.fromPlatform).toBe(true);
    await wiz.confirm(platformQuote);
    expect(vault.calls.authorize[0]).toMatchObject({ purpose: { kind: "platformOp", maxDuffs: 0, maxCredits: "4126000000" } });
    expect(api.startRegistration.mock.calls[0][1]).toEqual(platformRequest("alice-77", { fundingCredits: "2000000000", feeReserveCredits: "126000000" }));
    expect(api.startRegistration.mock.calls[0][1].funding).toEqual({ kind: "platformAddresses", fundingCredits: "2000000000", feeReserveCredits: "126000000" });
  });

  it("a Platform start under a quote without Platform numbers authorizes and starts nothing, as a changed cost", async () => {
    const { wiz, api, vault } = setup();
    viaSource(wiz, "platform");
    await wiz.confirm(quote("alice-77"));
    expect(vault.calls.authorize).toEqual([]);
    expect(api.startRegistration).not.toHaveBeenCalled();
    expect(wiz.error).toMatchObject({ code: "registration.quote_changed" });
    expect(wiz.step).toBe("confirm");
    expect(wiz.requoteAt).not.toBeNull();
  });

  it("F4: a start refused with registration.quote_changed pays only a quote read since, and starts nothing more", async () => {
    const { wiz, api } = setup();
    viaSource(wiz, "platform");
    const read = Date.now() - 1;
    expect(wiz.quoteStands(read)).toBe(true);
    api.startRegistration.mockRejectedValueOnce(appError("registration.quote_changed"));
    await wiz.confirm(platformQuote);
    expect(wiz.error).toMatchObject({ code: "registration.quote_changed" });
    expect(wiz.step).toBe("confirm");
    // The quote the start refused no longer stands; one read since the refusal does.
    expect(wiz.requoteAt).not.toBeNull();
    expect(wiz.quoteStands(read)).toBe(false);
    expect(wiz.quoteStands(wiz.requoteAt!)).toBe(true);
    expect(api.startRegistration).toHaveBeenCalledTimes(1);
    // Another refusal leaves the wait as it was.
    api.startRegistration.mockRejectedValueOnce(appError("registration.funding_insufficient", { kind: "duffs", needed: 3_002_260, available: 1 }));
    const at = wiz.requoteAt;
    await wiz.confirm(platformQuote);
    expect(wiz.requoteAt).toBe(at);
  });

  it("a start from the Dash wallet refused for a higher fee pays only a quote read since", async () => {
    const { wiz, api } = setup();
    viaSource(wiz, "core");
    const read = Date.now() - 1;
    api.startRegistration.mockRejectedValueOnce(appError("platform.grant_exceeded"));
    await wiz.confirm(quote("alice-77"));
    expect(wiz.error).toMatchObject({ code: "platform.grant_exceeded" });
    expect(wiz.step).toBe("confirm");
    expect(wiz.quoteStands(read)).toBe(false);
    expect(wiz.quoteStands(wiz.requoteAt!)).toBe(true);
  });

  it("F5: from the Shielded balance, the start carries the quote's denomination under its grant with no duffs", async () => {
    const { wiz, api, vault } = setup();
    viaSource(wiz, "shielded");
    expect(wiz.fromShielded).toBe(true);
    await wiz.confirm(shieldedQuote);
    expect(vault.calls.authorize[0]).toMatchObject({ purpose: { kind: "platformOp", maxDuffs: 0, maxCredits: "5000000000" } });
    expect(api.startRegistration.mock.calls[0][1]).toEqual(shieldedRequest("alice-77", "3000000000"));
  });

  it("a start from Shielded drops the Shielded estimate; a start from Core keeps it", async () => {
    try {
      const vault = fakeVault({ encrypted: false });
      const shieldedSend = vi.fn(async (): Promise<ShieldedSpendOutcome> => ({ credits: "50000000000", balance: "0", to: "tdash1to", state: "done", unresolved: null, pendingReason: null }));
      const sheet = shieldedFor({ ...vault.api, shieldedSend } as never, WALLET_A);
      sheet.begin("send");
      sheet.next({ kind: "send", credits: "50000000000", to: "tdash1to", memo: null });
      await sheet.run({ maxDuffs: 0, maxCredits: "50000000000" }, false, undefined, { deltaDuffs: 50_000_000, amountCredits: "50000000000", baselineDuffs: 100_000_000 });
      expect(shieldedEstimate(WALLET_A)?.duffs).toBe(150_000_000);
      const core = setup();
      atConfirm(core.wiz, "alice-77");
      await core.wiz.confirm(quote("alice-77"));
      expect(core.api.startRegistration).toHaveBeenCalledTimes(1);
      expect(shieldedEstimate(WALLET_A)?.duffs).toBe(150_000_000);
      const { wiz, api } = setup();
      viaSource(wiz, "shielded");
      await wiz.confirm(shieldedQuote);
      expect(api.startRegistration).toHaveBeenCalledTimes(1);
      expect(shieldedEstimate(WALLET_A)).toBeNull();
    } finally {
      resetShielded();
    }
  });

  for (const [name, r] of [
    ["checked again with no grant", { waiting: "paymentUnknown", running: false, fundsCommitted: true, fromShielded: true }],
    ["continued under its grant", { waiting: "authorize", running: false, fundsCommitted: false, fromShielded: true }],
  ] as const) {
    it(`a Shielded-funded row ${name} drops the Shielded estimate; a Core row keeps it`, async () => {
      try {
        const vault = fakeVault({ encrypted: false });
        const shieldedSend = vi.fn(async (): Promise<ShieldedSpendOutcome> => ({ credits: "50000000000", balance: "0", to: "tdash1to", state: "done", unresolved: null, pendingReason: null }));
        const sheet = shieldedFor({ ...vault.api, shieldedSend } as never, WALLET_A);
        sheet.begin("send");
        sheet.next({ kind: "send", credits: "50000000000", to: "tdash1to", memo: null });
        await sheet.run({ maxDuffs: 0, maxCredits: "50000000000" }, false, undefined, { deltaDuffs: 50_000_000, amountCredits: "50000000000", baselineDuffs: 100_000_000 });
        expect(shieldedEstimate(WALLET_A)?.duffs).toBe(150_000_000);
        const core = setup();
        await core.wiz.resume(row());
        expect(core.api.resumeRegistration).toHaveBeenCalledTimes(1);
        expect(shieldedEstimate(WALLET_A)?.duffs).toBe(150_000_000);
        const { wiz, api } = setup();
        await wiz.resume(row(r));
        expect(api.resumeRegistration).toHaveBeenCalledTimes(1);
        expect(shieldedEstimate(WALLET_A)).toBeNull();
      } finally {
        resetShielded();
      }
    });
  }

  it("a registration from Shielded counts as spending until a read shows its funding past: a sheet send before then drops", async () => {
    const vault = fakeVault({ encrypted: false });
    /** A sheet send of 0.2 from the engine's 1.0, its status read now. */
    const sheetSend = async () => {
      await nextMillisecond();
      const shieldedSend = vi.fn(async (): Promise<ShieldedSpendOutcome> => ({ credits: "20000000000", balance: "0", to: "tdash1to", state: "done", unresolved: null, pendingReason: null }));
      const sheet = shieldedFor({ ...vault.api, shieldedSend } as never, WALLET_A);
      sheet.begin("send");
      sheet.next({ kind: "send", credits: "20000000000", to: "tdash1to", memo: null });
      await sheet.run({ maxDuffs: 0, maxCredits: "20000000000" }, false, undefined, { deltaDuffs: -20_000_000, amountCredits: "20000000000", baselineDuffs: 100_000_000, baselineReadAt: Date.now() });
      return shieldedEstimate(WALLET_A);
    };
    const { wiz, api } = setup();
    viaSource(wiz, "shielded");
    await wiz.confirm(shieldedQuote);
    expect(api.startRegistration).toHaveBeenCalledTimes(1);
    // The start returned; its 0.3 funding spends later in the run. A send confirmed first must not
    // stack 1.0 - 0.2 = 0.8 while the wallet will hold 0.5.
    expect(await sheetSend()).toBeNull();
    noteShieldedRegistrations(WALLET_A, [row({ draft: "reg-9", phase: "keysPrepared", fundsCommitted: false, fromShielded: true })], Date.now());
    expect(await sheetSend()).toBeNull();
    // An engine re-run the renderer never started counts the same, from its row.
    noteShieldedRegistrations(WALLET_A, [row({ draft: "reg-9", phase: "fundingSent", fundsCommitted: true, fromShielded: true }), row({ draft: "reg-7", phase: "draft", fundsCommitted: false, fromShielded: true })], Date.now());
    expect(await sheetSend()).toBeNull();
    noteShieldedRegistrations(WALLET_A, [row({ draft: "reg-9", phase: "done", fundsCommitted: true, fromShielded: true }), row({ draft: "reg-7", phase: "failed", fundsCommitted: false, fromShielded: true })], Date.now());
    expect((await sheetSend())?.duffs).toBe(80_000_000);
  });

  it("a Shielded start under a quote with no denomination authorizes and starts nothing, as a changed cost", async () => {
    const { wiz, api, vault } = setup();
    viaSource(wiz, "shielded");
    await wiz.confirm(quote("alice-77"));
    expect(vault.calls.authorize).toEqual([]);
    expect(api.startRegistration).not.toHaveBeenCalled();
    expect(wiz.error).toMatchObject({ code: "registration.quote_changed" });
  });

  it("F12: a Shielded payment no run checks is checked again with no grant", async () => {
    const { wiz, api, vault } = setup();
    await wiz.resume(row({ waiting: "paymentUnknown", running: false, fundsCommitted: true, fromShielded: true }));
    expect(api.registrationResumeGrant).not.toHaveBeenCalled();
    expect(api.registrationQuote).not.toHaveBeenCalled();
    expect(vault.calls.authorize).toEqual([]);
    expect(api.resumeRegistration).toHaveBeenCalledTimes(1);
    expect(api.resumeRegistration.mock.calls[0][2]).toBeNull();
  });

  it("finishes a recorded Shielded identity after restart without a spending grant", async () => {
    const { wiz, api, vault } = setup();
    await wiz.resume(row({
      phase: "identityRegistered", identityOnly: true, identity: "ID", label: "",
      waiting: "authorize", running: false, fundsCommitted: true, fromShielded: true,
    }));
    expect(api.registrationResumeGrant).not.toHaveBeenCalled();
    expect(api.registrationQuote).not.toHaveBeenCalled();
    expect(vault.calls.authorize).toEqual([]);
    expect(api.resumeRegistration).toHaveBeenCalledWith(WALLET_A, "reg-1", null);
  });

  it("a Shielded row resumes under its own grant and reconfirms on Shielded", async () => {
    const { wiz, api } = setup();
    await wiz.resume(row({ waiting: "authorize", running: false, fundsCommitted: false, fromShielded: true }));
    expect(api.registrationResumeGrant).toHaveBeenCalledTimes(1);
    expect(api.registrationQuote).not.toHaveBeenCalled();
    await wiz.reconfirm(row({ phase: "failed", fundsCommitted: false, fromShielded: true, failure: { code: "registration.quote_changed", phase: "keysPrepared", retryable: false, needed: null, available: null } }));
    expect(wiz).toMatchObject({ step: "confirm", source: "shielded" });
  });

  it("only a new identity pays from the Platform balance: a claim and a name from credits ignore the source", () => {
    const { wiz } = setup();
    wiz.begin({ kind: "core" }, "source");
    wiz.setSource("platform");
    wiz.mode = { kind: "invitation", linkId: "l", contestedAllowed: false, inviter: null };
    expect(wiz.fromPlatform).toBe(false);
    expect(wiz.request(platformQuote).funding.kind).toBe("invitation");
  });

  it("mid-sync deferred source step: preselects nothing, Next routes to source keeping the label, and Back works", async () => {
    const { wiz, api } = setup();
    wiz.begin({ kind: "core" }, "name", true);
    expect(wiz).toMatchObject({ step: "name", source: null, picked: false, sourceDeferred: true });

    // Defensive: never starts a Core registration while no source has been chosen.
    await wiz.confirm(quote("alice-77"));
    expect(api.startRegistration).not.toHaveBeenCalled();

    // Sync finishes: Continue trims and keeps the typed label, opening the source step with nothing chosen.
    wiz.setLabel("  alice-77 ");
    wiz.next(false);
    expect(wiz).toMatchObject({ step: "source", label: "alice-77", source: null, sourceDeferred: true, offer: false });

    // Back from the deferred source step returns to the name step, keeping the label and dropping any unconfirmed radio pick,
    // and so does "Choose another username".
    for (const leave of [() => wiz.chooseAnother(), () => wiz.back()]) {
      if (wiz.step === "name") wiz.next(false);
      wiz.setSource("core");
      leave();
      expect(wiz).toMatchObject({ step: "name", label: "alice-77", source: null, sourceDeferred: true, picked: false });
    }

    // Contested labels also route to the source step first rather than opening the instant offer before a source is picked.
    wiz.setLabel("alice");
    wiz.next(true);
    expect(wiz).toMatchObject({ step: "source", label: "alice", source: null, offer: false, sourceDeferred: true });

    // Choosing a source clears the deferral and returns to the name step with the label kept and Back enabled.
    wiz.setSource("shielded");
    wiz.pickSource();
    expect(wiz).toMatchObject({ step: "name", label: "alice", source: "shielded", picked: true, sourceDeferred: false });

    // From there, Back returns to the source step just like a registration started after sync.
    wiz.back();
    expect(wiz).toMatchObject({ step: "source", label: "alice", source: "shielded", picked: true, sourceDeferred: false });
    wiz.pickSource();
    expect(wiz).toMatchObject({ step: "name", label: "alice", source: "shielded" });

    // Continuing now follows the normal contested flow and confirms from the user's chosen source.
    wiz.next(true);
    expect(wiz).toMatchObject({ step: "name", offer: true, label: "alice" });
    wiz.declineInstant();
    expect(wiz).toMatchObject({ step: "confirm", label: "alice", source: "shielded" });
    expect(wiz.fromShielded).toBe(true);

    // Back walks Confirm -> Name -> Source -> closed.
    wiz.back();
    expect(wiz.step).toBe("name");
    wiz.back();
    expect(wiz.step).toBe("source");
    wiz.back();
    expect(wiz.step).toBeNull();

    // Continue without privacy also clears deferral and keeps the label; close resets deferral.
    wiz.begin({ kind: "core" }, "name", true);
    wiz.setLabel("carol-88");
    wiz.next(false);
    expect(wiz).toMatchObject({ step: "source", label: "carol-88", source: null });
    wiz.withoutPrivacy();
    expect(wiz).toMatchObject({ step: "name", label: "carol-88", source: "core", picked: true, sourceDeferred: false });
    wiz.begin({ kind: "core" }, "name", true);
    wiz.close();
    expect(wiz).toMatchObject({ step: null, sourceDeferred: false });
  });
});

describe("the instant username beside a contested one (D4 reversed)", () => {
  it("Next on a contested name offers it, over step 1; a plain name goes straight to Confirm", () => {
    const { wiz } = setup();
    wiz.begin({ kind: "core" });
    wiz.setLabel(" alice ");
    wiz.next(true);
    expect(wiz).toMatchObject({ step: "name", offer: true, label: "alice", temporaryLabel: null });
    wiz.dismissOffer();
    expect(wiz).toMatchObject({ step: "name", offer: false });
    wiz.setLabel("alice-77");
    wiz.next(false);
    expect(wiz).toMatchObject({ step: "confirm", offer: false });
  });

  it("No, thanks: Confirm for the contested name alone, and one start with no temporary name", async () => {
    const { wiz, api } = setup();
    wiz.begin({ kind: "core" });
    wiz.setLabel("alice");
    wiz.next(true);
    wiz.declineInstant();
    expect(wiz).toMatchObject({ step: "confirm", offer: false, temporaryLabel: null });
    await wiz.confirm(quote("alice"));
    expect(api.startRegistration).toHaveBeenCalledTimes(1);
    expect(api.startRegistration.mock.calls[0][1]).toEqual(coreRequest("alice"));
    expect(api.startRegistration.mock.calls[0][1].temporaryLabel).toBeNull();
  });

  it("Create: the form prefilled, then Confirm, then one start carrying the temporary name", async () => {
    const { wiz, api } = setup();
    wiz.begin({ kind: "core" });
    wiz.setLabel("alice");
    wiz.next(true);
    wiz.createInstant("alice2");
    expect(wiz).toMatchObject({ step: "instant", offer: false, temporaryLabel: "alice2" });
    wiz.setTemporaryLabel(" alice3 ");
    wiz.confirmInstant();
    expect(wiz).toMatchObject({ step: "confirm", temporaryLabel: "alice3" });
    await wiz.confirm(quote("alice"));
    expect(api.startRegistration).toHaveBeenCalledTimes(1);
    expect(api.startRegistration.mock.calls[0][1]).toEqual({ ...coreRequest("alice"), temporaryLabel: "alice3" });
  });

  it("from the Platform balance, the start carries it too", async () => {
    const { wiz, api } = setup();
    wiz.begin({ kind: "core" }, "source");
    wiz.setSource("platform");
    wiz.pickSource();
    wiz.setLabel("alice");
    wiz.next(true);
    wiz.createInstant("alice2");
    wiz.confirmInstant();
    await wiz.confirm(platformQuote);
    expect(api.startRegistration.mock.calls[0][1]).toMatchObject({ label: "alice", temporaryLabel: "alice2", funding: { kind: "platformAddresses" } });
  });

  it("Back: Confirm → the form → the name, which drops the temporary name", () => {
    const { wiz } = setup();
    wiz.begin({ kind: "core" });
    wiz.setLabel("alice");
    wiz.next(true);
    wiz.createInstant("alice2");
    wiz.confirmInstant();
    wiz.back();
    expect(wiz).toMatchObject({ step: "instant", temporaryLabel: "alice2" });
    wiz.back();
    expect(wiz).toMatchObject({ step: "name", temporaryLabel: null });
    // Choosing again starts without one until the offer is taken again.
    wiz.next(false);
    expect(wiz.request().temporaryLabel).toBeNull();
  });

  it("skips the offer when choosing one name for an existing identity", () => {
    const { wiz } = setup();
    wiz.begin({ kind: "credits", identity: "ID" });
    wiz.setLabel("alice");
    wiz.next(true);
    expect(wiz).toMatchObject({ step: "confirm", offer: false, temporaryLabel: null });
  });

  it.each([
    [{ kind: "invitation", linkId: "l", contestedAllowed: true, inviter: null } as const, { kind: "invitation", linkId: "l", requestInviter: false }],
    [{ kind: "credits", identity: "ID", extra: true } as const, { kind: "existingIdentity", identity: "ID" }],
  ])("quotes and starts both names when the offer is accepted in %j", (mode, funding) => {
    const { wiz } = setup();
    wiz.begin(mode);
    wiz.setLabel("alice");
    wiz.next(true);
    expect(wiz).toMatchObject({ step: "name", offer: true });
    wiz.createInstant("alice2");
    wiz.confirmInstant();
    expect(wiz.request()).toEqual({ label: "alice", temporaryLabel: "alice2", funding, initialProfile: null });
  });

  it("a new wizard forgets the last one's temporary name", () => {
    const { wiz } = setup();
    wiz.begin({ kind: "core" });
    wiz.setLabel("alice");
    wiz.next(true);
    wiz.createInstant("alice2");
    wiz.begin({ kind: "core" });
    expect(wiz).toMatchObject({ offer: false, temporaryLabel: null, step: "name" });
  });

  it("F22: a run sent back to Confirm keeps the row's temporary name", async () => {
    const { wiz } = setup();
    await wiz.reconfirm(row({ label: "alice", temporaryLabel: "alice2", fundsCommitted: false }));
    expect(wiz).toMatchObject({ step: "confirm", label: "alice", temporaryLabel: "alice2" });
    expect(wiz.request().temporaryLabel).toBe("alice2");
  });
});
