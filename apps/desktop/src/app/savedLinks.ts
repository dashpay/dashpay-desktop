// The links a window kept for later (DP5-01 D11): a link opened before the network had a
// wallet, and every invitation, wait in the engine's link stash. After onboarding, an unlock
// and at launch the window offers them once ("Links you opened"). Pure: the sheet is
// screens/SavedLinks.tsx, the offer App.tsx.

import { hasCode } from "../api/backend";
import { errorMessage } from "../api/errorText";
import type { StashedLinkInfo, StashedLinkKindName } from "../api/generated/types";
import { messageTable, t } from "../i18n";

export const SavedLinksText = messageTable("app.savedLinks", ["title", "open", "remove", "later", "saved", "invitationSaved", "gone", "loadFailed", "held"] as const);

/** Why a link was not removed. `invalid_argument` is also a malformed id's, but the window sends only
 * ids the stash listed, so only a claim's hold reaches this today (DP5-03 D12, Opus-h r1 n3). */
export function removeErrorText(e: unknown): string {
  return hasCode(e, "invalid_argument") ? SavedLinksText.held : errorMessage(e);
}

export const KIND_TITLE: Readonly<Record<StashedLinkKindName, string>> = messageTable("app.savedLinks.kind", ["payment", "contact", "invitation"] as const);

/** "Opened 5 minutes ago" for a link stashed at `stashedAt` (UNIX seconds), at `nowSecs`. */
export function openedAgo(stashedAt: number, nowSecs: number): string {
  const secs = Math.max(0, nowSecs - stashedAt);
  if (secs < 60) return t("app.savedLinks.opened.justNow");
  if (secs < 3600) return t("app.savedLinks.opened.minutes", { count: Math.floor(secs / 60) });
  if (secs < 86_400) return t("app.savedLinks.opened.hours", { count: Math.floor(secs / 3600) });
  const days = Math.floor(secs / 86_400);
  return days === 1 ? t("app.savedLinks.opened.yesterday") : t("app.savedLinks.opened.days", { count: days });
}

/** One row of the sheet. */
export interface SavedLinkRow {
  id: string;
  title: string;
  when: string;
  invitation: boolean;
}

/** The rows, newest first (the engine lists them oldest first). */
export function savedLinkRows(links: StashedLinkInfo[], nowSecs: number): SavedLinkRow[] {
  return [...links]
    .sort((a, b) => b.stashedAt - a.stashedAt || a.id.localeCompare(b.id))
    .map((l) => ({ id: l.id, title: KIND_TITLE[l.kind], when: openedAgo(l.stashedAt, nowSecs), invitation: l.kind === "invitation" }));
}

/** When the window offers the saved links: a trigger (launch, onboarding done, an unlock) is
 * pending, and the window shows a wallet with nothing in front of it. */
export function offerReady(s: { pending: boolean; hasWallet: boolean; locked: boolean; covered: boolean }): boolean {
  return s.pending && s.hasWallet && !s.locked && !s.covered;
}

/** How many live links (a link the shell delivered while the window runs) have been applied. An
 * offer takes it when it is armed: a live link applied since has already opened what it leads
 * to, and the offer, which has been overtaken, opens nothing over it. */
let liveLinks = 0;
export const noteLiveLink = (): number => ++liveLinks;
export const liveLinkCount = (): number => liveLinks;

/** What an offer opens, `links` oldest first as `stashed_links` lists them: after onboarding the
 * newest invitation's claim screen (DP5-03 D2), else the "Links you opened" dialog; nothing
 * without links. With `invitationsOnHome` (a phone, whose Home shows a saved invitation as its own
 * card) invitations alone open nothing: the card is the one place they show. */
export function offerTarget(links: StashedLinkInfo[], afterOnboarding: boolean, invitationsOnHome = false): { claim: string } | "sheet" | null {
  if (links.length === 0) return null;
  if (invitationsOnHome && !afterOnboarding && links.every((l) => l.kind === "invitation")) return null;
  const invitation = afterOnboarding ? links.findLast((l) => l.kind === "invitation") : undefined;
  return invitation ? { claim: invitation.id } : "sheet";
}
