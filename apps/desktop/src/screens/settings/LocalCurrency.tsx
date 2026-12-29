// Settings ▸ General ▸ Local currency, on a phone Settings ▸ Local currency (MP-01, rates-engine §1–2): the one switch, the currency
// picker (CTX's local currencies with their names and prices) and the price status when it
// matters (prices update by themselves). Prices are on by default (fiat/consent.tsx); where they
// come from is behind the switch's ⓘ.

import { useQueryClient } from "@tanstack/react-query";
import { useId, useState } from "react";
import type { CurrencyRate, RatesSettings } from "../../api/generated/types";
import { keys, useBackend } from "../../api/queries";
import { FoldOnPhone, SheetSearch, SwitchRow } from "../../components/adaptive";
import { useCompact } from "../../app/layout";
import { device } from "../../app/device";
import { InfoTip } from "../../components/InfoTip";
import { ratesStatusText, useRateCurrencies, useRates } from "../../fiat/rates";
import { currencyMark } from "../../format/currencies";
import { currencyName, fiatText, firstCurrency, isLocalCurrency, localeCurrency } from "../../format/fiat";
import { useT } from "../../i18n";
import { failureText } from "../../onboarding/model";
import { Hint, Problem, SettingsCard } from "./parts";

export function LocalCurrencyCard() {
  const t = useT();
  const b = useBackend();
  const client = useQueryClient();
  const rates = useRates();
  const view = rates.data;
  const on = !!view && view.settings.enabled && view.settings.disclosed;
  const currencies = useRateCurrencies(on);
  const [problem, setProblem] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  if (!view) return null;

  const save = async (patch: Partial<RatesSettings>) => {
    setProblem(null);
    setBusy(true);
    try {
      await b.setRatesSettings({ ...view.settings, ...patch });
    } catch (e) {
      setProblem(failureText(e));
    } finally {
      setBusy(false);
      await client.invalidateQueries({ queryKey: keys.ratesAll });
    }
  };
  const status = ratesStatusText(view, b.locale);
  return (
    <SettingsCard title={t("settings.currency.title")} testId="settings-currency">
      <SwitchRow
        icon="cash"
        tone="green"
        data-testid="settings-currency-on"
        aria-label={t("settings.currency.switchLabel")}
        checked={on}
        disabled={busy}
        // On: a first currency comes from the system region.
        onChange={(e) =>
          void save(e.target.checked ? { enabled: true, disclosed: true, currency: firstCurrency(view.settings.currency, b.regionLocale) } : { enabled: false })
        }
      >
        {t("settings.currency.switchLabel")}{" "}
        <InfoTip label={t("common.privacy")} title={t("common.privacy")} testId="settings-currency-privacy">
          <p className="sheet-text">{t("rates.disclosure")}</p>
        </InfoTip>
      </SwitchRow>
      {on && (
        <FoldOnPhone title={t("settings.currency.row")} value={view.settings.currency ?? undefined} icon="currency" tone="blue" testId="settings-currency-fold">
          {(close) => (
            <CurrencyPicker
              rows={currencies.data ?? []}
              chosen={view.settings.currency}
              busy={busy}
              onPick={(code) => {
                close();
                void save({ currency: code });
              }}
            />
          )}
        </FoldOnPhone>
      )}
      {on && status && (
        <div className="settings-row settings-currency-status">
          <span className="field-hint" data-testid="settings-currency-status">
            {status}
          </span>
        </div>
      )}
      <Problem text={problem} testId="settings-currency-problem" />
    </SettingsCard>
  );
}

/** A search finds a currency by its code, its name in the app's language or its English name, accents ignored. */
function matchesCurrency(r: { code: string; name: string }, q: string): boolean {
  if (!q) return true;
  const fold = (text: string) => text.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
  const query = fold(q);
  return [r.code, r.name, currencyName(r.code, "en")].some((text) => fold(text).includes(query));
}

/** The few most people pick: the device region's currency, the chosen one, then USD, EUR and GBP, once each,
 * those the list has. */
export function commonCurrencies<R extends { code: string }>(list: R[], chosen: string | null, regionLocale: string | undefined): R[] {
  const codes = [localeCurrency(regionLocale), chosen, "USD", "EUR", "GBP"].filter((c): c is string => !!c);
  return [...new Set(codes)].map((c) => list.find((r) => r.code === c)).filter((r): r is R => r !== undefined);
}

