// The Platform addresses' own funds paths a build can keep off on a network (the engine's flag
// `platform_address_sends`, `platform.feature_off` with that feature): a send or move from the
// addresses and the Platform receive address. This version has them on everywhere, so the balance's
// `sendsOff` is what says otherwise. What finishes, exits or retries a move made earlier stays offered.
// Plain TypeScript over the generated types.

import { isAppError } from "../api/backend";
import type { NetworkInfo, PlatformAddressBalance, UiSettings } from "../api/generated/types";
import { t } from "../i18n";
import { experimentalOverride } from "../settings/experimental";

/** The engine's feature name for the flag (`platform.feature_off{feature}`, `sendsOff`). */
export const PLATFORM_ADDRESS_SENDS = "platform_address_sends";

/** Whether the flag holds the paths off: the balance's `sendsOff`, once it is read. */
export function addressSendsOff(balance: PlatformAddressBalance | null | undefined): boolean {
  return balance?.sendsOff === PLATFORM_ADDRESS_SENDS;
}

/** Whether Platform address sends were disabled via Settings (rather than a build-time mainnet default). */
export function platformAddressSendsDisabledInSettings(prefs: UiSettings, network: Pick<NetworkInfo, "dirName" | "kind">): boolean {
  return experimentalOverride(prefs, network.dirName, "platformAddressSends") === false || network.kind !== "mainnet";
}

/** The engine refused a call by the flag. */
export function isAddressSendsOff(e: unknown): boolean {
  return isAppError(e) && e.code === "platform.feature_off" && e.data?.kind === "feature" && e.data.feature === PLATFORM_ADDRESS_SENDS;
}

export const MAINNET_OFF_COPY = {
  /** Platform → Dash wallet and a payment from Platform, in place of their controls. */
  get moveAndSend() {
    return t("transfer.platform.mainnetOff");
  },
  /** `moveAndSend` while the addresses hold `amount`. */
  held(amount: string) {
    return t("transfer.platform.mainnetHeld", { amount });
  },
  /** While `count` payments or moves made earlier hold the addresses, in place of `moveAndSend` and `held`. */
  heldExit(count: number) {
    return count > 1 ? t("transfer.platform.mainnetHeldExitSeveral", { count: String(count) }) : t("transfer.platform.mainnetHeldExit");
  },
  /** After `heldExit` while the addresses outside the hold hold `rest`. */
  heldExitRest(rest: string) {
    return t("transfer.platform.mainnetHeldExitRest", { rest });
  },
  /** Beside the Platform pool where it can't be reached. */
  get chip() {
    return t("transfer.platform.mainnetOffChip");
  },
  /** Receive ▸ Platform, in place of the address, its QR code and Copy. */
  get receive() {
    return t("receive.platform.mainnetOff");
  },
  /** The engine's refusal, should a screen still reach it. */
  get refused() {
    return t("platform.mainnetSendOff");
  },
};
