import { useQueries } from "@tanstack/react-query";
import type { DexOrder, NetworkInfo } from "../api/generated/types";
import { dexOrdersQuery, useBackend } from "../api/queries";
import { CopyDashButton } from "../components/copy";
import { t, useT } from "../i18n";
import { removeQuestionKey } from "../settings/wallets";
import { ACTIVE_STATUSES, sellUnconfirmed } from "./expiry";
import { dexOrderSides } from "./link";

/** A provider doesn't say what became of a failed swap's money: it is asked about for a while. */
const FAILED_KEPT_SECS = 30 * 86_400;

/** Whether `order` may still pay out or be refunded, by its status as last read (only the Swap page asks the
 * provider). So a purchase past its deposit window counts until the provider said nobody paid it. */
export const swapUnfinished = (order: DexOrder, nowSec: number): boolean =>
  ACTIVE_STATUSES.has(order.status) || sellUnconfirmed(order) || (order.status === "failed" && nowSec - order.updatedAt < FAILED_KEPT_SECS);

/** What to keep of a swap whose wallet goes: enough to follow it, or to ask its provider about it. */
export function swapDetails(order: DexOrder): string {
  const coin = order.symbol === order.chain ? order.symbol : `${order.symbol} (${order.chain})`;
  const rows: [string, string | null][] = [
    [t("dex.history.rowLabel"), dexOrderSides({ ...order, symbol: coin }).join(" → ")],
    [t("components.history.date"), `${new Date(order.createdAt * 1000).toISOString().slice(0, 16).replace("T", " ")} UTC`],
    [t("dex.order.provider"), order.provider === "near" ? t("dex.route.near") : t("dex.route.maya")],
    [t("dex.order.deposit"), order.depositAddress],
    [t("dex.order.memo"), order.depositMemo],
    [t("dex.order.dashTx"), order.dashTxid],
    [t("dex.order.outboundTx"), order.outboundTxHash],
    [t("dex.order.destination"), order.toAddress],
    [t("dex.order.refund"), order.refundAddress],
    [t("dex.order.openExplorer"), order.explorerUrl],
  ];
  return rows.flatMap(([label, value]) => (value ? [`${label}: ${value}`] : [])).join("\n");
}

type Removed = { walletId: string } & Parameters<typeof removeQuestionKey>[0];

export interface Unfinished {
  swaps: readonly DexOrder[];
  /** The wallets that have them. */
  wallets: readonly Removed[];
}

/** The unfinished swaps of `wallets`; those of a closed wallet can't be read. */
export function useUnfinishedSwaps(wallets: readonly Removed[], network: NetworkInfo): Unfinished {
  const backend = useBackend();
  const enabled = network.kind === "mainnet";
  const reads = useQueries({ queries: wallets.map((w) => ({ ...dexOrdersQuery(backend, w.walletId), enabled })) });
  const now = Math.floor(Date.now() / 1000);
  const own = reads.map((read) => (read.data ?? []).filter((order) => swapUnfinished(order, now)));
  return { swaps: own.flat(), wallets: wallets.filter((_, i) => own[i].length > 0) };
}

/** What reaches Dash that arrives after the removal, by the Remove question the wallet gets: the two say
 * the same way back. A wallet that only watches needs nothing here. */
const REACH = {
  "settings.wallets.removeQuestion": "dex.unfinished.needsPhrase",
  "settings.wallets.removeBackupQuestion": "dex.unfinished.needsBackup",
  "settings.wallets.removePhraseOnlyQuestion": "dex.unfinished.needsPhraseOnly",
  "settings.wallets.removeKeysOnlyQuestion": "dex.unfinished.needsKeysOnly",
  "settings.wallets.removeUnknownOnlyQuestion": "dex.unfinished.needsPhraseOrKeys",
  "settings.wallets.removeWatchOnlyQuestion": null,
  "settings.wallets.removeTrezorQuestion": null,
} as const satisfies Record<ReturnType<typeof removeQuestionKey>, string | null>;

/** The sentence for `wallets` together. `phraseOnly`: as for their Remove question (`usePhraseOnly`). */
export function reachKey(wallets: readonly Removed[], phraseOnly: boolean) {
  const keys = [...new Set(wallets.map((w) => REACH[removeQuestionKey(w, phraseOnly)]))].filter((key) => key !== null);
  if (keys.length < 2) return keys[0] ?? null;
  return phraseOnly ? "dex.unfinished.needsPhraseOrKeys" : "dex.unfinished.needsBackup";
}

/** Before a wallet goes with its swaps: what goes with it, and a way to keep it. */
export function UnfinishedSwaps({ unfinished: { swaps, wallets }, phraseOnly }: { unfinished: Unfinished; phraseOnly: boolean }) {
  const t = useT();
  if (swaps.length === 0) return null;
  const reach = reachKey(wallets, phraseOnly);
  return (
    <div className="unfinished-swaps" data-testid="unfinished-swaps">
      <p className="field-hint">
        {t("dex.unfinished.goes", { count: swaps.length })}
        {reach && ` ${t(reach)}`}
      </p>
      <CopyDashButton type="button" variant="tintedBlue" size="small" data-testid="unfinished-swaps-copy" text={swaps.map(swapDetails).join("\n\n")}>
        {t("dex.unfinished.copy")}
      </CopyDashButton>
    </div>
  );
}
