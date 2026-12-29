import type { WalletSummary } from "../api/generated/types";

/** Whether a recovery phrase does not bring all of a wallet back: it has none, keys were added, or addresses came from
 * an old Dash Core file. What a closed wallet's row does not know (`null`) is not counted. */
export const needsItsKeys = (w: { watchOnly: WalletSummary["watchOnly"]; hasMnemonic: boolean | null; legacyIssued: boolean | null }): boolean =>
  !w.watchOnly && (w.hasMnemonic === false || w.legacyIssued === true);
