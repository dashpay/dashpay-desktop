import { useEffect } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { Backend } from "../../api/backend";
import type { CtxPaymentRetry } from "../../api/generated/types";
import { useBackend, useLockStatus } from "../../api/queries";
import { useUi } from "../../app/ui";

const FIRST_BACKOFF_MS = 30_000;
const MAX_BACKOFF_MS = 30 * 60_000;
const MIN_WAIT_MS = 1_000;
const MAX_TIMER_MS = 2_147_483_647;

/** How long until the wallet's CTX `Payment`s are posted again after `answer` (none: the call
 * failed), `failures` failed calls in a row; none when nothing is left to post. */
export function nextDelay(answer: CtxPaymentRetry | null, failures: number, nowMs: number): number | null {
  if (answer === null || answer.failed) return Math.min(FIRST_BACKOFF_MS * 2 ** Math.max(0, failures - 1), MAX_BACKOFF_MS);
  if (answer.nextAt === null) return null;
  return Math.min(Math.max(answer.nextAt * 1000 - nowMs, MIN_WAIT_MS), MAX_TIMER_MS);
}

export interface RetryTarget {
  walletId: string;
  networkDir: string;
}

/** The page whose showing again (a phone app resumed) posts a due `Payment` at once. */
export type RetryPage = Pick<Document, "addEventListener" | "removeEventListener" | "visibilityState">;

interface Run extends RetryTarget {
  b: Pick<Backend, "ctxGiftCardPostDue">;
  onHandled: () => void;
  page: RetryPage | undefined;
  timer?: ReturnType<typeof setTimeout>;
  dueAt: number | null;
  inFlight: boolean;
  failures: number;
  stopped: boolean;
}

let current: Run | null = null;

function call(run: Run) {
  if (run.stopped || run.inFlight) return;
  clearTimeout(run.timer);
  run.timer = undefined;
  run.dueAt = null;
  run.inFlight = true;
  void run.b
    .ctxGiftCardPostDue(run.walletId)
    .then(
      (answer) => answer,
      () => null,
    )
    .then((answer) => {
      run.inFlight = false;
      if (run.stopped) return;
      const stillDue = answer !== null && answer.nextAt !== null && answer.nextAt * 1000 <= Date.now();
      run.failures = answer === null || answer.failed || stillDue ? run.failures + 1 : 0;
      const delay = nextDelay(answer && stillDue ? { ...answer, failed: true } : answer, run.failures, Date.now());
      if (delay !== null) {
        run.dueAt = Date.now() + delay;
        run.timer = setTimeout(() => call(run), delay);
      }
      if (answer && answer.handled > 0) run.onHandled();
    });
}

function onVisible() {
  if (!current || current.page?.visibilityState !== "visible" || current.dueAt === null) return;
  if (Date.now() >= current.dueAt) call(current);
}

/** Runs the CTX `Payment` retry for `target` (none: stops it): posts the due ones now (dw-app
 * contacts nothing when none is due), then again when the next is due, backing off after a
 * failure, until none is left. A page shown again past the due time (a phone app resumed) posts
 * at once. `onHandled` runs when CTX was read for a due one. */
export function syncCtxPaymentRetry(
  b: Pick<Backend, "ctxGiftCardPostDue">,
  target: RetryTarget | null,
  onHandled: () => void = () => undefined,
  page: RetryPage | undefined = globalThis.document,
) {
  if (current && target && current.walletId === target.walletId && current.networkDir === target.networkDir && current.b === b) return;
  if (current) {
    current.stopped = true;
    clearTimeout(current.timer);
    current.page?.removeEventListener("visibilitychange", onVisible);
    current = null;
  }
  if (!target) return;
  current = { ...target, b, onHandled, page, dueAt: null, inFlight: false, failures: 0, stopped: false };
  page?.addEventListener("visibilitychange", onVisible);
  call(current);
}

/** Posts the wallet's due CTX `Payment`s now, when its retry runs (after the order list was read,
 * or My gift cards shown: a sign-in since resumes it). Backing off after a failure, it waits: a
 * refreshed list never makes it try sooner. */
export function kickCtxPaymentRetry(walletId: string, networkDir: string) {
  if (!current || current.walletId !== walletId || current.networkDir !== networkDir) return;
  if (current.failures > 0 && current.dueAt !== null && Date.now() < current.dueAt) return;
  call(current);
}

/** What the retry runs for: the selected wallet on its network, while it is open and CTX is on there. */
export function retryTarget(walletId: string | undefined, networkDir: string, ctxOn: boolean, lockState: string | undefined): RetryTarget | null {
  const open = lockState === "unlocked" || lockState === "unencrypted";
  return walletId && ctxOn && open ? { walletId, networkDir } : null;
}

/** While the wallet is open and CTX is on for its network, keeps its CTX `Payment`s posted on time.
 * Locking, another wallet or network, or CTX turned off stops it. */
export function useCtxPaymentRetry(walletId: string | undefined, networkDir: string) {
  const b = useBackend();
  const client = useQueryClient();
  const enabled = useUi((s) => s.prefs.ctxGiftCardsNetworks.includes(networkDir));
  const state = useLockStatus().data?.state;
  const target = retryTarget(walletId, networkDir, enabled, state);
  const targetWallet = target?.walletId;
  useEffect(() => {
    if (!targetWallet) return;
    syncCtxPaymentRetry(b, { walletId: targetWallet, networkDir }, () => {
      void client.invalidateQueries({ queryKey: ["ctxGiftCards", targetWallet, "orders"] });
      void client.invalidateQueries({ queryKey: ["ctxGiftCards", targetWallet, "detail"] });
    });
    return () => syncCtxPaymentRetry(b, null);
  }, [b, client, targetWallet, networkDir]);
}
