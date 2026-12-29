import { useKeyless } from "../api/queries";
import { t } from "../i18n";

/** Why what the wallet's keys must sign is off: they are not on this device. `null` with them, or on a Trezor. */
export const useKeysFirst = (walletId: string): string | null => (useKeyless(walletId) ? t("home.keysFirst") : null);
