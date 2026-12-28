// Incoming payments in the shell (DEC-1058 #6): the app-wide "Received X DASH" toast, and the
// bell's Payments section (popover and page). The rows are payments/received.ts's.

import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { NetworkInfo, WalletSummary } from "../../api/generated/types";
import { lockAsked, subscribeLockEnd, useWalletGateClosed } from "../../api/lockGate";
import { useBackend } from "../../api/queries";
import { useUi } from "../../app/ui";
import { onShellToastGone, shellToastUp, showToast } from "../../components/toast";
import { useDisplay, type Display } from "../../format/display";
import { detailDate, rowWhen } from "../../format/tx";
import { walletDisplayName } from "../../format/walletName";
import { t, useT } from "../../i18n";
import { exposedNow, markReceivedRead, onReceived, saidOnScreen, useReceived, type ReceivedPayment } from "../../payments/received";
import { isDead, isSettled, useSettled } from "../../payments/settled";

/** "Confirming 0.01 DASH": a payment seen, not yet locked or confirmed; discreet mode does not say how much. */
export function seenText(duffs: number, shown: Display, discreet: boolean): string {
  return discreet ? t("receive.moment.seenDiscreet") : t("receive.moment.seen", { amount: shown.briefWithUnit(duffs) });
}

/** "0.01 DASH not received": a payment that can no longer land (double-spent, abandoned). */
export function deadText(duffs: number, shown: Display, discreet: boolean): string {
  return discreet ? t("receive.moment.deadDiscreet") : t("receive.moment.dead", { amount: shown.briefWithUnit(duffs) });
}

/** "Received 0.01 DASH"; discreet mode does not say how much. */
export function receivedText(duffs: number, shown: Display, discreet: boolean): string {
  return discreet ? t("notifications.received.discreet") : t("notifications.received.amount", { amount: shown.briefWithUnit(duffs) });
}

/** A batch's toast (a batch is one wallet's, `recordReceived`): its total, naming the wallet when it
 * isn't `current`, the one on screen, since a payment between two of your wallets would otherwise read
 * as money back to the one that sent it. */
export function receivedToast(batch: readonly ReceivedPayment[], current: string | undefined, names: ReadonlyMap<string, string>, shown: Display): { text: string; discreet: string } {
  const total = batch.reduce((n, p) => n + p.duffs, 0);
  const walletId = batch[0]?.walletId;
  const wallet = walletId === current ? undefined : walletId && names.get(walletId);
  if (!wallet) return { text: receivedText(total, shown, false), discreet: receivedText(total, shown, true) };
  return { text: t("notifications.received.amountIn", { amount: shown.briefWithUnit(total), wallet }), discreet: t("notifications.received.discreetIn", { wallet }) };
}

/** The toast for every payment that arrives, wherever the window is (one per batch, its total). It holds both texts, so Discreet mode masks it while it is up; locking takes it down (App),
 * and none comes while locked. It says "Received" once the batch is InstantSend-locked or confirmed: before,
 * the payer can still take it back. While a lock is under way, or the shell says something itself (that the lock
 * failed), it waits. */
export function ReceivedToaster({ network, walletId, wallets }: { network: NetworkInfo; walletId: string | undefined; wallets: readonly WalletSummary[] | undefined }) {
  const shown = useDisplay(network);
  const locked = useWalletGateClosed();
  const b = useBackend();
  const names = useMemo(() => new Map((wallets ?? []).map((w) => [w.walletId, walletDisplayName(w)])), [wallets]);
  const say = useRef((batch: readonly ReceivedPayment[]) => receivedToast(batch, walletId, names, shown));
  say.current = (batch) => receivedToast(batch, walletId, names, shown);
  useEffect(() => {
    if (locked) return;
    let live = true;
    // Batches not yet locked or confirmed, read again with each history or balance change.
    let waiting: readonly ReceivedPayment[][] = [];
    const unread = new Map<readonly ReceivedPayment[], number>();
    const wait = () => lockAsked() || shellToastUp();
    const check = async () => {
      if (wait()) return;
      for (const batch of waiting) {
        const details = await Promise.all(batch.map((p) => b.txDetail(p.walletId, p.txid).catch(() => null)));
        if (!live || !waiting.includes(batch)) continue;
        if (wait()) return;
        // A payment that can no longer land is never announced; one that can no longer be read is given up
        // after two minutes of failed reads: Activity has it.
        // A payment in it that can no longer land leaves the batch; the rest is still waited for.
        if (details.some((d) => d !== null && isDead(d.status))) {
          const rest = batch.filter((_, i) => !(details[i] !== null && isDead(details[i]!.status)));
          waiting = waiting.flatMap((w) => (w !== batch ? [w] : rest.length > 0 ? [rest] : []));
          unread.delete(batch);
          if (rest.length > 0) void check();
          continue;
        }
        if (details.some((d) => d === null)) {
          const since = unread.get(batch) ?? Date.now();
          unread.set(batch, since);
          if (Date.now() - since > 120_000) {
            waiting = waiting.filter((w) => w !== batch);
            unread.delete(batch);
          }
          continue;
        }
        unread.delete(batch);
        if (!details.every((d) => d !== null && isSettled(d.status))) continue;
        waiting = waiting.filter((w) => w !== batch);
        const toast = say.current(batch);
        if (!saidOnScreen(batch)) showToast(toast.text, undefined, toast.discreet);
      }
    };
    const offReceived = onReceived((batch) => {
      waiting = [...waiting, batch];
      void check();
    });
    // A lock comes as a history change; after dropped events or a new session everything is read again.
    const offEvents = b.onEvent((e) => {
      if (waiting.length === 0) return;
      if (e.kind === "eventsOverflowed" || e.kind === "sessionOpened") void check();
      else if ((e.kind === "historyChanged" || e.kind === "balances") && waiting.some((w) => w[0].walletId === e.walletId)) void check();
    });
    const offLock = subscribeLockEnd(() => void check());
    const offShell = onShellToastGone(() => void check());
    return () => {
      live = false;
      offLock();
      offShell();
      offReceived();
      void offEvents.then((off) => off());
    };
  }, [locked, b]);
  return null;
}

