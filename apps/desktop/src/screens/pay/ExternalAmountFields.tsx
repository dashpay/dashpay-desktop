import { useEffect, useId, useMemo, useRef, useState, type Ref } from "react";
import { errorMessage } from "../../api/errorText";
import { AmountInput, useKeepsKeypad } from "../../components/AmountInput";
import type { DexAsset, DexCatalog } from "../../api/generated/types";
import { useBackend, useSellEstimate } from "../../api/queries";
import { useDebounced } from "../../app/useDebounced";
import { useCompact } from "../../app/layout";
import { DashButton, drawsGlyph, Glyph } from "../../components/basics";
import { Chevron, ChoiceSheet } from "../../components/adaptive";
import type { ExternalCryptoOption } from "../../dex/address";
import type { FiatEntry } from "../../fiat/entry";
import { ENTRY_TEXT } from "../../fiat/entryText";
import { useFiat } from "../../fiat/rates";
import { type Display } from "../../format/display";
import { fiatText, formatMinor, minorUnits } from "../../format/fiat";
import { useT } from "../../i18n";
import { dashStringToDuffs } from "../../dex/amount";
import { quoteSellMax, sellLimitText, sellMaxError } from "../../dex/max";
import { pendingShortfall } from "../../format/spendable";
import { heldText } from "../../payments/coreGap";
import {
  buildExternalPricing,
  duffsToAssetText,
  duffsToUnitInput,
  fiatAmountToDuffs,
  formatExternalAvailable,
  formatExternalSecondary,
  MAX_ASSET_DECIMALS,
  parseAssetAmount,
  parseDisplayUnitAmount,
  type ExternalPricing,
  type ExternalUnit,
} from "./externalAmount";
import { PhoneAmountRow, SETTLE_MS, useMaxOrigin } from "./form";
import type { FundsChoice } from "./payFunds";
import { availableLabel, DEFAULT_ADVANCED, pendingLine, type AmountLine } from "./model";

interface ExternalAmountEntry {
  mask: string | undefined;
  unit: ExternalUnit;
  activeUnitLabel: string;
  value: string;
  shownError: string | null;
  pricing: ExternalPricing;
  fiatReady: boolean;
  assetReady: boolean;
  fiatDisabledReason: string | null;
  assetDisabledReason: string | null;
  placeholder: string;
  secondary: string | null;
  availableText: string | null;
  pendingText: string | null;
  /** What Home says is held in the Dash wallet. */
  heldText: string | null;
  maxError: string | null;
  maxDisabled: boolean;
  selectUnit: (next: ExternalUnit) => void;
  onChange: (text: string) => void;
  onMax: () => void;
}

export interface ExternalPayAmount extends ExternalAmountEntry {
  duffs: number | null;
  normalizedAssetAmount: string | null;
  max: boolean;
  fromMax: boolean;
  /** Max filled the amount from the balance as it is now: a phone's Max shows it is on. */
  maxOn: boolean;
  error: string | null;
  /** What a phone's amount row says of a refused amount; `null` for a refused quote, which the footer says. */
  line: AmountLine | null;
  waitingForPrice: boolean;
}

type Spend = { duffs: number; mode: "round" | "floor" };

/** `pricing` for a DASH amount only shown in the field's currency: the last price stays, as the DASH is what counts. */
export function useShownPricing(pricing: ExternalPricing): ExternalPricing {
  const last = useRef(pricing);
  if (pricing.fiatPrice !== null) last.current = pricing;
  return pricing.fiatPrice === null && last.current.fiatCurrency === pricing.fiatCurrency ? { ...pricing, fiatPrice: last.current.fiatPrice } : pricing;
}

export function useDenominationSwitch() {
  const [original, setOriginal] = useState<Spend | { target: string } | null>(null);
  return {
    reset: () => setOriginal(null),
    toAsset(spend: Spend | null, estimate: string) {
      setOriginal(spend);
      return original && "target" in original ? original.target : estimate;
    },
    toSpend(target: string) {
      setOriginal(target ? { target } : null);
      return original && "duffs" in original ? original : null;
    },
  };
}

