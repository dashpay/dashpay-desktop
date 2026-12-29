// "Wait for Wi-Fi?" before a phone downloads a large part of the chain: a reset of the chain data, an import in
// Settings. A restore on the first screens asks the same (onboarding/onboarding.ts). dw-app keeps the answer
// (`sync_owner`).

import type { Backend } from "../api/backend";
import type { WifiAnswer } from "../api/generated/types";
import { walletGateClosed } from "../api/lockGate";
import { t } from "../i18n";
import { scanDownload } from "../onboarding/birthHeight";
import { failureText } from "../onboarding/model";
import { device } from "./device";

/** A download worth asking about on a connection that may charge for data. */
export const LARGE_DOWNLOAD = 100e6;

export type Download = "now" | "wait";

/** The answer could not be stored, so what it was given for did not begin. */
export class AnswerNotKept extends Error {}

/** Why `importAfterQuestion` ended in an error. */
export const downloadFailureText = (e: unknown, other: (e: unknown) => string = failureText): string => (e instanceof AnswerNotKept ? t("onboarding.download.notKept") : other(e));

let pending: { bytes: number; holds: boolean; done: (answer: Download | null) => void } | null = null;
const listeners = new Set<() => void>();

function set(next: typeof pending) {
  pending = next;
  for (const listener of listeners) listener();
}

/** The question on screen (components/DownloadQuestion.tsx), if any. */
export const pendingDownload = () => pending?.bytes ?? null;
/** Its wallets can't send from the Dash balance until it is done. */
export const pendingHolds = () => pending?.holds ?? false;
export const watchDownload = (listener: () => void) => {
  listeners.add(listener);
  return () => void listeners.delete(listener);
};

/** `null`: closed without an answer. */
export function answerPending(answer: Download | null) {
  const asked = pending;
  set(null);
  asked?.done(answer);
}

function ask(bytes: number, holds: boolean): Promise<Download | null> {
  answerPending(null);
  // It locked while the connection was read: as closed, so nothing typed waits behind the lock.
  if (walletGateClosed()) return Promise.resolve(null);
  return new Promise((done) => set({ bytes, holds, done }));
}

export type DownloadApi = Partial<Pick<Backend, "activeNetwork" | "answerWifi" | "wifiImportEnded" | "syncWait" | "now">>;

/** Asks a phone before a download from block `height` on that is large, over a connection that may charge for it.
 * `null`: nothing to ask. Without a connection it waits unasked, as the next one may charge. `stored`: the block
 * from which on they are there already. `holds`: wallets that are there have their Dash held until it is done, so
 * the question says that, and is asked without a connection too. */
export async function askDownload(api: DownloadApi, { height = 0, stored, holds = false }: { height?: number; stored?: number; holds?: boolean } = {}): Promise<WifiAnswer | "closed" | null> {
  if (!device.info.mobile || !api.answerWifi) return null;
  const [network, wait, metered] = await Promise.all([api.activeNetwork?.().catch(() => null), api.syncWait?.().catch(() => null), device.metered()]);
  // It waits already, for this download too.
  if (!network || wait?.waits || metered === false) return null;
  const from = (block: number) => scanDownload(block, network.kind, api.now?.() ?? new Date());
  const bytes = from(height) - (stored === undefined ? 0 : from(stored));
  if (bytes < LARGE_DOWNLOAD) return null;
  const answer = metered === null && !holds ? "wait" : await ask(bytes, holds);
  return answer === null ? "closed" : answer === "wait" ? "wait" : "downloadNow";
}

/** Runs an import, after the question where a phone asks one, with the answer stored before it. `go` says whether it
 * added a wallet; the answer goes if not. `false`: the question was closed and nothing ran. */
export async function importAfterQuestion(api: DownloadApi, go: () => Promise<boolean>): Promise<boolean> {
  const answer = await askDownload(api);
  if (answer === "closed") return false;
  let number: number | null = null;
  if (answer !== null)
    number = await api.answerWifi!(answer, true).catch(() => {
      throw new AnswerNotKept();
    });
  let added = false;
  try {
    added = await go();
  } finally {
    if (number !== null) void api.wifiImportEnded?.(number, !added).catch(() => null);
  }
  return true;
}
