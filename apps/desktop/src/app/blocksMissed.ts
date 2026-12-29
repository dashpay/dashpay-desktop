// `blocksMissed`: the engine found empty places in the stored block data at a start, and wallets
// are scanned again from there. A toast, once per network and run of the app: dw-app's notice
// memory outlives a reload of the window, as a network switch is. The engine may also send it
// before the renderer listens, so the boot reads that memory.

import type { RecentNotice } from "../api/generated/types";
import { showShellToast } from "../components/toast";
import { t } from "../i18n";

/** Three sentences, at a start: longer than a toast stays. */
const SECONDS = 8;
const SAID = "blocksMissed.";

const seen = new Set<string>();

function saidBefore(network: string): boolean {
  if (seen.has(network)) return true;
  seen.add(network);
  try {
    if (sessionStorage.getItem(SAID + network)) return true;
    sessionStorage.setItem(SAID + network, "1");
  } catch {
    // Without storage it can show again after a reload.
  }
  return false;
}

export function onBlocksMissed(network: string) {
  if (!saidBefore(network)) showShellToast(t("app.rescan.blocksMissed"), SECONDS);
}

/** The boot's read of `network`'s notice sent before the renderer listened. */
export function readBlocksMissed(recent: readonly RecentNotice[], network: string) {
  if (recent.some((n) => n.network === network && n.code === "blocksMissed")) onBlocksMissed(network);
}
