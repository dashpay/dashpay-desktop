import { useSyncExternalStore } from "react";
import { currentLanguage, regionLocale, useT } from "../../i18n";
import { ANYWHERE, SUPPORTED_COUNTRIES } from "./model";

const COUNTRY_KEY = "dw.giftCards.country";
const supported = (code: string | null | undefined): string | null => SUPPORTED_COUNTRIES.find((c) => c.code === code)?.code ?? null;

function keptCountry(): string | null {
  try {
    return supported(localStorage.getItem(COUNTRY_KEY));
  } catch {
    return null;
  }
}

function regionCountry(): string | null {
  try {
    return supported(new Intl.Locale(regionLocale() ?? "en-US").region);
  } catch {
    return null;
  }
}

let country: string | null = null;
const countryWatchers = new Set<() => void>();

/** The country whose gift cards Stores lists: the one last chosen in the Stores filters, else the
 * system's region where a seller sells there, else the US. */
export const giftCountry = (): string => (country ??= keptCountry() ?? regionCountry() ?? "US");

export function setGiftCountry(code: string) {
  if (code === giftCountry()) return;
  country = code;
  try {
    localStorage.setItem(COUNTRY_KEY, code);
  } catch {
    // Without storage the choice holds for the run.
  }
  for (const w of countryWatchers) w();
}

export function useGiftCountry(): string {
  return useSyncExternalStore(
    (w) => {
      countryWatchers.add(w);
      return () => void countryWatchers.delete(w);
    },
    giftCountry,
    giftCountry,
  );
}

/** A country's name in the app's language, else in English; `null` for one the app doesn't know. */
export function countryName(code: string, language: string): string | null {
  const known = SUPPORTED_COUNTRIES.find((c) => c.code === code);
  if (!known) return null;
  try {
    return new Intl.DisplayNames([language], { type: "region", fallback: "none" }).of(code) ?? known.name;
  } catch {
    return known.name;
  }
}

/** Names where a card works: its country, or "Worldwide". */
export function useCardCountryName(): (code: string | null) => string | null {
  const t = useT();
  return (code) => (code === null ? null : code === ANYWHERE ? t("giftCards.worldwide") : countryName(code, currentLanguage().tag));
}
