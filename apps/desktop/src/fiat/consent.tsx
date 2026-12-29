// Prices in local currency are on by default and nothing asks first (the owner's call, wave 4).
// dw-engine makes no rates request until `disclosed` is saved (rates/types.rs `RatesSettings`,
// rates/state.rs `RatesOff::NotDisclosed`), so the renderer saves the default once per install,
// once a wallet is open on a network that shows prices by default: Mainnet, and Testnet on a phone
// (Mainnet's price, display only). The switch, the currency and where prices come from stay in
// Settings ▸ General.
//
// "Once" outlives rates.json: the engine deletes that file when it cannot save an Off, and reads a
// missing or unreadable file as never disclosed. A local mark keeps that from turning a user's Off
// back on; without storage the default is never applied, and prices stay off until turned on.

import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import type { NetworkInfo, RatesSettings } from "../api/generated/types";
import { keys, useBackend } from "../api/queries";
import { device } from "../app/device";
import { firstCurrency } from "../format/fiat";
import { pricedNetwork, useRates } from "./rates";

const APPLIED_KEY = "dashwallet.prices.default-applied";

type Store = Pick<Storage, "getItem" | "setItem">;

/** The networks whose prices show without the user turning them on. */
const showsByDefault = (network: NetworkInfo) => network.kind === "mainnet" || (pricedNetwork(network.kind) && device.info.mobile);

/** Whether the default may still be saved: not once it was applied or the user chose, and never
 * without storage. */
export function defaultPending(settings: RatesSettings, store: Store | null): boolean {
  if (!store) return false;
  try {
    const applied = store.getItem(APPLIED_KEY) !== null;
    if (settings.disclosed && !applied) store.setItem(APPLIED_KEY, "1");
    return !settings.disclosed && settings.enabled && !applied;
  } catch {
    return false;
  }
}

/** Whether `settings` say what prices will be: not while the default is still to be saved on a
 * network that shows prices by default (they read Off for that moment, then On). */
export function pricesSettled(settings: RatesSettings, network: NetworkInfo): boolean {
  return !(showsByDefault(network) && defaultPending(settings, localStore()));
}

/** A fresh install's state, for the fixture backend's new world on each load. */
export function forgetPricesDefault() {
  try {
    localStore()?.removeItem(APPLIED_KEY);
  } catch {
    // Nothing kept, nothing to forget.
  }
}

function localStore(): (Store & Pick<Storage, "removeItem">) | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage;
  } catch {
    return null;
  }
}

/** Saves prices on (the default) where they were never set: called once, by the shell, with
 * `walletOpen` once a wallet is open (nothing is asked for before there is one). */
export function useRatesDefault(network: NetworkInfo, walletOpen: boolean) {
  const b = useBackend();
  const client = useQueryClient();
  const settings = useRates().data?.settings;
  // Read (and marked once disclosed) on every network, so an Off chosen anywhere is kept everywhere.
  const pending = !!settings && defaultPending(settings, localStore());
  const due = pending && walletOpen && showsByDefault(network);
  const saved = useRef(false);
  useEffect(() => {
    if (!due || !settings || saved.current) return;
    saved.current = true;
    void b
      .setRatesSettings({ enabled: true, disclosed: true, currency: firstCurrency(settings.currency, b.regionLocale) })
      .then(() => localStore()?.setItem(APPLIED_KEY, "1"))
      .catch(() => undefined)
      .then(() => client.invalidateQueries({ queryKey: keys.ratesAll }));
  }, [due, settings, b, client]);
}
