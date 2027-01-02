// What every Tools tab shares (U-05): the passphrase sheet of a pending grant (D7, D15, D17),
// a card with a title, a "not yet" row naming its owning task (ROADMAP §0), and the wallet a tab
// needs.

import { AddressLine } from "../../components/AddressLine";
import { useEffect, useEffectEvent, useLayoutEffect, useRef, useState, type ReactNode, type Ref } from "react";
import { createPortal } from "react-dom";
import { useDeviceApproval, useSyncStatus } from "../../api/queries";
import { ui } from "../../app/ui";
import { placePageFocus } from "../../app/currentPage";
import { isPinWallet } from "../../app/pin";
import { useDeviceUnlock } from "../../app/useDeviceUnlock";
import { DashButton } from "../../components/basics";
import { PassphrasePrompt } from "../../components/passphrase";
import { usePinnedFoot } from "../../components/pinnedFoot";
import { AUTOFOCUS, FOCUSABLE, holdPlace, hostOpen, lineForGrant, NO_STEP_LINE, PinStepLine, Sheet, sheetPlace, tabbable, takePress, useSheetHosts, type SheetHost, type SheetPlace, type StepLine } from "../../components/sheet";
import { NO_SUMMARY, PinStepSummary, summaryText, useNoteUnnamed, useReviewHeld, type StepSummary } from "../../components/stepSummary";
import { useBackHandler } from "../../app/navigation";
import { useCompact } from "../../app/layout";
import { device } from "../../app/device";
import { messageTable, useT } from "../../i18n";
import { useModel } from "../../onboarding/model";
import { grantPurposes, PAYMENT_PROMPT, PIN_ONLY, type GrantAsk, type GrantModel, type GrantRequest } from "../../tools/grant";
import { EmptyState } from "../../components/history";
import { copyWithToast } from "../../components/toast";

const PURPOSE_TEXT: Readonly<Record<string, string>> = messageTable("tools.grant", ["spend", "signMessage", "platformOp", "platformSend", "appDisconnect", "appSign"]);
/** A payment's own approval says what any spend's does. */
const purposeText = (kind: GrantAsk["kind"]): string | undefined => PURPOSE_TEXT[kind === "payment" ? "spend" : kind];

/** The credential for the grant a flow is waiting on, with U-02's lockout policy. While the flow's
 * own review is open (a sheet or page step that hosts `grants`), it is that review's next step, in
 * place: the review's actions give way to it, the rest of the review is inert, a phone asks its
 * biometric once by itself when the press that asked was in that review (or opened it), and closing
 * the review cancels the request. Otherwise it is a sheet of its own. */
export function GrantSheet({ grants }: { grants: GrantModel }) {
  // The grant model passes on its lock model's changes.
  useModel(grants);
  const hosts = useSheetHosts();
  const request = grants.pending;
  // Where the request began: fixed for the request.
  const began = useRef<{ request: GrantRequest; host: SheetHost | null; id: number; before: BeforeGrant } | null>(null);
  if (request && began.current?.request !== request) {
    const host = hosts.findLast((h) => h.grants.includes(grants)) ?? null;
    const sheet = host?.panel.classList.contains("sheet") ? host.panel : null;
    // The review as the action that started the request found it, carried by the request (never a
    // later press): what it approves, its total (a refresh since, while the grant is asked or the
    // review hidden, is not what was authorised), its height (the step keeps it) and its scroll
    // (Back restores it). Named elsewhere (a question that closed), the review is held to what it
    // first says once drawn.
    const { named, held } = request;
    const before = {
      place: held ? held.place : sheetPlace(sheet),
      title: sheet?.querySelector(".sheet-title")?.textContent?.trim() ?? "",
      line: held ? lineForGrant(held.line, capPurposes(request.purpose)) : NO_STEP_LINE,
      summary: named?.summary ?? NO_SUMMARY,
      held: held ? { summary: held.summary, total: held.line.text, mark: held.mark } : { summary: NO_SUMMARY, total: "" },
    };
    began.current = { request, host, id: (began.current?.id ?? 0) + 1, before };
  }
  if (!request) began.current = null;
  const at = began.current?.host ?? null;
  // The review closed under the step (drag, Back, its own close, under another sheet): nothing waits
  // for the answer. A layout effect, so it runs before a prompt's own effect could ask.
  useLayoutEffect(() => {
    if (at && !hostOpen(at) && request && grants.pending === request) grants.cancel();
  });
  if (!request || (at && !hosts.includes(at))) return null;
  if (at) return <GrantInPlace key={began.current!.id} grants={grants} request={request} host={at} before={began.current!.before} />;
  return <GrantAlone grants={grants} request={request} />;
}