export function useExternalUnits({
  unit, shown, caption = shown, pricing, assetReady, available, pending, held = 0, discreet, catalogPending, isMainnet,
}: {
  unit: ExternalUnit;
  shown: Display;
  /** How the captions under the field (what can go, what is pending) write Dash; `shown` by default. */
  caption?: Display;
  pricing: ExternalPricing;
  assetReady: boolean;
  available: number | undefined;
  pending: number;
  held?: number;
  discreet: boolean;
  catalogPending: boolean;
  isMainnet: boolean;
}) {
  const t = useT();
  const { locale } = useBackend();
  const fiatReady = pricing.fiatPrice !== null;
  const activeUnitLabel = unit === "dash" ? shown.name : unit === "fiat" ? pricing.fiatCurrency : pricing.assetSymbol;
  const placeholder = unit === "dash"
    ? shown.placeholder
    : unit === "fiat"
      ? (minorUnits(pricing.fiatCurrency) === 0 ? "0" : "0.00")
      : (pricing.assetDecimals === 0 ? "0" : "0.00");

  const fiatDisabledReason = fiatReady
    ? null
    : discreet
      ? t("pay.external.hiddenDiscreet")
      : catalogPending && isMainnet
        ? t("pay.external.loadingPrice", { unit: pricing.fiatCurrency })
        : t("pay.external.priceUnavailable", { unit: pricing.fiatCurrency });

  const assetDisabledReason = assetReady
    ? null
    : !isMainnet
      ? t("pay.external.mainnetOnly")
      : catalogPending
        ? t("pay.external.loadingPrice", { unit: pricing.assetSymbol })
        : t("dex.sell.inputOnly");

  const availableText = available !== undefined
    ? t("pay.external.available", {
      label: availableLabel(DEFAULT_ADVANCED.coins),
      amount: discreet ? shown.masked() : formatExternalAvailable(available, unit, caption, pricing, locale),
    })
    : null;

  return {
    unit, activeUnitLabel, pricing, fiatReady, assetReady, fiatDisabledReason, assetDisabledReason, placeholder, availableText,
    pendingText: pending > 0 ? t("common.pendingAmount", { amount: discreet ? shown.masked() : caption.briefWithUnit(pending) }) : null,
    heldText: heldText(held, discreet ? shown.masked : caption.briefWithUnit),
  };
}

