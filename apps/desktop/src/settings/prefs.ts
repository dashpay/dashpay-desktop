// The display settings dw-app keeps in `<data root>/settings.json` (U-04 D2), as the renderer
// holds them: in the ui store (`UiState.prefs`), read once at launch and saved through
// `set_ui_settings`. `--theme` wins over the saved appearance for the run (D3), and "Hide
// balances when the app starts" turns discreet mode on at launch (D14).

import type { Backend } from "../api/backend";
import type { LaunchInfo, UiSettings } from "../api/generated/types";
import { DEFAULT_PREFS, ui } from "../app/ui";
import { setGiftCardsDecided } from "../explore/removed";
import { languageReady, resolveLanguage } from "../i18n";
import { sellersRefused, setSellersRefused } from "../services/agreed";

/** The per-network gift card provider lists: a change to one is a choice Spend & buy keeps. */
const GIFT_KEYS = ["giftCardsNetworks", "ctxGiftCardsNetworks", "bitrefillGiftCardsNetworks", "cardsrelayGiftCardsNetworks"] as const;
const changedNetworks = (a: string[], b: string[]) => [...a.filter((n) => !b.includes(n)), ...b.filter((n) => !a.includes(n))];

/** Reads the saved settings at launch; an engine that cannot answer leaves the defaults. */
export async function loadPrefs(backend: Backend, launch: LaunchInfo) {
  const prefs = await backend.uiSettings().catch(() => DEFAULT_PREFS);
  ui.set({ prefs, theme: launch.theme ?? prefs.theme, discreet: prefs.autohideBalance });
}

/** The changes a screen shows while their save is out (D36): a control shows what was chosen, not
 * what dw-app last wrote. When a save settles, its keys leave the overlay unless a later change
 * of the same key is still out. */
export function settledPending(pending: Partial<UiSettings>, patch: Partial<UiSettings>): Partial<UiSettings> {
  const next = { ...pending };
  for (const key of Object.keys(patch) as (keyof UiSettings)[]) if (next[key] === patch[key]) delete next[key];
  return next;
}

/** The settings the latest save asked for, until dw-app has answered it: a change made meanwhile
 * builds on it, not on the store, so it does not write the earlier change back. */
let wanted: UiSettings | null = null;
/** Saves are written one at a time, in the order they were made. */
let writes: Promise<unknown> = Promise.resolve();

/** Settles once every save made so far has been answered (a page about to boot again waits). */
export const prefsWritten = (): Promise<unknown> => writes;

/** Saves `patch` over the current settings; the store changes once dw-app has written them. */
export function savePrefs(backend: Backend, launch: LaunchInfo, patch: Partial<UiSettings>): Promise<UiSettings> {
  const base = wanted ?? ui.get().prefs;
  const next = { ...base, ...patch };
  const decided = GIFT_KEYS.flatMap((key) => changedNetworks(base[key], next[key]));
  wanted = next;
  const write = writes.then(async () => {
    const prefs = await backend.setUiSettings(next);
    // Its texts first, so a language just chosen never shows in English.
    if ("language" in patch) await languageReady(resolveLanguage(prefs.language));
    return prefs;
  });
  writes = write.catch(() => undefined);
  const settled = () => {
    if (wanted === next) wanted = null;
  };
  return write.then(
    (prefs) => {
      settled();
      for (const net of decided) {
        setGiftCardsDecided(net);
        if (sellersRefused(net)) setSellersRefused(net, false);
      }
      ui.set({ prefs, theme: launch.theme ?? prefs.theme });
      return prefs;
    },
    (e: unknown) => {
      settled();
      throw e;
    },
  );
}