/** A request asked away from any review it could take the place of: a sheet of its own, saying
 * what its action named (a caller that reviewed nothing says so with `nothingReviewed`). */
function GrantAlone({ grants, request }: { grants: GrantModel; request: GrantRequest }) {
  const t = useT();
  const named = request.named;
  useNoteUnnamed(named?.summary ?? NO_SUMMARY, named?.caller ? `nothing-reviewed:${named.caller}` : `${request.purpose.kind}@grant-sheet`, isPinWallet(useDeviceUnlock()));
  return (
    // Not closed while the passphrase is checked: the grant it brings has to find its request.
    <Sheet title={t("tools.grant.title")} width="small" testId="grant-sheet" closable={!grants.lock.working} onClose={() => grants.cancel()}>
      {named?.summary.head && <PinStepSummary summary={named.summary} testId="grant-sheet-summary" />}
      {named?.line.text && <PinStepLine line={lineForGrant(named.line, capPurposes(request.purpose))} testId="grant-sheet-line" />}
      <GrantCredential grants={grants} request={request} askAtOnce={false} />
    </Sheet>
  );
}

/** The purposes a request binds, for its step's line. A Platform send's grant is the one its quote
 * named (`credits`: the amount and the fee bound), which the engine binds to its operation; without
 * that figure its line names none. */
const capPurposes = (ask: GrantAsk) =>
  ask.kind === "platformSend" ? (ask.credits === undefined ? [] : [{ kind: "platformOp" as const, maxDuffs: 0, maxCredits: ask.credits }]) : grantPurposes(ask);

/** A review as its grant was asked for. */
/** `summary`: what the step says it approves; `held`: what the review itself said at the press (its
 * summary and its total), which it must keep saying while the step shows. */
type BeforeGrant = { place: SheetPlace; title: string; line: StepLine; summary: StepSummary; held: { summary: StepSummary; total: string; mark?: HTMLElement | null } };

