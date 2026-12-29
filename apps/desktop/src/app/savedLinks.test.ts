// DP5-01 D11: the "Links you opened" model.

import { describe, expect, it } from "vitest";
import type { StashedLinkKindName } from "../api/generated/types";
import { appError } from "../onboarding/testWorld";
import { liveLinkCount, noteLiveLink, offerReady, offerTarget, openedAgo, removeErrorText, savedLinkRows, SavedLinksText } from "./savedLinks";

describe("saved links", () => {
  it("DP5-01 says when a link was opened", () => {
    const now = 1_800_000_000;
    expect(openedAgo(now - 5, now)).toBe("Opened just now");
    expect(openedAgo(now + 30, now)).toBe("Opened just now");
    expect(openedAgo(now - 60, now)).toBe("Opened 1 minute ago");
    expect(openedAgo(now - 45 * 60, now)).toBe("Opened 45 minutes ago");
    expect(openedAgo(now - 3600, now)).toBe("Opened 1 hour ago");
    expect(openedAgo(now - 23 * 3600, now)).toBe("Opened 23 hours ago");
    expect(openedAgo(now - 86_400, now)).toBe("Opened yesterday");
    expect(openedAgo(now - 3 * 86_400, now)).toBe("Opened 3 days ago");
  });

  it("DP5-01 lists the newest first, titled by kind", () => {
    const rows = savedLinkRows(
      [
        { id: "1".padStart(32, "0"), kind: "invitation", stashedAt: 100, expiresAt: 200 },
        { id: "2".padStart(32, "0"), kind: "payment", stashedAt: 300, expiresAt: 400 },
        { id: "3".padStart(32, "0"), kind: "contact", stashedAt: 300, expiresAt: 400 },
      ],
      400,
    );
    expect(rows.map((r) => [r.title, r.invitation])).toEqual([
      ["Payment request", false],
      ["Contact", false],
      ["DashPay invitation", true],
    ]);
    expect(rows[0].when).toBe("Opened 1 minute ago");
  });

  it("DP5-01 lists two links saved in distinct seconds newest first, whatever order the engine gives", () => {
    const older = { id: "a".padStart(32, "0"), kind: "payment" as const, stashedAt: 1_800_000_000, expiresAt: 1_800_600_000 };
    const newer = { id: "b".padStart(32, "0"), kind: "invitation" as const, stashedAt: 1_800_000_060, expiresAt: 1_802_600_000 };
    const now = 1_800_000_120;
    for (const given of [[older, newer], [newer, older]]) {
      const rows = savedLinkRows(given, now);
      expect(rows.map((r) => r.id)).toEqual([newer.id, older.id]);
      expect(rows.map((r) => r.when)).toEqual(["Opened 1 minute ago", "Opened 2 minutes ago"]);
    }
  });

  it("DP5-01 offers once a wallet shows, unlocked, with nothing in front", () => {
    const ok = { pending: true, hasWallet: true, locked: false, covered: false };
    expect(offerReady(ok)).toBe(true);
    expect(offerReady({ ...ok, pending: false })).toBe(false);
    expect(offerReady({ ...ok, hasWallet: false })).toBe(false);
    expect(offerReady({ ...ok, locked: true })).toBe(false);
    expect(offerReady({ ...ok, covered: true })).toBe(false);
  });

  it("DP5-03 D2: after onboarding the newest invitation opens the claim screen; otherwise the dialog", () => {
    const link = (n: number, kind: StashedLinkKindName) => ({ id: String(n).padStart(32, "0"), kind, stashedAt: n, expiresAt: n + 1 });
    const links = [link(1, "invitation"), link(2, "invitation"), link(3, "payment")];
    expect(offerTarget(links, true)).toEqual({ claim: link(2, "invitation").id });
    expect(offerTarget(links, false)).toBe("sheet");
    expect(offerTarget([link(3, "payment")], true)).toBe("sheet");
    expect(offerTarget([], true)).toBeNull();
    expect(offerTarget([], false)).toBeNull();
  });

  it("A-53: on a phone an invitation alone opens nothing; Home's card shows it", () => {
    const link = (n: number, kind: StashedLinkKindName) => ({ id: String(n).padStart(32, "0"), kind, stashedAt: n, expiresAt: n + 1 });
    expect(offerTarget([link(1, "invitation")], false, true)).toBeNull();
    expect(offerTarget([link(1, "invitation"), link(2, "payment")], false, true)).toBe("sheet");
    expect(offerTarget([link(1, "invitation")], true, true)).toEqual({ claim: link(1, "invitation").id });
    expect(offerTarget([link(1, "invitation")], false)).toBe("sheet");
  });

  it("DP5-03 D12: a Remove refused for a claim's hold says so; other refusals as everywhere", () => {
    expect(removeErrorText(appError("invalid_argument", null, "the invitation is in use by a claim in progress"))).toBe(SavedLinksText.held);
    expect(removeErrorText(appError("platform.unavailable", null, "unavailable"))).toBe("Dash Platform did not answer.");
  });
});

describe("live links", () => {
  it("count the links applied, so an offer that began earlier can tell it was overtaken", () => {
    const before = liveLinkCount();
    expect(noteLiveLink()).toBe(before + 1);
    expect(liveLinkCount()).toBe(before + 1);
  });
});