export function useExternalPayAmount({
  walletId,
  externalKey,
  initialExternalAmount,
  carryDashText,
  carryMax,
  shown,
  catalog,
  catalogPending,
  asset,
  assetId,
  assetSymbol,
  isMainnet,
  discreet,
  available,
  maxBudget,
  choice,
  maxFrom,
  waits,
  address,
  pending,
  held,
}: {
  walletId: string;
  externalKey: string | null;
  initialExternalAmount: string | null;
  carryDashText: string;
  carryMax: boolean;
  shown: Display;
  catalog: DexCatalog | undefined;
  catalogPending: boolean;
  asset: DexAsset | null;
  assetId: string;
  assetSymbol: string;
  isMainnet: boolean;
  discreet: boolean;
  available: number | undefined;
  maxBudget: number | null;
  /** The balance that pays, and the one whose Max it is. */
  choice: FundsChoice;
  maxFrom: FundsChoice;
  /** Shielded would pay, once the wallet's first scan is done. */
  waits: boolean;
  address: string | null;
  pending: number;
  held?: number;
}): ExternalPayAmount {
  const t = useT();
  const b = useBackend();
  const fiat = useFiat();
  const [unit, setUnit] = useState<ExternalUnit>(() => (initialExternalAmount ? "asset" : "dash"));
  // The currency the field was put in: never another under what is typed there.
  const [currency, setCurrency] = useState<string | null>(null);
  const pricing = buildExternalPricing({ fiat, catalog, asset, assetSymbol, discreet, held: unit === "fiat" ? currency : null });

  const fiatReady = pricing.fiatPrice !== null;
  const assetReady = isMainnet && !!asset?.nearAssetId && !asset.halted;

  const assetKey = assetId || assetSymbol;
  const [prevKey, setPrevKey] = useState<string | null>(externalKey);
  const [prevAssetKey, setPrevAssetKey] = useState<string>(assetKey);
  const [prevChoice, setPrevChoice] = useState(choice);
  const [text, setText] = useState<string>(() => initialExternalAmount ?? carryDashText);
  const [pinned, setPinned] = useState<Spend | null>(null);
  const [maxedFrom, setMaxedFrom] = useState<number | undefined>(undefined);
  const switcher = useDenominationSwitch();
  const { fromMax, setFromMax, mask } = useMaxOrigin(shown, !initialExternalAmount && carryMax && !!carryDashText);
  const [refusal, setMaxRefusal] = useState<{ cause: unknown } | { waits: boolean; pending: number } | null>(null);

  const maxScope = useMemo(() => ({ walletId, externalKey, assetKey, isMainnet, maxBudget, choice }), [walletId, externalKey, assetKey, isMainnet, maxBudget, choice]);
  const activeMaxScope = useRef(maxScope);
  activeMaxScope.current = maxScope;
  const maxSeqRef = useRef(0);

  if (prevKey !== externalKey) {
    switcher.reset();
    setPrevKey(externalKey);
    setFromMax(externalKey !== null && !initialExternalAmount && carryMax && !!carryDashText);
    setPrevAssetKey(assetKey);
    if (externalKey === null) {
      setUnit("dash");
      setText("");
      setPinned(null);
      setMaxRefusal(null);
    } else if (initialExternalAmount) {
      setUnit("asset");
      setText(initialExternalAmount);
      setPinned(null);
      setMaxRefusal(null);
    } else {
      setUnit("dash");
      setText(carryDashText);
      setPinned(null);
      setMaxRefusal(null);
    }
  } else if (prevAssetKey !== assetKey) {
    switcher.reset();
    setPrevAssetKey(assetKey);
    setMaxRefusal(null);
    if (pinned?.mode === "floor" || (unit === "asset" && pinned === null)) {
      setPinned(null);
      setFromMax(false);
      setText("");
    }
  } else if (prevChoice !== choice) {
    // Max, or its refusal, was the last balance's: the amount stays, as one typed.
    setPrevChoice(choice);
    switcher.reset();
    setMaxRefusal(null);
    if (pinned?.mode === "floor") setPinned({ ...pinned, mode: "round" });
  }

  useEffect(() => {
    maxSeqRef.current += 1;
  }, [externalKey]);

  const shownPricing = useShownPricing(pricing);
  const value = pinned !== null ? duffsToUnitInput(pinned.duffs, unit, shown, shownPricing, pinned.mode) : text;

  let duffs: number | null = null;
  let error: string | null = null;
  let line: string | null = null;
  let typingPrefix = false;
  let waitingForPrice = false;
  let normalizedAssetAmount: string | null = null;

  if (pinned !== null) {
    // Guard against blank input submitting non-zero duffs when a tiny amount rounds/floors to "".
    duffs = value !== "" ? pinned.duffs : null;
  } else if (unit === "dash") {
    const parsed = parseDisplayUnitAmount(text, shown.unit);
    if (parsed.kind === "ok") duffs = parsed.duffs;
    else if (parsed.kind === "zero") {
      error = t("pay.error.invalidAmount");
      line = t("pay.amountLine.enterMoreThanZero");
      typingPrefix = true;
    } else if (parsed.kind === "invalid") {
      error = shown.invalidAmount;
      line = t("pay.amountLine.enterInUnit", { unit: shown.name });
      typingPrefix = /^[.,]$/.test(text.trim());
    }
  } else if (unit === "fiat") {
    if (!pricing.fiatPrice) {
      waitingForPrice = catalogPending && isMainnet && !discreet;
      if (!waitingForPrice) {
        error = t("pay.external.priceUnavailable", { unit: pricing.fiatCurrency });
        line = error;
      }
    } else {
      const parsed = fiatAmountToDuffs(text, pricing.fiatPrice, pricing.fiatCurrency);
      if (parsed.kind === "ok") duffs = parsed.duffs;
      else if (parsed.kind === "zero") {
        error = t("pay.error.invalidAmount");
        line = t("pay.amountLine.enterMoreThanZero");
        typingPrefix = true;
      } else if (parsed.kind === "tooSmall") {
        error = t("pay.external.amountTooSmall");
        line = t("pay.amountLine.tooSmall");
      } else if (parsed.kind === "invalid") {
        error = ENTRY_TEXT.invalid(pricing.fiatCurrency);
        line = t("pay.amountLine.enterInCurrency", { currency: pricing.fiatCurrency });
        typingPrefix = /^[.,]$/.test(text.trim());
      } else if (parsed.kind === "tooLarge") {
        error = ENTRY_TEXT.tooLarge;
        line = t("pay.amountLine.tooLargeToConvert");
      }
    }
  } else {
    // A link's exact amount is not refused before the coin's own decimals are read.
    const parsed = parseAssetAmount(value, asset ? pricing.assetDecimals : MAX_ASSET_DECIMALS);
    if (parsed.kind === "zero") {
      error = t("pay.error.invalidAmount");
      line = t("pay.amountLine.enterMoreThanZero");
      typingPrefix = true;
    } else if (parsed.kind === "invalid") {
      error = t("pay.external.invalidAssetAmount", { symbol: pricing.assetSymbol });
      line = t("pay.amountLine.enterInUnit", { unit: pricing.assetSymbol });
      typingPrefix = /^[.,]$/.test(text.trim());
    } else if (parsed.kind === "ok") {
      normalizedAssetAmount = parsed.normalized;
    }
  }

  const settledTarget = useDebounced(normalizedAssetAmount, SETTLE_MS);
  const target = externalKey && assetReady && settledTarget === normalizedAssetAmount ? settledTarget : null;
  const dryAddress = asset?.exampleAddress ? null : address;
  const quote = useSellEstimate(walletId, asset?.id, target, dryAddress, true);
  if (normalizedAssetAmount !== null) {
    if (target && quote.isSuccess && !quote.isFetching) duffs = dashStringToDuffs(quote.data.fromAmount);
    if (!assetReady && !catalogPending) error = t("dex.sell.inputOnly");
    else if (quote.isError) error = sellLimitText(quote.error, shown.withUnit) ?? errorMessage(quote.error, t("dex.sell.quoteError"));
    else if (target && quote.isSuccess && !quote.isFetching && duffs === null) error = t("dex.sell.quoteError");
    else if (duffs === null) waitingForPrice = true;
  }

  // Too little to show in this unit.
  useEffect(() => {
    if (externalKey !== null && pinned !== null && value === "" && unit !== "dash") setUnit("dash");
  }, [externalKey, unit, pinned, value]);

  const settledText = useDebounced(text.trim(), SETTLE_MS);
  const shownError = error && (!typingPrefix || settledText === text.trim()) ? error : null;

  const selectUnit = (next: ExternalUnit) => {
    if (next === unit) return;
    if (next === "fiat" && !fiatReady) return;
    if (next === "asset" && !assetReady) return;
    maxSeqRef.current += 1;
    setMaxRefusal(null);
    if (next === "fiat") setCurrency(pricing.fiatCurrency);
    const spend: Spend | null = duffs === null ? null : { duffs, mode: pinned?.mode ?? "round" };
    if (next === "asset") {
      const estimate = spend ? duffsToUnitInput(spend.duffs, next, shown, pricing, spend.mode) : "";
      const target = switcher.toAsset(spend, estimate);
      if (!target) setFromMax(false);
      setText(target);
      setPinned(null);
    } else {
      const nextSpend = unit === "asset" ? switcher.toSpend(normalizedAssetAmount ?? "") ?? spend : spend;
      const visible = nextSpend && duffsToUnitInput(nextSpend.duffs, next, shown, pricing, nextSpend.mode);
      setPinned(visible ? nextSpend : null);
      if (!visible) {
        setFromMax(false);
        setText("");
      }
    }
    setUnit(next);
  };

  const onChange = (next: string) => {
    maxSeqRef.current += 1;
    switcher.reset();
    setMaxRefusal(null);
    setPinned(null);
    setFromMax(false);
    setText(next);
  };

  const onMax = async () => {
    setMaxRefusal(null);
    if (!asset || !address || !isMainnet) return;
    const seq = ++maxSeqRef.current;
    try {
      const quote = await quoteSellMax(b, walletId, asset, address, null, maxBudget, maxFrom);
      if (activeMaxScope.current !== maxScope || maxSeqRef.current !== seq) return;
      const usable = quote ? dashStringToDuffs(quote.fromAmount) : null;
      if (usable !== null) {
        switcher.reset();
        const formatted = duffsToUnitInput(usable, unit, shown, pricing, "floor");
        if (unit === "asset" || formatted === "") setUnit("dash");
        setPinned({ duffs: usable, mode: "floor" });
        setMaxedFrom(available);
        setFromMax(true);
      } else {
        setMaxRefusal({ waits, pending });
      }
    } catch (e) {
      if (activeMaxScope.current !== maxScope || maxSeqRef.current !== seq) return;
      setMaxRefusal({ cause: e });
    }
  };

  const balance = discreet ? shown.masked : shown.withUnit;
  let maxRefusal = null;
  if (refusal && "cause" in refusal) {
    const text = sellMaxError(refusal.cause, shown.withUnit);
    maxRefusal = { text, line: { line: t("pay.amountLine.maxRefused"), hint: text } };
  } else if (refusal) {
    const { waits, pending } = refusal;
    const shortfall = waits ? null : pendingShortfall(1, 0, pending, balance);
    const none = t(waits ? "errors.stillSyncing" : "common.noSpendable");
    maxRefusal = {
      text: shortfall ?? none,
      line: waits ? { line: t("pay.amountLine.maxRefused"), hint: none } : shortfall ? pendingLine(pending, balance) : { line: t("pay.amountLine.noDash") },
    };
  }
  const secondary = formatExternalSecondary(duffs, unit, shown, pricing, b.locale);
  const units = useExternalUnits({ unit, shown, pricing, assetReady, available, pending, held, discreet, catalogPending, isMainnet });
  return {
    ...units,
    fromMax,
    mask: value ? mask : undefined,
    value,
    duffs,
    normalizedAssetAmount,
    max: pinned?.mode === "floor",
    maxOn: pinned?.mode === "floor" && maxedFrom === available,
    error,
    shownError,
    line: maxRefusal?.line ?? (shownError !== null && line !== null ? { line } : null),
    waitingForPrice,
    secondary,
    maxError: maxRefusal?.text ?? null,
    maxDisabled: !asset || asset.halted || !address || !isMainnet,
    selectUnit,
    onChange,
    onMax,
  };
}