/** Whether `el` is on screen for someone: connected, and with no `inert` ancestor (the shell is inert
 * behind a sheet, a dialog, onboarding; a lock unmounts it). It follows the attribute as it changes. */
function useExposed(el: HTMLElement | null): boolean {
  const [exposed, setExposed] = useState(false);
  useEffect(() => {
    if (!el) {
      setExposed(false);
      return;
    }
    const check = () => setExposed(exposedNow(el));
    check();
    const watch = new MutationObserver(check);
    watch.observe(document.documentElement, { attributes: true, attributeFilter: ["inert"], subtree: true });
    return () => watch.disconnect();
  }, [el]);
  return exposed;
}

/** The bell's "Payments": what arrived since the app opened, the ones not seen before marked new.
 * Opening it marks them seen. Nothing shows while none came. */
export function ReceivedSection({ walletId, network, limit, onOpen }: { walletId: string; network: NetworkInfo; limit?: number; onOpen: (txid: string) => void }) {
  const t = useT();
  const payments = useReceived(walletId);
  const shown = useDisplay(network);
  const discreet = useUi((s) => s.discreet);
  const titleId = useId();
  const backend = useBackend();
  const { locale } = backend;
  const now = backend.now();
  // The payments seen before the view opened: any other, including one that arrives while it is
  // open, is marked new until the view closes. A kept page that shows again opens again.
  const readIds = () => new Set(payments.filter((p) => p.read).map((p) => p.id));
  const [seen, setSeen] = useState<ReadonlySet<string>>(readIds);
  const latestRead = useRef(readIds);
  latestRead.current = readIds;
  const opened = useRef(false);
  useLayoutEffect(() => {
    if (opened.current) setSeen(latestRead.current());
    opened.current = true;
  }, []);
  const rows: readonly ReceivedPayment[] = limit ? payments.slice(0, limit) : payments;
  // A payment not yet locked or confirmed is only seen, and one that can no longer land is not received: each
  // row says which (read for the rows on show only).
  const reading = useSettled(walletId, rows.map((p) => p.txid));
  // Seen means shown, to someone: the rows on screen, with the wallet unlocked and no inert ancestor
  // (a transaction's sheet, a dialog). A locked window has no pages: the lock screen replaces them.
  const locked = useWalletGateClosed();
  const [section, setSection] = useState<HTMLElement | null>(null);
  const exposed = useExposed(section);
  const shownIds = rows.map((p) => p.id).join(",");
  useEffect(() => {
    // `exposed` re-runs this when a cover closes; what authorizes the marking is the DOM now, since a
    // row and a covering sheet can commit together, before the observer has told `exposed`.
    if (locked || !exposed || shownIds === "" || !exposedNow(section)) return;
    // A sheet that opens into the layer covers the shell one render after it mounts: ask again once
    // that has happened, so a row that committed with it is not marked read behind it.
    const ids = shownIds.split(",");
    const later = setTimeout(() => {
      if (exposedNow(section)) markReceivedRead(walletId, ids);
    }, 0);
    return () => clearTimeout(later);
  }, [walletId, locked, exposed, section, shownIds]);
  if (payments.length === 0) return null;
  return (
    <section ref={setSection} className="bell-section ph-section" aria-labelledby={titleId} data-testid="bell-payments">
      <h3 className="bell-section-title ph-group-title" id={titleId}>
        {t("notifications.section.payments")}
      </h3>
      <ul className="bell-rows ph-group">
        {rows.map((p) => {
          const fresh = !seen.has(p.id);
          return (
            <li key={p.id} className={fresh ? "bell-row is-new" : "bell-row"} data-testid="bell-payment" data-txid={p.txid}>
              <button type="button" className="bell-row-open" onClick={() => onOpen(p.txid)}>
                {fresh && <span className="bell-dot" aria-hidden="true" />}
                <span className="bell-row-text">
                  <span className="bell-row-title">{reading.settled.has(p.txid) ? receivedText(p.duffs, shown, discreet) : reading.dead.has(p.txid) ? deadText(p.duffs, shown, discreet) : seenText(p.duffs, shown, discreet)}</span>
                  <span className="bell-row-sub" title={detailDate(new Date(p.at), locale)}>{rowWhen(new Date(p.at), now, locale)}</span>
                </span>
              </button>
            </li>
          );
        })}
      </ul>
    </section>
  );
}
