// Confirm, for every way of paying: the username, the total, what pays and, for a voted name, the one line that can
// cost money, in view with Details closed; everything else only behind Details.

import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AppError, RegistrationQuote } from "../../api/generated/types";
import type { StatusInputs } from "../../dashpay/status";
import { RegistrationWizard, type WizardMode } from "../../dashpay/wizard";
import { ClaimConfirmStep } from "./Claim";
import { WizardSteps } from "./Registration";

const QUOTE: RegistrationQuote = {
  contested: true,
  lockDuffs: 25_000_000,
  feeDuffs: 2_260,
  totalDuffs: 25_002_260,
  remainingCredits: "2000000000",
  writesCredits: "22700000000",
  availableDuffs: 10e8,
  grant: { maxDuffs: 0, maxCredits: "22000000000" },
  readiness: null,
  platform: null,
};
const SHIELDED: RegistrationQuote = {
  ...QUOTE,
  readiness: { denomination: "25000000000", checks: [], readyAt: null, poolNotes: null, poolRequired: 250, change: "100000000000" },
};
const PLATFORM: RegistrationQuote = {
  ...QUOTE,
  platform: { fundingCredits: "22000000000", feeCredits: "41500000", feeReserveCredits: "481500000", debitCredits: "22481500000" },
};

const mock = vi.hoisted(() => ({ compact: false, contested: true, quote: undefined as unknown, voteFor: "2 weeks" as string | null, quoteError: null as unknown, voteClosed: null as string | null, wait: { arriving: null, toFinish: null } as { arriving: number | null; toFinish: number | null } }));

vi.mock("../../app/layout", async (original) => ({ ...(await original<object>()), useCompact: () => mock.compact }));
vi.mock("../../api/queries", async (original) => ({
  ...(await original<object>()),
  useBackend: () => ({ locale: "en-US" }),
  usePoolBalances: () => ({ platform: 0, shielded: 0, shieldedHold: null }),
}));
vi.mock("../../onboarding/model", async (original) => ({ ...(await original<object>()), useModel: (model: unknown) => model }));
vi.mock("../../fiat/rates", async (original) => ({ ...(await original<object>()), useFiat: () => null, FiatLine: () => null }));
vi.mock("../../payments/coreGap", () => ({ useCoreGap: () => null, useCoreGapText: () => null, useDashElsewhere: () => undefined }));
// Rendering to a string cannot make this read.
vi.mock("../../transfer/shieldArriving", () => ({ useShieldArriving: () => ({ ...mock.wait, finish: () => undefined }) }));
vi.mock("../../dashpay/queries", async (original) => {
  const read = () => ({ data: mock.quote, dataUpdatedAt: Date.now(), isError: mock.quoteError !== null, isSuccess: mock.quote !== undefined && mock.quoteError === null, error: mock.quoteError, refetch: () => undefined });
  return {
    ...(await original<object>()),
    useUsernameCheck: () => ({ data: { valid: true, normalized: "a11ce", contested: mock.contested, rules: [] } }),
    useLabelQuote: read,
    useClaimQuote: read,
    useNameCredits: () => ({ ...read(), data: mock.quote && (mock.quote as RegistrationQuote).grant }),
    useShieldedReadiness: () => null,
    useShieldedRead: () => ({ readiness: null, latest: "read" }),
    useShieldedClosed: () => false,
    usePlatformSource: () => undefined,
    useUsernameQuoteRead: () => ({ data: undefined, isError: false }),
    useVote: () => ({ left: mock.voteFor, closed: mock.voteClosed }),
  };
});

const inputs = { amount: (duffs: number) => `${duffs / 1e8} tDASH`, discreet: false, status: { kind: "noIdentity", reason: null } } as unknown as StatusInputs;
const LOST_PAYMENT = "Goes to a vote for 2 weeks. If someone else gets it or it&#x27;s blocked, the payment isn&#x27;t returned.";
const LOST_FEE = "Goes to a vote for 2 weeks. If someone else gets it or it&#x27;s blocked, the voting fee isn&#x27;t returned.";
const CREDITS: WizardMode = { kind: "credits", identity: "ID1", extra: true };

function confirm(mode: WizardMode, source: "core" | "shielded" | "platform" = "core", error: unknown = null, temporary: string | null = null, running: RegistrationWizard["running"] = null, before: unknown = null) {
  const wiz = new RegistrationWizard({} as never, "w");
  wiz.begin(mode);
  if (mode.kind === "core") wiz.setSource(source);
  wiz.setLabel("alice");
  wiz.temporaryLabel = temporary;
  wiz.step = "confirm";
  if (before !== null) {
    wiz.error = before;
    wiz.clearError();
  }
  wiz.error = error;
  wiz.running = running;
  const network = { kind: "testnet" as const, dirName: "testnet", unitName: "tDASH" };
  return renderToStaticMarkup(
    mode.kind === "invitation"
      ? createElement(ClaimConfirmStep, { wiz, walletId: "w", inputs, network: network as never })
      : createElement(WizardSteps, { wiz, walletId: "w", inputs, network: network as never, onCore: () => undefined }),
  );
}