export function ExternalAmountFields({
  shown,
  amount,
  inputRef,
  prefix = "pay",
  maxPending,
  amountRow = false,
}: {
  shown: Display;
  amount: ExternalAmountEntry;
  inputRef?: Ref<HTMLInputElement>;
  prefix?: "pay" | "dex-sell";
  maxPending?: boolean;
  /** On a phone, the app's one amount row (styles/compact-amount.css): the amount alone in the
   * middle track with its unit, Max at the row's end, the other figure on the line under it. */
  amountRow?: boolean;
}) {
  const t = useT();
  const id = useId();
  const row = useCompact() && amountRow;
  // Send has its units and Max inside the field, as its own amount has them.
  const inField = prefix === "pay";
  // Max fills the amount without closing the keypad under it.
  const keepsKeypad = useKeepsKeypad();
  const fieldError = amount.maxError ?? amount.shownError;
  const described = fieldError ? `${id}-error` : amount.availableText ? `${id}-hint` : undefined;

  const units = (
    <div
      className="segmented pay-unit-segmented"
      role="group"
      aria-label={t("pay.external.denomination")}
      data-testid={`${prefix}-external-unit`}
    >
      <button
        type="button"
        className="segment"
        aria-pressed={amount.unit === "dash"}
        data-testid={`${prefix}-unit-dash`}
        onClick={() => amount.selectUnit("dash")}
      >
        {shown.name}
      </button>
      <button
        type="button"
        className="segment"
        aria-pressed={amount.unit === "fiat"}
        disabled={!amount.fiatReady}
        title={amount.fiatDisabledReason ?? undefined}
        data-testid={`${prefix}-unit-fiat`}
        onClick={() => amount.selectUnit("fiat")}
      >
        {amount.pricing.fiatCurrency}
      </button>
      <button
        type="button"
        className="segment"
        aria-pressed={amount.unit === "asset"}
        disabled={!amount.assetReady}
        title={amount.assetDisabledReason ?? undefined}
        data-testid={`${prefix}-unit-asset`}
        onClick={() => amount.selectUnit("asset")}
      >
        {amount.pricing.assetSymbol}
      </button>
    </div>
  );

  return (
    <div className="form-field">
      {inField ? (
        <label htmlFor={id}>{t("pay.form.amount", { unit: amount.activeUnitLabel })}</label>
      ) : (
        <div className="pay-external-amount-head">
          <label htmlFor={id}>{t("pay.form.amount", { unit: amount.activeUnitLabel })}</label>
          {units}
        </div>
      )}
      {row ? (
        <div className="amount-entry ph-amount-row">
          <span className="ph-amount-track">
            <AmountInput
              id={id}
              inputRef={inputRef}
              data-testid={`${prefix}-amount`}
              unit={amount.unit === "dash" ? (drawsGlyph(shown.name) ? <Glyph factor={0.78} /> : shown.name) : undefined}
              value={amount.value} mask={amount.mask}
              autoComplete="off"
              placeholder={amount.placeholder}
              aria-invalid={!!amount.shownError}
              aria-describedby={described}
              onValue={(next) => amount.onChange(next)}
            />
          </span>
          <DashButton
            {...keepsKeypad}
            variant="tintedBlue"
            size="small"
            className="ph-amount-max"
            data-testid={`${prefix}-max`}
            aria-busy={maxPending}
            onClick={() => void amount.onMax()}
            disabled={amount.maxDisabled}
          >
            {t("pay.form.max")}
          </DashButton>
          <span className="ph-amount-sub amount-secondary" data-testid={`${prefix}-amount-other`}>
            {fieldError ? "" : (amount.mask ?? amount.secondary ?? "")}
          </span>
        </div>
      ) : (
        <span className="amount-entry">
          {/* A phone's own keypad; a computer's plain field. */}
          <AmountInput
            id={id}
            inputRef={inputRef}
            data-testid={`${prefix}-amount`}
            value={amount.value} mask={amount.mask}
            autoComplete="off"
            placeholder={amount.placeholder}
            aria-invalid={!!amount.shownError}
            aria-describedby={described}
            onValue={(next) => amount.onChange(next)}
          />
          {inField && units}
          <DashButton
            {...keepsKeypad}
            variant="tintedBlue"
            size="small"
            data-testid={`${prefix}-max`}
            aria-busy={maxPending}
            onClick={() => void amount.onMax()}
            disabled={amount.maxDisabled}
          >
            {t("pay.form.max")}
          </DashButton>
        </span>
      )}
      <div className="pay-external-feedback">
        {fieldError ? (
          <span id={`${id}-error`} className="field-error" role="alert">
            {fieldError}
          </span>
        ) : (
          !row && (
            <span className="amount-secondary" data-testid={`${prefix}-amount-other`}>
              {amount.mask ?? amount.secondary ?? ""}
            </span>
          )
        )}
      </div>
      {amount.availableText && (
        <span id={`${id}-hint`} className="field-hint" data-testid={`${prefix}-external-available`}>
          {amount.availableText}
          {amount.pendingText && <> · {amount.pendingText}</>}
          {amount.heldText && <> · {amount.heldText}</>}
        </span>
      )}
    </div>
  );
}