function GrantInPlace({ grants, request, host, before }: { grants: GrantModel; request: GrantRequest; host: SheetHost; before: BeforeGrant }) {
  const t = useT();
  const step = useRef<HTMLDivElement>(null);
  const { place, line } = before;
  // A PIN wallet's step on a phone takes its review's place from the frame it opens (its biometric
  // ask too; styles in app.css): it is named by what it authorises, the sheet's title and its total.
  // Any other step (a passphrase, a device's own lock, a window or tablet, a step that names
  // nothing) is drawn under the review, which stays on screen, as on main.
  const pin = isPinWallet(useDeviceUnlock());
  useNoteUnnamed(before.summary, request.named?.caller ? `nothing-reviewed:${request.named.caller}` : `${request.purpose.kind}@${host.panel.dataset.testid ?? "page"}`, pin);
  const compact = useCompact();
  // A page (a step in its action bar) keeps its own review on screen above the step.
  const takesPlace = pin && compact && before.summary.head !== "" && host.panel.classList.contains("sheet");
  // The action that asked (a review's Confirm): focus goes back to it when the step is cancelled.
  const opener = useRef<HTMLElement | null>(null);
  // A phone asks by itself once, for the press that asked, while its review is still open (read at
  // commit: a review closing in this commit is already gone).
  const [asks, setAsks] = useState(false);
  useLayoutEffect(() => {
    if (device.info.mobile && hostOpen(host) && takePress(host)) setAsks(true);
  }, [host]);
  useLayoutEffect(() => {
    const active = document.activeElement;
    // Read once: a second run (StrictMode) would find the step itself focused.
    opener.current ??= active instanceof HTMLElement && host.panel.contains(active) ? active : null;
    host.panel.dataset.authorizing = "";
    const parent = host.slot.parentElement;
    // The review behind the step takes no press, focus or key while the step shows, nor does what
    // it adds meanwhile.
    const covered = new Set<Element>();
    const cover = () => {
      for (const el of parent?.children ?? []) {
        // A sheet opened from the review meanwhile is above the step, not behind it.
        if (el === host.slot || covered.has(el) || el.hasAttribute("inert") || el.classList.contains("sheet-scrim")) continue;
        el.setAttribute("inert", "");
        covered.add(el);
      }
    };
    cover();
    const watch = new MutationObserver(cover);
    if (parent) watch.observe(parent, { childList: true });
    // A keyboard's focus goes to the step; a phone's to the step itself (it is announced), never to
    // a secret field by itself.
    const el = step.current;
    if (el && !device.info.mobile) placePageFocus(el.querySelector<HTMLElement>(AUTOFOCUS) ?? el.querySelector<HTMLElement>("input, button:not(:disabled)"));
    else el?.focus({ preventScroll: true });
    return () => {
      watch.disconnect();
      for (const el of covered) el.removeAttribute("inert");
      delete host.panel.dataset.authorizing;
    };
  }, [host]);
  // A sheet whose review the step takes the place of keeps its height (it only grows, to the step),
  // and Back finds the review scrolled where it was.
  useLayoutEffect(() => (takesPlace ? holdPlace(host.panel, place) : undefined), [takesPlace, host, place]);
  // In a window the step stays in view under a review of any length.
  usePinnedFoot(() => host.slot, host.panel.classList.contains("sheet"));
  const back = () => {
    if (grants.lock.working) return;
    grants.cancel();
    // Once the review's own actions are back.
    requestAnimationFrame(() => {
      if (opener.current?.isConnected) opener.current.focus();
    });
  };
  // What the step says is what the review said at the press: a review that says something else
  // meanwhile (a quote read again) takes the step's place back.
  // In a window the step is drawn under its review and never closes for it, as on main: a change is
  // only noted, and the step leaves once the layout crosses to a phone, where it takes the review's
  // place.
  const holdsReview = pin && before.summary.head !== "" && host.panel.classList.contains("sheet");
  useReviewHeld(holdsReview ? host.panel : null, holdsReview ? before.held : null, back, grants.lock.working, takesPlace);
  const { summary } = before;
  // System back backs out of the step, as Escape does.
  useBackHandler(true, back);
  const name = (takesPlace && [before.title, summaryText(summary), line.text].filter(Boolean).join(", ")) || t("tools.grant.title");
  // On a page the step takes the page's action bar (pinned under the thumb on a phone).
  const page = !host.panel.classList.contains("sheet");
  // A phone's PIN step in a sheet leaves by Back, as a masternode's does: nothing is authorised and
  // the review comes back, the sheet still open. Elsewhere it is the request's Cancel.
  const leave = takesPlace ? t("shell.mobile.back") : t("common.cancel");
  return createPortal(
    <div
      ref={step}
      className={page ? "grant-in-place action-bar" : "grant-in-place"}
      data-named={takesPlace || undefined}
      data-testid="grant-sheet"
      role="group"
      tabIndex={-1}
      aria-label={name}
      onKeyDown={(e) => {
        // Tab stays in the review: the step is in its panel but, a portal of a component outside
        // it, not under its own key handling.
        if (e.key === "Tab") {
          const items = [...host.panel.querySelectorAll<HTMLElement>(FOCUSABLE)].filter(tabbable);
          const at = items.indexOf(document.activeElement as HTMLElement);
          if (at === (e.shiftKey ? 0 : items.length - 1)) {
            e.preventDefault();
            items.at(e.shiftKey ? -1 : 0)?.focus();
          }
          return;
        }
        // Escape backs out of the step, not out of the sheet it is in.
        if (e.key !== "Escape") return;
        e.stopPropagation();
        back();
      }}
    >
      {/* A PIN pad's one line above its dots: the review's total as it showed it, or nothing (its slot is kept). */}
      {takesPlace && <PinStepSummary summary={summary} testId="grant-sheet-summary" />}
      {takesPlace && <PinStepLine line={line} testId="grant-sheet-line" />}
      <GrantCredential grants={grants} request={request} askAtOnce={asks} />
      <div className="sheet-actions">
        <DashButton variant="tintedGray" size="large" data-testid="grant-sheet-cancel" disabled={grants.lock.working} onClick={back}>
          {leave}
        </DashButton>
      </div>
    </div>,
    host.slot,
  );
}

function GrantCredential({ grants, request, askAtOnce }: { grants: GrantModel; request: GrantRequest; askAtOnce: boolean }) {
  const t = useT();
  const { lock } = grants;
  const { purpose } = request;
  const provider = useDeviceApproval(purpose.kind === "platformSend"
    ? purpose.credits ? [{ kind: "platformOp", maxDuffs: 0, maxCredits: purpose.credits }] : null
    : grantPurposes(purpose));
  const prompt = grants.prompt === PAYMENT_PROMPT ? t("tools.grant.spend") : grants.prompt;
  // A PIN wallet's pad says what it takes: no line about a passphrase.
  const pinWallet = isPinWallet(useDeviceUnlock());
  return (
    <>
      {!pinWallet && <p className="sheet-text">{prompt ?? purposeText(request.purpose.kind) ?? t("tools.grant.continue")}</p>}
      {request.to && (
        <p className="sheet-text address-to" data-testid="grant-to">
          {t.rich("transfer.shielded.move.to", { address: <AddressLine address={request.to} testId="grant-to-address" whole /> })}
        </p>
      )}
      {provider && (
        <DashButton type="button" variant="tintedBlue" fill data-testid="grant-device" disabled={lock.working || lock.blocked} onClick={() => void grants.submit(null)}>
          {t("settings.security.deviceUse", { provider })}
        </DashButton>
      )}
      <PassphrasePrompt
        testId="grant-sheet"
        pinOnly={PIN_ONLY.has(request.purpose.kind)}
        error={lock.message}
        busy={lock.working}
        disabled={lock.blocked}
        submitLabel={t("tools.grant.submit")}
        askAtOnce={askAtOnce}
        onSubmit={(p) => grants.submit(p)}
      />
    </>
  );
}