function CurrencyPicker({ rows, chosen, busy, onPick }: { rows: CurrencyRate[]; chosen: string | null; busy: boolean; onPick: (code: string) => void }) {
  const t = useT();
  const b = useBackend();
  const compact = useCompact();
  const [search, setSearch] = useState("");
  const id = useId();
  const local = rows.filter((r) => isLocalCurrency(r.code)).map((r) => ({ ...r, name: currencyName(r.code, b.locale) }));
  const q = search.trim().toLowerCase();
  const shown = local.filter((r) => matchesCurrency(r, q));
  // A phone's picker is the platform's: the whole height, a search, the chosen currency first, each
  // row its flag, name and price, the code at the end (screen-level phone branch).
  if (compact) {
    // Searching, one list of every match; otherwise the common ones first (the region's, the chosen one,
    // USD, EUR, GBP), then all.
    const found = shown;
    const common = q ? [] : commonCurrencies(local, chosen, b.regionLocale);
    const rest = q ? found : local.filter((r) => !common.includes(r));
    const row = (r: (typeof local)[number]) => {
      const mark = currencyMark(r.code, device.info.os);
      const on = r.code === chosen;
      return (
        <button
          key={r.code}
          type="button"
          role="radio"
          aria-checked={on}
          className="choice-option currency-choice"
          data-testid={`settings-currency-${r.code}`}
          data-autofocus={on || undefined}
          disabled={busy}
          onClick={() => onPick(r.code)}
        >
          <span className={mark.kind === "flag" ? "currency-flag" : `currency-flag is-symbol${mark.text.length > 2 ? " is-long" : ""}`} aria-hidden="true">
            {mark.text}
          </span>
          <span className="currency-choice-text">
            <span className="currency-choice-name">
              <bdi>{r.name}</bdi>
            </span>
            <span className="currency-choice-price">{fiatText(100_000_000, r.price, r.code, b.locale)}</span>
          </span>
          <span className="currency-choice-code">{r.code}</span>
          <svg className="choice-option-check" viewBox="0 0 20 20" aria-hidden="true">
            <path d="M4.5 10.5 8 14l7.5-8" />
          </svg>
        </button>
      );
    };
    return (
      <div className="currency-picker" data-testid="settings-currency-picker">
        <SheetSearch value={search} onChange={setSearch} testId="settings-currency-search" />
        <p className="choice-empty" role="status">
          {local.length === 0 ? t("settings.currency.emptyList") : q && found.length === 0 ? t("components.choices.noMatch") : ""}
        </p>
        {/* One choice, one radiogroup: the common currencies and all the others are its two groups. */}
        <div className="currency-groups sheet-fill" role="radiogroup" aria-label={t("settings.currency.list")}>
          {common.length > 0 && (
            <div role="group" aria-labelledby={`${id}-common`}>
              <h3 className="currency-group-title" id={`${id}-common`}>
                {t("settings.currency.common")}
              </h3>
              <div className="choice-list currency-choices" data-testid="settings-currency-common">
                {common.map(row)}
              </div>
            </div>
          )}
          <div role="group" aria-labelledby={common.length > 0 ? `${id}-all` : undefined}>
            {common.length > 0 && (
              <h3 className="currency-group-title" id={`${id}-all`}>
                {t("settings.currency.all")}
              </h3>
            )}
            <div className="choice-list currency-choices" data-testid="settings-currency-all">
              {rest.map(row)}
            </div>
          </div>
        </div>
      </div>
    );
  }
  return (
    <div className="currency-picker" data-testid="settings-currency-picker">
      {chosen && (
        <p className="settings-row-title" data-testid="settings-currency-chosen">
          {t("settings.currency.chosen", { code: chosen, name: currencyName(chosen, b.locale) })}
        </p>
      )}
      <div className="form-field">
        <label htmlFor={`${id}-search`}>{t("settings.currency.search")}</label>
        <input
          id={`${id}-search`}
          type="search"
          data-testid="settings-currency-search"
          placeholder={t("settings.currency.searchPlaceholder")}
          autoComplete="off"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
        />
      </div>
      {local.length === 0 ? (
        <Hint>{t("settings.currency.emptyList")}</Hint>
      ) : shown.length === 0 ? (
        <Hint>{t("settings.currency.noMatch")}</Hint>
      ) : (
        <ul className="currency-list" aria-label={t("settings.currency.list")}>
          {shown.map((r) => (
            <li key={r.code}>
              <button
                type="button"
                className="currency-row"
                data-testid={`settings-currency-${r.code}`}
                aria-pressed={r.code === chosen}
                disabled={busy}
                onClick={() => onPick(r.code)}
              >
                <span className="currency-code">{r.code}</span>
                <span className="currency-name">{r.name}</span>
                <span className="currency-price">{fiatText(100_000_000, r.price, r.code, b.locale)}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