/** Send's own amount row on a phone (`PhoneAmountRow`), typing DASH, the local currency or the coin the
 * swap delivers. Its line switches DASH and the local currency; `ExternalPayRows` switches to the coin. */
export function ExternalPhoneAmount({ shown, amount, discreet, line, inputRef }: {
  shown: Display;
  amount: ExternalPayAmount;
  discreet: boolean;
  line: AmountLine | null;
  inputRef?: Ref<HTMLInputElement>;
}) {
  const { locale } = useBackend();
  const fiat = useFiat();
  const id = useId();
  const { unit, pricing, duffs } = amount;
  const active = unit !== "dash";
  const priced = pricing.fiatPrice !== null;
  const entry: FiatEntry = {
    active,
    currency: unit === "asset" ? pricing.assetSymbol : pricing.fiatCurrency,
    value: amount.value,
    onChange: amount.onChange,
    unitName: amount.activeUnitLabel,
    placeholder: amount.placeholder,
    clear: () => amount.onChange(""),
    error: null,
    note: null,
    unpriced: unit === "fiat" && !priced,
    toggle: {
      shown: active || !discreet,
      disabled: !active && !amount.fiatReady,
      why: active ? null : amount.fiatDisabledReason,
      whyId: `${id}-fiat-why`,
      flip: () => amount.selectUnit(active ? "dash" : "fiat"),
    },
    dash: active && duffs !== null && duffs > 0 ? `${unit === "asset" ? "≈ " : ""}${shown.briefWithUnit(duffs)}` : null,
    dashWhole: active && duffs !== null && duffs > 0 ? shown.withUnit(duffs) : null,
    // The price the amount converts at, which may be the swap catalog's when the app has none.
    fiat: {
      ...fiat,
      shown: priced,
      stale: false,
      staleTitle: undefined,
      text: (d) => (pricing.fiatPrice && typeof d === "number" ? fiatText(d, pricing.fiatPrice, pricing.fiatCurrency, locale) : null),
      zero: priced ? formatMinor(0n, pricing.fiatCurrency, locale) : undefined,
    },
    discreet,
  };
  return (
    <PhoneAmountRow
      shown={shown}
      amount={{ fiat: entry, duffs }}
      mask={amount.mask}
      inputRef={inputRef}
      said={line?.line ?? null}
      describedBy={line?.hint ? "pay-amount-notice" : undefined}
      max={{ run: () => void amount.onMax(), disabled: amount.maxDisabled, why: amount.assetDisabledReason, on: amount.maxOn }}
    />
  );
}