/** A tool's card. On a phone its title is the group's small header above the card, as in Settings
 * (audit C-48), and a title that only repeats the page's (`repeatsPage`) is left out there. */
export function ToolCard({ title, testId, actions, repeatsPage = false, children }: { title: string; testId: string; actions?: ReactNode; repeatsPage?: boolean; children?: ReactNode }) {
  const compact = useCompact();
  if (compact)
    return (
      <section className="ph-section tool-section" data-testid={testId} aria-label={title}>
        {(!repeatsPage || actions) && (
          <header className="tool-section-head">
            {!repeatsPage && <h2 className="ph-group-title">{title}</h2>}
            {actions && <div className="card-actions">{actions}</div>}
          </header>
        )}
        <div className="tool-card card-l1">{children}</div>
      </section>
    );
  return (
    <section className="tool-card card-l1" data-testid={testId} aria-label={title}>
      <header className="tool-card-header">
        <h2 className="card-title">{title}</h2>
        {actions && <div className="card-actions">{actions}</div>}
      </header>
      {children}
    </section>
  );
}

/** A tab that needs a wallet, on a network without one. */
export function NeedsWallet({ testId }: { testId: string }) {
  const t = useT();
  return (
    <EmptyState
      testId={testId}
      art="wallet"
      title={t("tools.common.noWalletTitle")}
      message={t("tools.common.noWalletMessage")}
      action={
        <DashButton variant="filledBlue" data-testid={`${testId}-create`} onClick={() => ui.set({ onboarding: true })}>
          {t("tools.common.createWallet")}
        </DashButton>
      }
    />
  );
}

/** Reads again whenever the sync status is read anew (every `sync` event refreshes it, D4). */
export function useReloadOnSync(reload: () => void) {
  const synced = useSyncStatus().dataUpdatedAt;
  const latest = useEffectEvent(reload);
  useEffect(() => latest(), [synced]);
}

/** An outcome line under an action: the result, or what went wrong. `reserved`: keeps one line's
 * room when empty so nearby controls stay in place when the result appears or clears.
 * `running`: there is none yet, and the line says what runs. */
export function Outcome({ ok, text, testId, polite = false, reserved = false, running = false, ref }: { ok: boolean; text: string | null; testId: string; polite?: boolean; reserved?: boolean; running?: boolean; ref?: Ref<HTMLParagraphElement> }) {
  return (
    <p ref={ref} className={`outcome ${running ? "field-hint" : ok ? "form-ok" : "form-problem"}${reserved ? " outcome-reserved" : ""}`} role={ok || polite ? "status" : "alert"} data-testid={testId}>
      {text}
    </p>
  );
}

/** One item of a row's menu: a copy (`copy`; an empty text is disabled) or an action. */
export type MenuItem = { id: string; title: string; copy: string } | { id: string; title: string; run: () => void; disabled?: boolean };

/** A row's menu, as dash-qt's context menus: copies and actions behind one summary. */
/** `name` says whose menu it is to a screen reader ("Actions for …"), as rows look alike. */
export function RowMenu({ label, name, items, testId }: { label: string; name: string; items: MenuItem[]; testId: string }) {
  return (
    <details
      className="row-menu"
      onKeyDown={(e) => {
        // Escape closes the menu and gives focus back to its button, as a native menu does.
        if (e.key !== "Escape" || !e.currentTarget.open) return;
        e.preventDefault();
        e.stopPropagation();
        e.currentTarget.removeAttribute("open");
        e.currentTarget.querySelector("summary")?.focus();
      }}
    >
      <summary data-testid={testId} aria-label={name}>
        {label}
      </summary>
      <div className="row-menu-items">
        {items.map((item) => (
          <button
            key={item.id}
            type="button"
            data-testid={`${testId}-${item.id}`}
            disabled={"copy" in item ? item.copy === "" : item.disabled}
            onClick={(e) => {
              e.currentTarget.closest("details")?.removeAttribute("open");
              if ("copy" in item) void copyWithToast(item.copy);
              else item.run();
            }}
          >
            {item.title}
          </button>
        ))}
      </div>
    </details>
  );
}
