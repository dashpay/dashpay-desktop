// Which outside services the user agreed to on this device: Swap's two (NEAR Intents and Maya
// Protocol, always asked together) and each gift card seller. Until then nothing is sent to one: the
// screens ask first (screens/services/ServicesSheet.tsx), naming it, and `asks` refuses every call
// that would reach it. A seller added later, or turned on later, is asked about then.

import { useSyncExternalStore } from "react";
import type { AppError } from "../api/generated/types";

export type Service = "swap" | "ctx" | "piggy" | "bitrefill" | "cardsrelay";

/** CardsRelay is asked about again: a yes from before it was told the country (1.0.1-rc.4) didn't cover that. */
const key = (service: Service) => `dw.services.agreed.${service}${service === "cardsrelay" ? ".country" : ""}`;
const refusedKey = (net: string) => `dw.services.refused.${net}`;
/** What this run knows, whether or not storage keeps it. */
const kept = new Map<string, string>();
const listeners = new Set<() => void>();

function read(name: string): string | null {
  try {
    return kept.get(name) ?? localStorage.getItem(name);
  } catch {
    return null;
  }
}

function write(name: string, value: string) {
  kept.set(name, value);
  try {
    localStorage.setItem(name, value);
  } catch {
    // Without storage it is asked again on the next start.
  }
  for (const l of listeners) l();
}

export const serviceAgreed = (service: Service) => read(key(service)) === "1";
export const agreeToServices = (services: readonly Service[]) => services.forEach((s) => write(key(s), "1"));

/** Whether Stores asked by itself on `net` and got a no: then only pressing something asks again,
 * until the sellers are changed in Settings. */
export const sellersRefused = (net: string) => read(refusedKey(net)) === "1";
export const setSellersRefused = (net: string, refused: boolean) => write(refusedKey(net), refused ? "1" : "0");

export function useServiceAgreed(service: Service): boolean {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => void listeners.delete(l);
    },
    () => serviceAgreed(service),
  );
}

/** `call`, refused before it leaves the page until the user agreed to `service`. */
export function asks<A extends unknown[], T>(service: Service, call: (...args: A) => Promise<T>): (...args: A) => Promise<T> {
  return (...args) =>
    serviceAgreed(service) ? call(...args) : Promise.reject({ code: "invalid_argument", message: "Agree to this service first.", data: null } satisfies AppError);
}
