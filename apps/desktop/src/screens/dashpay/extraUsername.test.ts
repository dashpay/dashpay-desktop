import { createElement } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "../../api/backend";
import type { IdentitySummary, WalletSummary } from "../../api/generated/types";
import { BackendContext, keys } from "../../api/queries";
import { ui } from "../../app/ui";
import { canAddUsername, primaryErrorText, PROFILE_COPY } from "../../dashpay/profile";
import { availabilityLine, canChoose, namedModel, REG_COPY } from "../../dashpay/registration";
import { resetWizards, wizardFor } from "../../dashpay/wizard";
import { appError } from "../../onboarding/testWorld";
import { addUsername, ProfileDetails } from "./MyProfile";

vi.mock("../../app/useKeysFirst", () => ({ useKeysFirst: () => null }));

const identity = (over: Partial<IdentitySummary> = {}): IdentitySummary =>
  ({
    identity: "4EfA9Jrvv3nnCFdSf7fad59851iiTRZ6Wcu6YVJ4iSeF",
    index: 0,
    names: [],
    mainName: null,
    namesUpdating: false,
    namesCheck: null,
    isMain: true,
    balance: "184500000000",
    balanceAsOf: 0,
    balanceStale: false,
    hasDashpayKeys: true,
    profile: null,
    unverified: false,
    creditLevel: "ok",
    ...over,
  }) as IdentitySummary;

const details = (main: IdentitySummary, contest: string | null = null, watchOnly = false) => {
  const client = new QueryClient();
  client.setQueryData(keys.wallets, [{ walletId: "w", watchOnly } as WalletSummary]);
  const profile = createElement(ProfileDetails, { walletId: "w", main, contest });
  return renderToStaticMarkup(
    createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: {} as Backend }, profile)),
  );
};

describe("Add extra username and primary-name chooser on My profile", () => {
  beforeEach(() => {
    resetWizards();
    ui.set({ route: "profile" });
  });

  it("shows Add username only for an identity that already owns at least one username", () => {
    expect(canAddUsername(identity({ names: [] }))).toBe(false);
    expect(canAddUsername(identity({ names: ["alice"], mainName: "alice" }))).toBe(true);

    expect(details(identity({ names: [] }))).not.toContain('data-testid="profile-add-username"');
    expect(details(identity({ names: [], namesUpdating: true }))).not.toContain('data-testid="profile-add-username"');
    expect(details(identity({ names: [], namesCheck: "failed" }))).not.toContain('data-testid="profile-add-username"');
    expect(details(identity({ names: [] }), "alice")).not.toContain('data-testid="profile-add-username"');

    const single = details(identity({ names: ["alice"], mainName: "alice" }));
    expect(single).toContain('data-testid="profile-add-username"');
    expect(single).toContain(PROFILE_COPY.addUsername);
    expect(single).toContain("@alice");
    // Single username needs no primary chooser.
    expect(single).not.toContain('data-testid="profile-set-primary"');
  });

  it("offers a move with an old identity's key, except to a wallet without its keys", () => {
    for (const names of [[], ["alice"]]) {
      const main = identity({ names, mainName: names[0] ?? null });
      expect(details(main)).toContain('data-testid="old-identity-open"');
      expect(details(main, null, true)).not.toContain('data-testid="old-identity-open"');
    }
  });

  it("renders the primary-name chooser with badge and accessible Set as primary buttons for multiple usernames", () => {
    const html = details(identity({ names: ["alice", "alice2"], mainName: "alice" }));
    expect(html).toContain('data-testid="profile-names"');
    expect(html).toContain('data-testid="profile-name-primary"');
    expect(html).toContain(PROFILE_COPY.primaryName);
    expect(html).toContain('data-testid="profile-set-primary"');
    expect(html).toContain('aria-label="Set @alice2 as primary"');
    expect(html).toContain('data-testid="profile-add-username"');
  });

  it("offers Transfer on every username, the primary and an only one included, named for a screen reader", () => {
    const transfers = (html: string) => [...html.matchAll(/data-testid="profile-transfer-name"[^>]*aria-label="([^"]+)"|aria-label="([^"]+)"[^>]*data-testid="profile-transfer-name"/g)].map((m) => m[1] ?? m[2]);
    expect(transfers(details(identity({ names: ["alice", "alice2"], mainName: "alice" })))).toEqual(["Transfer @alice", "Transfer @alice2"]);
    expect(transfers(details(identity({ names: ["alice"], mainName: "alice" })))).toEqual(["Transfer @alice"]);
    expect(details(identity({ names: [] }))).not.toContain('data-testid="profile-transfer-name"');
  });

  it("opens the credits wizard directly on the name step with no asset lock or source step", () => {
    const api = {
      authorize: vi.fn(),
      revokeGrant: vi.fn(),
      lockStatus: vi.fn(),
      paymentAuthentication: vi.fn(),
      unlock: vi.fn(),
      unlockMixingOnly: vi.fn(),
    } as unknown as Backend;
    addUsername(api, "w", "ID1", "profile");
    const wiz = wizardFor(api, "w");
    expect(wiz.step).toBe("name");
    expect(wiz.mode).toEqual({ kind: "credits", identity: "ID1", extra: true, returnTo: "profile" });
    expect(wiz.offersInstant).toBe(true);
    expect(ui.get().route).toBe("joinDashPay");
  });

  it("reports already-owned usernames distinctly and blocks Continue", () => {
    const check = { valid: true, normalized: "a11ce", contested: true, rules: [] };
    const own = { kind: "taken" as const, owner: "ID1" };
    const other = { kind: "taken" as const, owner: "ID2" };
    expect(availabilityLine(check, own, false, "ID1")).toEqual({ text: "You already own this username", tone: "problem" });
    expect(availabilityLine(check, other, false, "ID1")).toEqual({ text: "Username taken", tone: "problem" });
    expect(canChoose(check, own, false)).toBe(false);
  });

  it("renders the extraDone completion screen for plain extra names and voting screen for contested ones", () => {
    const plain = namedModel("alice2", { kind: "registered" }, () => "Jun 24, 2026", null, { returnTo: "profile" });
    expect(plain.kind).toBe("extraDone");
    expect(plain.title).toBe(REG_COPY.extraDone.title("alice2"));
    expect(plain.actions).toEqual([{ kind: "profile", label: REG_COPY.extraDone.backToProfile }]);

    const fromSettings = namedModel("alice2", { kind: "registered" }, () => "Jun 24, 2026", null, { returnTo: "settings" });
    expect(fromSettings.actions).toEqual([{ kind: "settings", label: REG_COPY.extraDone.backToIdentities }]);

    const contested = namedModel("diana", { kind: "contestStarted", endsAt: 1_900_000_000 }, () => "Jun 24, 2026", null, { returnTo: "profile" });
    expect(contested.kind).toBe("voting");
  });

  it("maps primary-name switch refusals to clear copy", () => {
    expect(primaryErrorText(appError("invalid_argument"))).toBe(PROFILE_COPY.primaryNotOwned);
    expect(primaryErrorText(appError("platform.unavailable"))).toBe(PROFILE_COPY.primaryFailed);
  });
});