/** Under From on a phone, in its card: the network and coin of an EVM address, and what arrives,
 * which a press types in instead. */
export function ExternalPayRows({ amount, choices, assetId, assetLabel, onAsset }: {
  amount: ExternalPayAmount;
  choices: readonly ExternalCryptoOption[];
  assetId: string;
  /** The coin's name, one a link chose outside `choices` included. */
  assetLabel: string | undefined;
  onAsset: (assetId: string) => void;
}) {
  const t = useT();
  const keepsKeypad = useKeepsKeypad();
  const [choosing, setChoosing] = useState(false);
  const { unit, pricing, duffs } = amount;
  const typed = unit === "asset";
  const estimate = typed
    ? amount.normalizedAssetAmount
    : duffs !== null && duffs > 0 && pricing.dashPriceUsd !== null && pricing.assetPriceUsd !== null
      ? duffsToAssetText(duffs, pricing.dashPriceUsd, pricing.assetPriceUsd, pricing.assetDecimals, "round", true)
      : null;
  return (
    <div className="pay-options pay-external-rows">
      {choices.length > 0 && (
        <button type="button" className="fold-row ph-item ph-row" data-testid="pay-external-evm-select" aria-haspopup="dialog" onClick={() => setChoosing(true)}>
          <span className="fold-row-text ph-item-title">
            <span className="fold-row-title">{t("pay.external.networkAsset")}</span>
          </span>
          <span className="fold-row-value ph-item-value">{assetLabel}</span>
          <Chevron className="fold-row-chevron ph-item-chevron" />
        </button>
      )}
      <button
        {...keepsKeypad}
        type="button"
        className="fold-row ph-item ph-row pay-external-receive"
        data-testid="pay-external-receive"
        aria-pressed={typed}
        disabled={!amount.assetReady}
        title={amount.assetDisabledReason ?? undefined}
        onClick={() => amount.selectUnit(typed ? "dash" : "asset")}
      >
        <span className="fold-row-text ph-item-title">
          <span className="fold-row-title">{t("dex.sell.youReceive")}</span>
        </span>
        <span className="fold-row-value ph-item-value">
          <span className="sr-only">{t("app.fiat.toggle", { unit: pricing.assetSymbol })}</span>
          <bdi dir="ltr">{estimate ? `${typed ? "" : "≈ "}${amount.mask ?? estimate} ${pricing.assetSymbol}` : pricing.assetSymbol}</bdi>
        </span>
      </button>
      {choosing && (
        <ChoiceSheet
          title={t("pay.external.networkAsset")}
          choices={choices.map((c) => ({ value: c.assetId, label: c.label, testId: `pay-external-evm-select-${c.assetId}` }))}
          current={assetId}
          onPick={onAsset}
          testId="pay-external-evm-select-sheet"
          onClose={() => setChoosing(false)}
        />
      )}
    </div>
  );
}
