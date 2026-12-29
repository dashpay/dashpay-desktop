// A transaction's tax category: Income, Expense, Transfer in or Transfer out, as the phone wallets
// mark them for a tax export. The user's choice is stored with the transaction's private note in the
// wallet (`set_tx_tax_category`); without one, the default below follows from what the transaction
// did. Money that only moved between this wallet's own coins (mixing, a payment to yourself, a
// masternode's own transaction) is Internal: none of the four applies unless the user picks one.
// Money moved to the wallet's own Platform identity, Platform address or Shielded balance is a
// Transfer out, not an Expense: it still belongs to the user.

import { useQuery } from "@tanstack/react-query";
import type { TaxCategoryName, TxNote, TxRow } from "../api/generated/types";
import { useBackend } from "../api/queries";
import { t } from "../i18n";
import { importLegacyNotes } from "./notes";

/** What the filters and the details show: a stored or default category, or Internal. */
export type TaxClass = TaxCategoryName | "internal";

export const TAX_CATEGORIES: readonly TaxCategoryName[] = ["income", "expense", "transferIn", "transferOut"];

/** The category a transaction gets when the user has not chosen one. */
export function defaultTaxClass(row: Pick<TxRow, "txType" | "amount" | "ownMove">): TaxClass {
  // A move between the wallet's own balances, or into its own identity, as the engine says: neither income
  // nor spending.
  if (row.ownMove === true) return "internal";
  switch (row.txType) {
    case "generated":
    case "recvWithAddress":
    case "recvFromOther":
    case "recvWithCoinJoin":
    case "dustReceive":
      return "income";
    case "sendToAddress":
    case "sendToOther":
    case "coinJoinSend":
    case "dataTransaction":
      return "expense";
    case "sendToSelf":
    case "coinJoinMixing":
    case "coinJoinCollateralPayment":
    case "coinJoinMakeCollaterals":
    case "coinJoinCreateDenominations":
    case "masternodeRegistration":
    case "masternodeUpdate":
      return "internal";
    case "assetLock":
      return "transferOut";
    case "platformTransfer":
      return row.amount >= 0 ? "transferIn" : "transferOut";
    case "other":
      return row.amount >= 0 ? "income" : "expense";
  }
}

/** The category that applies: the user's, else the default. */
export const taxClassOf = (row: Pick<TxRow, "txType" | "amount" | "txid">, notes: ReadonlyMap<string, TxNote> | undefined): TaxClass =>
  notes?.get(row.txid)?.category ?? defaultTaxClass(row);

export function taxClassTitle(c: TaxClass): string {
  switch (c) {
    case "income":
      return t("activity.tax.income");
    case "expense":
      return t("activity.tax.expense");
    case "transferIn":
      return t("activity.tax.transferIn");
    case "transferOut":
      return t("activity.tax.transferOut");
    case "internal":
      return t("activity.tax.internal");
  }
}

export const txNotesKey = (walletId: string) => ["txNotes", walletId] as const;

/** Wallets whose web-view notes this session already tried to move in (history/notes.ts). */
const moved = new Set<string>();

/** The wallet's notes and categories by txid. The first read in a session first moves the web view's
 * old notes in, each only once the wallet's history on this network lists its transaction. */
export function useTxNotes(walletId: string) {
  const b = useBackend();
  return useQuery({
    queryKey: txNotesKey(walletId),
    queryFn: async () => {
      if (!moved.has(walletId)) {
        moved.add(walletId);
        await importLegacyNotes(b, walletId, (txid) => b.txDetail(walletId, txid).then(() => true)).catch(() => moved.delete(walletId));
      }
      return new Map((await b.txNotes(walletId)).map((n) => [n.txid, n] as const));
    },
  });
}