const CASES = [
  { who: "Dash wallet", mode: { kind: "core" }, source: "core", quote: QUOTE, total: "0.2500226 tDASH", label: "Total", from: "Dash", lost: LOST_PAYMENT },
  { who: "Shielded", mode: { kind: "core" }, source: "shielded", quote: SHIELDED, total: "0.25 tDASH", label: "Total", from: "Shielded", lost: LOST_PAYMENT },
  { who: "Platform", mode: { kind: "core" }, source: "platform", quote: PLATFORM, total: "0.224815 tDASH", label: "Total, up to", from: "Platform", lost: LOST_PAYMENT },
  { who: "DashPay balance", mode: CREDITS, source: "core", quote: QUOTE, total: "0.22 tDASH", label: "Total, up to", from: "DashPay balance", lost: LOST_FEE },
] as const;

describe.each([{ layout: "window", compact: false }, { layout: "phone", compact: true }])("Confirm on a $layout", ({ compact }) => {
  beforeEach(() => Object.assign(mock, { compact, contested: true, quote: undefined, voteFor: "2 weeks", quoteError: null, voteClosed: null, wait: { arriving: null, toFinish: null } }));

  it.each(CASES)("$who: name, total, what pays and the no-refund line, with Details closed", ({ mode, source, quote, total, label, from, lost }) => {
    mock.quote = quote;
    const html = confirm(mode, source);
    expect(html).toContain(`<bdi dir="ltr">@alice</bdi>`);
    expect(html).toContain(`data-testid="registration-fee"`);
    expect(html).toContain(`>${total}<`);
    expect(html).toContain(`>${label}<`);
    expect(html).toContain(`>${from}<`);
    expect(html).toContain(`>${lost}<`);
    expect(html).toMatch(/<button[^>]*data-testid="registration-cost-details"/);
    for (const hidden of ["can&#x27;t be changed", "Network fee", "stays in your DashPay balance", "returns to your Shielded", "leaves your"]) expect(html, hidden).not.toContain(hidden);
  });

  it.each(CASES)("$who: the vote, what pays and Details are there before the quote", ({ mode, source, from, lost }) => {
    const html = confirm(mode, source);
    expect(html).toContain("Working out the fee…");
    expect(html).toContain(`>${from}<`);
    expect(html).toContain(`>${lost}<`);
    expect(html).toContain(`data-testid="registration-cost-details"`);
    expect(html).not.toContain(`data-testid="registration-fee"`);
  });

  it.each(CASES)("$who: the no-refund line stays, with no length, when the vote's end is not known", ({ mode, source, quote, lost }) => {
    mock.quote = quote;
    mock.voteFor = null;
    expect(confirm(mode, source)).toContain(`>${lost.replace("Goes to a vote for 2 weeks.", "This username goes to a vote.")}<`);
  });

  it.each(CASES)("$who: the no-refund line comes before the total on a phone, after it in a window", ({ mode, source, quote, lost, total }) => {
    mock.quote = quote;
    const html = confirm(mode, source);
    expect(html.indexOf(`>${lost}<`) < html.indexOf(`>${total}<`)).toBe(compact);
  });

  it("a Shielded balance too small says what the payment step says of it, and Pay stays off", () => {
    mock.quote = { ...SHIELDED, readiness: { ...SHIELDED.readiness!, checks: [{ check: "balance", ready: false }] } };
    for (const [wait, says] of [
      [{ arriving: null, toFinish: 25_000_000 }, "Finish your move to Shielded. You can pay with it a few hours later."],
      [{ arriving: 25_000_000, toFinish: 30_000_000 }, "Your Dash is on its way to Shielded. You can pay with it a few hours after it arrives."],
      [{ arriving: null, toFinish: null }, "Not enough here. You need at least 0.25 tDASH."],
    ] as const) {
      mock.wait = wait;
      const html = confirm({ kind: "core" }, "shielded");
      expect(html).toContain(`data-testid="registration-shielded-block">${says}<`);
      expect(html).toMatch(/data-testid="registration-pay"[^>]*disabled/);
    }
  });

  it("a Shielded quote nothing can pay: why, with no total and nothing to approve", () => {
    mock.quote = { ...QUOTE, lockDuffs: 0, feeDuffs: 0, totalDuffs: 0, availableDuffs: 0, readiness: { denomination: null, checks: [{ check: "denomination", ready: false }], readyAt: null, poolNotes: null, poolRequired: 250, change: null } };
    for (const identityOnly of [false, true]) {
      const html = confirm({ kind: "core", identityOnly }, "shielded");
      expect(html).toMatch(/data-testid="registration-shielded-block"[^>]*>Not available on this network yet\.</);
      for (const gone of [">0 tDASH<", "for 0 tDASH", ">Total<", "registration-fee-amount", "registration-cost-details"]) expect(html, gone).not.toContain(gone);
      expect(html).toContain(">Shielded<");
      expect(html).toMatch(/data-testid="registration-pay"[^>]*disabled/);
    }
  });

  it.each(["shielded", "platform"] as const)("an identity without a username from %s has Details before the quote", (source) => {
    const html = confirm({ kind: "core", identityOnly: true }, source);
    expect(html).toContain(`data-testid="registration-cost-details"`);
    mock.quote = { ...(source === "shielded" ? SHIELDED : PLATFORM), contested: false };
    expect(confirm({ kind: "core", identityOnly: true }, source)).toContain(`data-testid="registration-cost-details"`);
  });

  it("an identity without a username from the Dash wallet never has Details", () => {
    expect(confirm({ kind: "core", identityOnly: true })).not.toContain("registration-cost-details");
    mock.quote = { ...QUOTE, contested: false };
    expect(confirm({ kind: "core", identityOnly: true })).not.toContain("registration-cost-details");
  });

  it.each([...CASES, { who: "invitation", mode: { kind: "invitation", linkId: "l", contestedAllowed: true, inviter: null }, source: "core", quote: QUOTE } as const])(
    "$who: once the vote is closed, says so with no word of money and offers another username in place of paying",
    ({ mode, source, quote }) => {
      mock.quote = quote;
      const html = confirm(mode, source, { code: "name.contest_open", message: "", data: null });
      expect(html).toContain(">The vote on this username is closed. Choose another one.<");
      expect(html).toMatch(/data-testid="registration-choose-another"[^>]*>Choose another username</);
      expect(html).not.toContain(`data-testid="registration-pay"`);
      for (const gone of ["registration-confirm-contested", "claim-paid", "claim-recipient"]) expect(html, gone).not.toContain(gone);
      expect(confirm(mode, source, { code: "platform.unavailable", message: "", data: null })).toContain(`data-testid="registration-pay"`);
    },
  );

  it.each([
    ["name.contest_open", "The vote on this username is closed. Choose another one."],
    ["name.taken", "Username taken. Choose another one."],
    ["name.locked", "This username is blocked. Choose another one."],
  ])("a start refused with %s leaves nothing to pay with, whatever pays", (code, text) => {
    for (const { mode, source, quote } of [...CASES, { mode: { kind: "invitation", linkId: "l", contestedAllowed: true, inviter: null }, source: "core", quote: QUOTE } as const]) {
      mock.quote = quote;
      const html = confirm(mode, source, { code, message: "", data: null });
      expect(html).toContain(`>${text}<`);
      expect(html).not.toContain("othing was paid");
      expect(html).toContain('data-testid="registration-choose-another"');
      for (const gone of ["registration-pay", "registration-cost", "claim-paid"]) expect(html, gone).not.toContain(`data-testid="${gone}"`);
    }
  });

  const SENT = "It may have been sent. Check Activity before you try again.";
  it("an error that may mean a payment stays beside a closed vote, which then says nothing of money and is no second alert", () => {
    for (const { mode, source, quote } of [...CASES, { mode: { kind: "invitation", linkId: "l", contestedAllowed: true, inviter: null }, source: "core", quote: QUOTE } as const])
      for (const [closed, text] of [["name.contest_open", "The vote on this username is closed. Choose another one."], ["name.taken", "Username taken. Choose another one."], ["name.locked", "This username is blocked. Choose another one."]] as const) {
        Object.assign(mock, { quote, voteClosed: closed });
        const sent = confirm(mode, source, { code: "platform.broadcast_unknown", message: "", data: null });
        expect(sent).toContain(`>${text}<`);
        expect(sent).toContain(`>${SENT}<`);
        expect(sent).not.toContain("Nothing was paid");
        expect(sent.match(/role="alert"/g)).toHaveLength(1);
        expect(sent).not.toContain('data-testid="registration-pay"');
        expect(sent).toContain('data-testid="registration-choose-another"');
        // One known to come before a payment says no more than the closed vote does.
        const unpaid = confirm(mode, source, { code: "vault.locked", message: "", data: null });
        expect(unpaid.match(/data-testid="registration-(error|vote-closed)"/g)).toEqual(['data-testid="registration-error"']);
        for (const html of [unpaid, confirm(mode, source)]) {
          expect(html).toContain(`>${text}<`);
          expect(html).not.toContain("Nothing was paid");
        }
      }
  });

  it("a retry refused before it paid takes nothing back of a press before it: said beside a closed vote, and not as nothing paid", () => {
    const refusal = (code: AppError["code"]): AppError => ({ code, message: "", data: null });
    for (const { mode, source, quote } of [...CASES, { mode: { kind: "invitation", linkId: "l", contestedAllowed: true, inviter: null }, source: "core", quote: QUOTE } as const])
      for (const [code, text] of [["name.contest_open", "The vote on this username is closed. Choose another one."], ["name.taken", "Username taken. Choose another one."], ["name.locked", "This username is blocked. Choose another one."]] as const) {
        // By the refusal itself, as the network says it since, and after a refusal of another kind.
        for (const [last, voteClosed] of [[code, null], [code, code], ["platform.grant_exceeded", code]] as const) {
          Object.assign(mock, { quote, voteClosed });
          const html = confirm(mode, source, refusal(last), null, null, refusal("platform.broadcast_unknown"));
          expect(html).toContain(`>${text}<`);
          expect(html).toContain(`>${SENT}<`);
          expect(html).not.toContain("Nothing was paid");
          expect(html.match(/role="alert"/g)).toHaveLength(1);
        }
        Object.assign(mock, { quote, voteClosed: null });
        const other = confirm(mode, source, refusal("platform.grant_exceeded"), null, null, refusal("platform.broadcast_unknown"));
        expect(other.match(/role="alert"/g)).toHaveLength(1);
        expect(other).not.toContain(SENT);
      }
  });

  const SHORT = { denomination: "25000000000", readyAt: null, poolNotes: null, poolRequired: 250, change: null };
  it.each([
    { who: "Dash wallet short", mode: { kind: "core" }, source: "core", quote: { ...QUOTE, availableDuffs: 0 }, says: "registration-shortfall" },
    { who: "Shielded short", mode: { kind: "core" }, source: "shielded", quote: { ...SHIELDED, readiness: { ...SHORT, checks: [{ check: "balance", ready: false }] } }, says: "registration-shielded-block" },
    { who: "a cost that can't be read", mode: { kind: "core" }, source: "core", quote: undefined, quoteError: { code: "platform.unavailable", message: "", data: null }, says: "registration-quote-failed" },
    {
      who: "DashPay balance short",
      mode: CREDITS,
      source: "core",
      temporary: "alice-77",
      quote: undefined,
      quoteError: { code: "platform.insufficient_credits", message: "", data: { kind: "credits", needed: "9", available: "1" } },
      says: "registration-top-up",
    },
  ] as const)("$who: a closed vote asks for no Dash and offers nothing to pay with", ({ mode, source, quote, says, ...more }) => {
    mock.quote = quote;
    mock.quoteError = "quoteError" in more ? more.quoteError : null;
    const temporary = "temporary" in more ? more.temporary : null;
    expect(confirm(mode, source, null, temporary)).toContain(`data-testid="${says}"`);
    const html = confirm(mode, source, { code: "name.contest_open", message: "", data: null }, temporary);
    expect(html).toContain(">The vote on this username is closed. Choose another one.<");
    for (const gone of ["registration-shortfall", "registration-shielded-block", "registration-quote-failed", "registration-top-up", "registration-cost", "registration-from", "registration-pay-with"])
      expect(html, gone).not.toContain(`data-testid="${gone}"`);
    // The network's own answer says the same, with no start refused.
    mock.voteClosed = "name.contest_open";
    expect(confirm(mode, source, null, temporary)).toBe(html);
    // The refusal that was there first says less.
    expect(confirm(mode, source, { code: "platform.insufficient_credits", message: "", data: { kind: "credits", needed: "9", available: "1" } }, temporary)).toBe(html);
  });

  it("a start under way decides itself: Confirm stays as it is until it answers", () => {
    mock.quote = QUOTE;
    mock.voteClosed = "name.contest_open";
    expect(confirm({ kind: "core" }, "core", null, null, "start")).toContain(`data-testid="registration-pay"`);
  });

  it("an ordinary name says nothing of a vote", () => {
    mock.contested = false;
    mock.quote = { ...QUOTE, contested: false };
    expect(confirm({ kind: "core" })).not.toContain("registration-confirm-contested");
  });

  it("an invitation: it pays, and a lost vote costs its voting fee", () => {
    mock.quote = QUOTE;
    const html = confirm({ kind: "invitation", linkId: "l", contestedAllowed: true, inviter: null });
    expect(html).toContain(`<bdi dir="ltr">@alice</bdi>`);
    expect(html).toContain("nothing is paid from this wallet.");
    expect(html).toContain(`>${LOST_FEE}<`);
    expect(html).not.toContain("can&#x27;t be changed");
  });
});
